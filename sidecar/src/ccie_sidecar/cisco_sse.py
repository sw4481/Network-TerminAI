"""Bounded Cisco Secure Access transport shared by sandbox, test RPC and MCP."""
from __future__ import annotations

import base64
import json
import math
import re
import sys
import threading
import time
import types
from typing import Any, Callable
from urllib.parse import unquote

import requests

from ccie_sidecar.api_errors import build_http_error

_HOSTS = {"global": "https://api.sse.cisco.com", "australia": "https://api.au.sse.cisco.com"}
_METHODS = {"GET", "POST", "PUT", "PATCH", "DELETE"}
_PREFIXES = ("/admin/v2/", "/deployments/v2/", "/investigate/v2/", "/policies/v2/", "/reports/v2/")
_AUTH_FIELDS = {"authorization", "proxyauthorization", "accesstoken", "refreshtoken", "apikey", "apisecret", "clientsecret", "clientid", "password", "secret", "token", "xumbrellaorgid"}
MAX_RESPONSE_BYTES = 1024 * 1024
MAX_OUTPUT_BYTES = 2 * 1024 * 1024
PROBE_PATH = "/deployments/v2/networktunnelgroups"
PROBE_SCOPE = "deployments.networktunnelgroups:read"


def _blast_radius(method: str, path: str = "") -> str:
    return "low" if method == "GET" else "destructive" if method == "DELETE" else "medium"


def _field(value: str) -> str:
    return re.sub(r"[^a-z0-9]", "", value.lower())


def _validate_call(method: Any, path: Any, body: Any, query_params: Any) -> None:
    if not isinstance(method, str) or method not in _METHODS:
        raise ValueError("Method must be GET, POST, PUT, PATCH or DELETE.")
    if not isinstance(path, str) or not path.startswith(_PREFIXES):
        raise ValueError("Use a relative Secure Access resource path, not an auth endpoint or URL.")
    # Reject encoded escapes rather than trusting intermediary URL normalization.
    if any(c in path for c in "%\\?#") or any(ord(c) <= 32 or ord(c) >= 127 for c in path):
        raise ValueError("Path contains an unsafe escape, query, fragment or character.")
    if "//" in path or any(p in (".", "..") for p in path.split("/")):
        raise ValueError("Path traversal and empty segments are not allowed.")
    if body is not None and not isinstance(body, (dict, list)):
        raise ValueError("JSON body must be an object or array.")
    if query_params is not None:
        if not isinstance(query_params, dict):
            raise ValueError("query_params must be an object.")
        for key, value in query_params.items():
            if not isinstance(key, str) or _field(unquote(key)) in _AUTH_FIELDS:
                raise ValueError("Caller authentication overrides are not allowed.")
            values = value if isinstance(value, list) else [value]
            if any(v is not None and not isinstance(v, (str, int, float, bool)) for v in values):
                raise ValueError("Query values must be scalars or lists of scalars.")


class _Failure(Exception):
    def __init__(self, message: str, status: int = 0, data: Any = None):
        super().__init__(message)
        self.status, self.data = status, data


