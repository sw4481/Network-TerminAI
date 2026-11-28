"""Isolated course probes, extraction and inert HTML discovery over bounded NDJSON."""
import json
import re
import sys

from .provider import inference_error_code


MAX_REQUEST = 65536
KEYS = {"protocol", "job_id", "task_id", "attempt", "operation"}
MESSAGES = {
    "protocol": "Invalid worker request.",
    "limit": "Worker frame exceeds limit.",
    "operation": "Unsupported worker operation.",
    "provider_timeout": "Course provider timed out; reconcile submitted request liability before retrying.",
    "provider_authentication": "Course provider authentication failed; review saved credentials.",
    "provider_rate_limited": "Course provider rate limit reached; reconcile submitted request liability before retrying.",
    "provider_unavailable": "Course provider is unavailable; reconcile submitted request liability before retrying.",
    "provider_rejected": "Course provider rejected the request; review saved configuration.",
    "provider_error": "Course provider request failed; reconcile submitted request liability before retrying.",
}


def valid_id(value):
    return isinstance(value, str) and re.fullmatch(r"[A-Za-z0-9_-]{1,128}", value) is not None


def valid_attempt(value):
    return type(value) is int and 1 <= value <= 2147483647


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError("Duplicate key")
        result[key] = value
    return result


def reject_constant(value):
    raise ValueError("Invalid JSON constant")


def envelope(request):
    return {
        "protocol": 1,
        "job_id": request.get("job_id") if valid_id(request.get("job_id")) else None,
        "task_id": request.get("task_id") if valid_id(request.get("task_id")) else None,
        "attempt": request.get("attempt") if valid_attempt(request.get("attempt")) else None,
    }


def error(request, code):
    return dict(envelope(request), type="error", error={"code": code, "message": MESSAGES[code]})


def respond(line):
    try:
        request = json.loads(line.decode("utf-8"), object_pairs_hook=unique_object,
                             parse_constant=reject_constant)
    except (ValueError, RecursionError):
        return error({}, "protocol")
    if not isinstance(request, dict):
        return error({}, "protocol")
    advanced = request.get("operation") == "extract_docling"
    discovering = request.get("operation") == "discover_links"
    decoding = request.get("operation") == "decode_source"
    extracting = request.get("operation") == "extract" or advanced or discovering or decoding
    inferring = request.get("operation") == "inference"
    media = request.get("operation") == "media"
    keys = KEYS | ({"source", "output_path"} if extracting else {"inference"} if inferring else {"scenes"} if media else set())
    if inferring and "curriculum" in request:
        keys = keys | {"curriculum"}
    if (set(request) != keys or type(request.get("protocol")) is not int
            or request["protocol"] != 1 or not valid_id(request.get("job_id"))
            or not valid_id(request.get("task_id")) or not valid_attempt(request.get("attempt"))
            or not isinstance(request.get("operation"), str)):
        return error(request, "protocol")
    if media:
        try:
            from .media_worker import render
            result = render(request)
            return dict(envelope(request), type="completed", result=result)
        except Exception:
            return dict(envelope(request), type="error", error={"code": "media", "message": "Supervised local media failed; retain checkpoints and review configuration/approval."})
    if request["operation"] == "capabilities":
        # Metadata only: no SDK/model imports, provider calls or downloads.
        from importlib.metadata import version, PackageNotFoundError
        def pinned(name, expected):
            try:
                return version(name).split("+", 1)[0] == expected
            except PackageNotFoundError:
                return False
        basic = pinned("pypdf", "6.12.2")
        advanced = all(pinned(name, expected) for name, expected in (
            ("docling", "2.150.1"), ("onnxruntime", "1.28.0"),
            ("torch", "2.15.0"), ("torchvision", "0.29.2")))
        return dict(envelope(request), type="completed", result={
            "basic_documents": basic, "advanced_documents": advanced})
    if inferring:
        payload = request["inference"]
        if (not isinstance(payload, dict) or not {"config", "prompt"} <= set(payload)
                or set(payload) - {"config", "prompt", "thinking"}
                or ("thinking" in payload and payload["thinking"] is not False)):
            return error(request, "protocol")
        kwargs = {"thinking": False} if "thinking" in payload else {}
        if "curriculum" in request:
            from .provider import curriculum_schema
            try:
                if (payload.get("thinking") is not False or not isinstance(payload["config"], dict)
                        or payload["config"].get("provider") != "vllm"):
                    return error(request, "protocol")
                curriculum_schema(request["curriculum"])
            except (ValueError, TypeError, UnicodeError):
                return error(request, "protocol")
            kwargs["curriculum"] = request["curriculum"]
        try:
            from .provider import complete
            result = complete(payload["config"], payload["prompt"], **kwargs)
        except Exception as failure:
            return error(request, inference_error_code(failure))
        return dict(envelope(request), type="completed", result=result)
    if extracting:
        source = request["source"]
        if (not isinstance(source, dict) or set(source) != {"path", "kind", "sha256"}
                or not all(isinstance(source[k], str) for k in source)
                or not isinstance(request["output_path"], str)
                or re.fullmatch(r"[a-fA-F0-9]{64}", source["sha256"]) is None):
            return error(request, "protocol")
        if decoding:
            if source["kind"] not in {"audio", "video"}:
                return error(request, "operation")
            try:
                from .decode import decode_source
                return dict(envelope(request), type="completed", result=decode_source(request))
            except Exception:
                return dict(envelope(request), type="error", error={"code": "source_decode", "message": "Source decoding failed; check supported media and trusted decoder configuration."})
        kinds = {"html"} if discovering else ({"pdf", "docx", "pptx", "xlsx"} if advanced else {"pdf", "txt", "md", "html"})
        if source["kind"] not in kinds:
            return error(request, "operation")
        from .extract import extract, ExtractionError
        try:
            if discovering:
                from .discover import discover_links
                result = discover_links(request)
            else:
                result = extract(request)
        except ExtractionError as failure:
            return dict(envelope(request), type="error", error={
                "code": failure.code, "message": {
                    "dependency": "Advanced extraction dependencies are unavailable. Install the optional courses-advanced dependencies.",
                    "assets": "Advanced extraction models are missing or invalid. Provision the verified model bundle.",
                    "structure": "Document structure or substantive text provenance is unavailable.",
                    "archive": "Office archive is unsafe or unsupported.",
                    "format": "Advanced document conversion failed or the format is unsupported.",
                }.get(failure.code, "Course extraction failed.")})
        except Exception:
            return dict(envelope(request), type="error", error={
                "code": "limit", "message": "Course extraction failed."})
        return dict(envelope(request), type="completed", result=result)
    if request["operation"] != "probe":
        return error(request, "operation")
    return dict(envelope(request), type="completed",
                result={"worker": "courses", "operations": ["probe"]})


def main():
    while True:
        line = sys.stdin.buffer.readline(MAX_REQUEST + 1)
        if not line:
            return
        terminal = len(line) > MAX_REQUEST or not line.endswith(b"\n")
        if len(line) > MAX_REQUEST:
            reply = error({}, "limit")
        elif terminal:
            reply = error({}, "protocol")
        else:
            reply = respond(line)
        encoded = (json.dumps(reply, separators=(",", ":")) + "\n").encode("utf-8")
        if len(encoded) > MAX_REQUEST:
            raise RuntimeError("Worker reply exceeds limit")
        sys.stdout.buffer.write(encoded)
        sys.stdout.buffer.flush()
        if terminal:
            return


if __name__ == "__main__":
    main()
