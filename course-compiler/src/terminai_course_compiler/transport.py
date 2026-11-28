"""One Rust-authorized provider send. Defense in depth, not an OS sandbox.

The process is single-use. Rust owns reservations, liabilities and checkpoints;
this module never reads credentials or writes a second ledger.
"""
import asyncio
import contextvars
import json
import logging
import os
import socket
import sys

import httpx
import httpx2

MAX_OUTPUT_TOKENS = 16384
TIMEOUT_SECONDS = 300
_ACTIVE = contextvars.ContextVar("compiler_provider_send", default=False)
_SEND = {httpx.AsyncClient: httpx.AsyncClient.send, httpx2.AsyncClient: httpx2.AsyncClient.send}
_PUTENV = os.putenv
_CURRENT = None
_AUDIT_INSTALLED = False


class Stop(BaseException):
    """Bypasses upstream retry/repair loops; never includes response text."""
    def __init__(self, message, usage=None):
        super().__init__(message)
        self.usage = usage


def require(condition, message):
    if not condition:
        raise ValueError(message)


def unsafe_reasoning(value):
    if isinstance(value, str):
        return any(tag in value.lower() for tag in ("<think", "<analysis", "<reasoning", "&lt;think", "<|analysis|>"))
    if isinstance(value, dict):
        if value.get("type") in ("reasoning", "analysis", "thinking"):
            return True
        for key, item in value.items():
            if any(word in str(key).lower() for word in ("reasoning", "thinking", "analysis")) and item not in (None, "", False, 0, [], {}):
                return True
            if unsafe_reasoning(item):
                return True
    elif isinstance(value, list):
        return any(unsafe_reasoning(item) for item in value)
    return False


def received_usage(raw, streaming):
    """Metadata only, including complete frames preceding a broken SSE frame."""
    usage = {}
    parts = [line[5:].strip() for line in raw.splitlines() if line.startswith(b"data:")] if streaming else [raw]
    for part in parts:
        try:
            frame = json.loads(part)
        except (ValueError, RecursionError):
            continue
        if isinstance(frame, dict) and isinstance(frame.get("usage"), dict):
            usage = frame["usage"]
    result = {name: usage.get(field) if type(usage.get(field)) is int and 0 <= usage[field] <= 9_007_199_254_740_991 else None
              for name, field in (("input_tokens", "prompt_tokens"), ("output_tokens", "completion_tokens"))}
    result["provider_request_id"] = None
    return result


def inspect(raw, streaming):
    frames = [json.loads(line[5:].strip()) for line in raw.splitlines()
              if line.startswith(b"data:") and line[5:].strip() not in (b"", b"[DONE]")] if streaming else [json.loads(raw)]
    content, finish, usage = [], [], {}
    for frame in frames:
        if isinstance(frame, dict) and isinstance(frame.get("usage"), dict):
            usage = frame["usage"]
    safe_usage = {name: usage.get(field) if type(usage.get(field)) is int and 0 <= usage[field] <= 9_007_199_254_740_991 else None
                  for name, field in (("input_tokens", "prompt_tokens"), ("output_tokens", "completion_tokens"))}
    safe_usage["provider_request_id"] = None
    for frame in frames:
        if not isinstance(frame, dict) or unsafe_reasoning(frame):
            raise Stop("Reasoning-bearing provider output refused", safe_usage)
        for choice in frame.get("choices", []):
            if not isinstance(choice, dict):
                raise Stop("Invalid provider response", safe_usage)
            if choice.get("finish_reason"):
                finish.append(choice["finish_reason"])
            part = choice.get("delta") or choice.get("message") or {}
            if part.get("tool_calls") or part.get("function_call"):
                raise Stop("Provider tools refused", safe_usage)
            text = part.get("content")
            if isinstance(text, str):
                content.append(text)
            elif text is not None:
                raise Stop("Non-text provider response refused", safe_usage)
    text = "".join(content)
    # Inspect both raw text and decoded JSON escapes before native code sees it.
    if unsafe_reasoning(text):
        raise Stop("Inline reasoning refused", safe_usage)
    try:
        decoded = json.loads(text)
    except (ValueError, RecursionError):
        decoded = None
    if unsafe_reasoning(decoded):
        raise Stop("Encoded reasoning refused", safe_usage)
    return text, finish, safe_usage


def _audit(event, args):
    gate = _CURRENT
    if gate is None:
        return
    if event in ("socket.sendto", "socket.sendmsg", "subprocess.Popen", "os.system", "os.posix_spawn"):
        raise Stop("Compiler tools and datagram egress refused")
    if event == "socket.getaddrinfo" and not (_ACTIVE.get() and args[0] in (gate.host, gate.host.encode()) and args[1] == gate.port):
        raise Stop("Unaccounted DNS refused")
    if event == "socket.connect":
        address = args[1]
        if not (_ACTIVE.get() and isinstance(address, tuple) and address[:2] in gate.addresses):
            raise Stop("Unaccounted network connection refused")