class CiscoSseClient:
    """Explicit config serves unsaved-form tests; config_loader rereads DB per call."""

    def __init__(self, config: dict[str, Any] | None = None, *, config_loader: Callable | None = None, session_factory=None):
        self._config = config
        self._config_loader = config_loader
        self._identity = None
        self._token: str | None = None
        self._expires_at = 0.0
        self._session = (session_factory or requests.Session)()
        # No netrc auth override, ambient proxies, cookies or cloud TLS opt-out.
        self._session.trust_env = False
        self._lock = threading.Lock()

    def _settings(self) -> tuple[str, str, str, str]:
        if self._config_loader is not None:
            config = self._config_loader()
        else:
            config = self._config
        if not isinstance(config, dict) or not config:
            raise ValueError("Cisco SSE is not configured. Set API Key and API Secret in Settings > Cisco > Cisco SSE.")
        key, secret = config.get("api_key"), config.get("api_secret")
        deployment = config.get("deployment", "global")
        org = config.get("child_org_id") or ""
        if not isinstance(key, str) or not key.strip() or not isinstance(secret, str) or not secret.strip():
            raise ValueError("API Key and API Secret are required.")
        if deployment not in _HOSTS:
            raise ValueError("Deployment must be global or australia.")
        if any(ord(c) < 32 or ord(c) == 127 for c in key + secret) or ":" in key:
            raise ValueError("Invalid API credentials.")
        if not isinstance(org, str) or (org and not org.isascii()) or (org and not org.isdigit()):
            raise ValueError("Child organization ID must contain only ASCII digits.")
        return key, secret, deployment, org

    def _sanitize(self, data: Any) -> Any:
        if isinstance(data, dict):
            return {self._sanitize(key): "[REDACTED]" if _field(key) in _AUTH_FIELDS else self._sanitize(value) for key, value in data.items()}
        if isinstance(data, list):
            return [self._sanitize(value) for value in data]
        if isinstance(data, str):
            if self._identity:
                key, secret, _, _ = self._identity
                sensitive = [key, secret, base64.b64encode(f"{key}:{secret}".encode()).decode(), self._token]
                for value in sorted((s for s in sensitive if s), key=len, reverse=True):
                    data = data.replace(value, "[REDACTED]")
            data = re.sub(r"(?i)\b(?:Bearer|Basic)\s+[^\s\"<>]+", "[REDACTED]", data)
            data = re.sub(r"https?://[^\s\"<>]+", "[URL REDACTED]", data)
        return data

    def _request(self, method: str, path: str, *, token_request: bool = False, **kwargs) -> tuple[int, Any]:
        deadline = time.monotonic() + 45
        response = self._session.request(
            method=method, url=_HOSTS[self._identity[2]] + path,
            verify=True, timeout=(10, 30), allow_redirects=False, stream=True, **kwargs,
        )
        try:
            status = response.status_code
            if 300 <= status < 400:
                raise _Failure("Redirect rejected; credentials were not forwarded.", status)
            ceiling = min(MAX_RESPONSE_BYTES, 65536) if token_request else MAX_RESPONSE_BYTES
            raw = bytearray()
            # ponytail: <=1 MiB uses byte-sized progress checks. Requests' read
            # timeout is socket inactivity, not a hard wall-clock cancellation;
            # headers/blocked reads can overshoot this between-read deadline.
            for chunk in response.iter_content(chunk_size=1):
                if time.monotonic() > deadline:
                    raise _Failure("Response exceeded the read progress deadline.", status)
                if len(raw) + len(chunk) > ceiling:
                    raise _Failure("Response exceeded the byte limit; use a smaller documented page/filter.", status)
                raw.extend(chunk)
            text = raw.decode("utf-8", errors="replace")
            try:
                data = json.loads(text)
            except (ValueError, RecursionError):
                data = text
            return status, data
        finally:
            response.close()
            self._session.cookies.clear()

    def _bearer(self) -> str:
        if self._token and time.monotonic() < self._expires_at:
            return self._token
        self._token = None
        key, secret, _, org = self._identity
        headers = {"Accept": "application/json", "Content-Type": "application/x-www-form-urlencoded"}
        if org:
            headers["X-Umbrella-OrgId"] = org
        status, data = self._request("POST", "/auth/v2/token", token_request=True,
                                     auth=(key, secret), headers=headers, data={"grant_type": "client_credentials"})
        if status >= 400:
            # Never expose token-response data, even if the auth server echoes secrets.
            raise _Failure(f"Cisco SSE authentication failed (HTTP {status}). Check API credentials, key expiry and source-network restrictions.", status)
        token = data.get("access_token") if isinstance(data, dict) else None
        expires = data.get("expires_in") if isinstance(data, dict) else None
        if not isinstance(token, str) or not token or any(ord(c) <= 32 or ord(c) >= 127 for c in token):
            raise _Failure("Token exchange returned an invalid access token.")
        try:
            seconds = float(expires)
        except (TypeError, ValueError):
            seconds = 0
        if not math.isfinite(seconds) or seconds <= 0:
            raise _Failure("Token exchange returned an invalid expires_in.")
        self._token = token
        self._expires_at = time.monotonic() + seconds - min(30, seconds / 10)
        return token

    def call(self, method: str, path: str, body: Any = None, query_params: dict | None = None) -> dict[str, Any]:
        result = {"status_code": 0, "data": None, "error": None, "blast_radius": _blast_radius(method, path)}
        with self._lock:
            try:
                _validate_call(method, path, body, query_params)
                identity = self._settings()
                if identity != self._identity:
                    self._token, self._expires_at = None, 0
                    self._identity = identity
                for attempt in range(2):
                    bearer = self._bearer()
                    status, data = self._request(method, path, headers={"Accept": "application/json", "Authorization": f"Bearer {bearer}"}, json=body, params=query_params)
                    expired = status == 401 or (
                        status == 400 and isinstance(data, dict) and data.get("error") == "invalid_request"
                        and bool(re.search(r"(?:access )?token (?:is |has )?expired|expired (?:access )?token", str(data.get("error_description", "")), re.I))
                    )
                    data = self._sanitize(data)
                    if expired:
                        self._token, self._expires_at = None, 0
                    # Never replay writes, timeouts, arbitrary 400s, 403s or 429s.
                    if expired and method == "GET" and attempt == 0:
                        continue
                    data = self._sanitize(data)
                    result.update(status_code=status, data=data, error=build_http_error(status, data) if status >= 400 else None)
                    break
            except ValueError as exc:
                result["error"] = str(exc)
            except _Failure as exc:
                result.update(status_code=exc.status, data=exc.data, error=str(exc))
            except requests.exceptions.Timeout:
                result["error"] = "Cisco SSE request timed out; no automatic mutation retry."
            except requests.exceptions.SSLError:
                result["error"] = "Cisco SSE TLS certificate verification failed."
            except (requests.exceptions.RequestException, UnicodeError):
                result["error"] = "Cisco SSE transport failed. Check connectivity and source-network restrictions."
            except (TypeError, RecursionError, OverflowError):
                result["error"] = "Invalid or excessively nested Cisco SSE request/response."
            if len(json.dumps(result).encode()) > MAX_OUTPUT_BYTES:
                result.update(data=None, error="Response exceeded the output byte limit; use a smaller documented page/filter.")
        return result