class Gate:
    def __init__(self, config, source_bundle, output_limit):
        require(set(config) == {"provider", "model", "api_key", "base_url"}, "Explicit saved provider required")
        require(config["provider"] in ("openai", "nvidia", "vllm"), "Native compiler requires an OpenAI-compatible saved provider")
        default = {"openai": "https://api.openai.com/v1", "nvidia": "https://integrate.api.nvidia.com/v1"}
        base = config["base_url"] or default.get(config["provider"])
        require(isinstance(base, str), "Explicit provider destination required")
        url = httpx.URL(base)
        require(url.scheme in ("http", "https") and url.host and not url.username and not url.password and not url.query and not url.fragment, "Invalid provider destination")
        require(isinstance(config["model"], str) and 0 < len(config["model"].encode()) <= 256, "Invalid provider model")
        require(config["api_key"] is None or isinstance(config["api_key"], str) and 0 < len(config["api_key"].encode()) <= 8192, "Invalid provider credential")
        require(type(output_limit) is int and 0 < output_limit <= MAX_OUTPUT_TOKENS, "Invalid output limit")
        self.base = str(url).rstrip("/")
        self.target = httpx.URL(self.base + "/chat/completions")
        self.host, self.port = url.host, url.port or (443 if url.scheme == "https" else 80)
        self.model, self.secret = config["model"], config["api_key"]
        self.bundle, self.output_limit = source_bundle, output_limit
        self.attempted = False
        self.addresses = set()
        self.usage = {"input_tokens": None, "output_tokens": None, "provider_request_id": None}
        self.finish_reason = "not_dispatched"

    def install(self):
        global _CURRENT, _AUDIT_INSTALLED
        _CURRENT = self
        if not _AUDIT_INSTALLED:
            sys.addaudithook(_audit)
            _AUDIT_INSTALLED = True
        async def async_send(client, request, **kwargs):
            return await _CURRENT.send(client, request, **kwargs)
        def sync_send(*args, **kwargs):
            raise Stop("Synchronous compiler HTTP refused")
        def private_putenv(key, value):
            name = key.decode() if isinstance(key, bytes) else str(key)
            raw = value.decode() if isinstance(value, bytes) else str(value)
            if any(word in name.upper() for word in ("API_KEY", "TOKEN", "PASSWORD", "SECRET")) or self.secret and self.secret in raw:
                raise Stop("Credential environment copy refused")
            return _PUTENV(key, value)
        for module in (httpx, httpx2):
            module.AsyncClient.send = async_send
            module.Client.send = sync_send
        os.putenv = private_putenv
        logging.disable(logging.CRITICAL)

    async def send(self, client, request, **kwargs):
        if self.attempted:
            raise Stop("One authorized provider request exhausted; retry/fallback refused")
        if request.method != "POST" or str(request.url) != str(self.target):
            raise Stop("Provider route changed")
        if len(request.content) > 65536:
            raise Stop("Compiler request exceeds bound")
        body = json.loads(request.content)
        caps = [body[name] for name in ("max_tokens", "max_completion_tokens") if name in body]
        messages = body.get("messages", [])
        if body.get("model") != self.model or body.get("tools") or body.get("functions") or not caps or any(type(cap) is not int or not 0 < cap <= self.output_limit for cap in caps):
            raise Stop("Provider model, tools or output allowance changed")
        if not any(isinstance(m, dict) and isinstance(m.get("content"), str) and self.bundle in m["content"] for m in messages):
            raise Stop("Complete assigned evidence absent from native writer")
        # Rust marked this identity Submitted before starting this isolated process.
        self.attempted = True
        self.finish_reason = "transport_unknown"
        token = _ACTIVE.set(True)
        response = None
        raw = bytearray()
        try:
            self.addresses = {(r[4][0], r[4][1]) for r in socket.getaddrinfo(self.host, self.port, type=socket.SOCK_STREAM)}
            request.extensions["timeout"] = {k: TIMEOUT_SECONDS for k in ("connect", "read", "write", "pool")}
            async with asyncio.timeout(TIMEOUT_SECONDS):
                original = _SEND[httpx2.AsyncClient if isinstance(client, httpx2.AsyncClient) else httpx.AsyncClient]
                response = await original(client, request, stream=True, follow_redirects=False)
                async for chunk in response.aiter_bytes():
                    if len(raw) + len(chunk) > 256 * 1024:
                        self.finish_reason = "response_limit"
                        raise Stop("Provider response exceeds bound")
                    raw.extend(chunk)
                self.usage = received_usage(bytes(raw), "text/event-stream" in response.headers.get("content-type", ""))
                if response.status_code != 200:
                    self.finish_reason = "provider_rejected"
                    raise Stop("Provider request refused")
                # Usage is recovered even if content must not reach upstream.
                try:
                    _, finish, usage = inspect(bytes(raw), "text/event-stream" in response.headers.get("content-type", ""))
                    self.usage = usage
                except (Stop, ValueError, RecursionError) as failure:
                    if isinstance(failure, Stop) and failure.usage is not None:
                        self.usage = failure.usage
                    self.finish_reason = "unsafe_response"
                    raise Stop("Provider response failed privacy/structure validation")
                self.finish_reason = "stop" if finish and all(item == "stop" for item in finish) else "incomplete"
                if self.finish_reason != "stop":
                    raise Stop("Provider response incomplete")
                headers = dict(response.headers)
                headers.pop("content-encoding", None)
                headers.pop("content-length", None)
                return type(response)(200, headers=headers, content=bytes(raw), request=request)
        except BaseException as failure:
            if raw:
                recovered = received_usage(bytes(raw), response is not None and "text/event-stream" in response.headers.get("content-type", ""))
                for name, value in recovered.items():
                    if value is not None:
                        self.usage[name] = value
            if isinstance(failure, Stop):
                raise
            # Partial counters are observations, not a complete billing receipt.
            # Rust keeps metered transport_unknown/response_limit liability Unknown.
            raise Stop("Provider transport uncertain; no retry permitted") from None
        finally:
            _ACTIVE.reset(token)
            if response is not None:
                await response.aclose()