def install_cisco_sse(globals_dict: dict[str, Any], emit: Callable | None = None) -> CiscoSseClient:
    from ccie_sidecar.cisco_sse_config import get_cisco_sse_config

    client = CiscoSseClient(config_loader=get_cisco_sse_config)

    def cisco_sse_api_call(method: str, path: str, body: Any = None, query_params: dict | None = None) -> str:
        return json.dumps(client.call(method, path, body, query_params))

    # Expose only the helper that catalog grounding wraps, never a raw client.
    globals_dict["cisco_sse_api_call"] = cisco_sse_api_call
    module = types.ModuleType("cisco_sse_api")
    module.cisco_sse_api_call = cisco_sse_api_call
    sys.modules["cisco_sse_api"] = module
    return client


def test_connection(config: dict[str, Any]) -> dict[str, Any]:
    """Unsaved-form test: token plus a documented bounded read, not auth alone.

    https://developer.cisco.com/docs/cloud-security/list-network-tunnel-groups/
    """
    client = CiscoSseClient(config)
    result = client.call("GET", PROBE_PATH, query_params={"limit": 1})
    if result["error"]:
        authenticated = client._token is not None
        if authenticated and result["status_code"] == 403:
            message = f"Authenticated, but probe forbidden. Grant {PROBE_SCOPE} to test this resource. {result['error']}"
        else:
            message = result["error"]
        return {"ok": False, "message": message, "authenticated": authenticated}
    return {"ok": True, "message": "Connected to Cisco SSE (Cisco Secure Access).", "authenticated": True}
