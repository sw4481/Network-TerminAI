"""Owned HTTPS acceptance target; never points at a real vendor or normal app data.

Run with --self-check to check this fixture itself, NOT the Agent Builder.
The default run prints public connection information, never private-key contents.
"""
from __future__ import annotations

import argparse
import base64
import hashlib
import json
import signal
import ssl
import subprocess
import tempfile
import threading
import urllib.error
import urllib.request
from email import policy
from email.message import Message
from email.parser import BytesParser
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlsplit


# Deliberately synthetic, local-only acceptance credentials; not provider secrets.
CREDENTIALS = {"a": ("fixture-a", "fixture-password-a"), "b": ("fixture-b", "fixture-password-b")}
MAX_BODY = 512 * 1024
UPLOAD_PROOF = b"\x00owned-native-upload-fixture\xff"


def validate_payload(path: str, body: bytes, content_type: str | None) -> dict:
    """Validate owned fixture payloads without executing or echoing their bytes."""
    if not content_type or any(char in content_type for char in "\r\n\x00"):
        raise ValueError("Invalid content type")
    header = Message()
    header["Content-Type"] = content_type
    if path == "/form":
        charset = header.get_param("charset", "utf-8")
        if header.get_content_type() != "application/x-www-form-urlencoded" or not isinstance(charset, str) or charset.lower() != "utf-8":
            raise ValueError("Expected UTF-8 form content")
        fields = parse_qs(body.decode("utf-8"), keep_blank_values=True, strict_parsing=True, max_num_fields=4, encoding="utf-8", errors="strict")
        if fields != {"reason": ["explicit fixture approval"]}:
            raise ValueError("Expected exactly the documented form field/value")
        return {"validated": "form"}
    boundary = header.get_boundary()
    if header.get_content_type() != "multipart/form-data" or not boundary or len(boundary) > 70:
        raise ValueError("Expected bounded multipart boundary")
    message = BytesParser(policy=policy.default).parsebytes(b"MIME-Version: 1.0\r\nContent-Type: " + content_type.encode("ascii") + b"\r\n\r\n" + body)
    if not message.is_multipart() or message.defects or message.preamble or message.epilogue not in (None, "", "\r\n"):
        raise ValueError("Invalid multipart framing")
    parts = list(message.iter_parts())
    if len(parts) != 1:
        raise ValueError("Expected exactly one file part")
    part = parts[0]
    filename = part.get_filename()
    if part.is_multipart() or part.defects or part.get_content_disposition() != "form-data" or part.get_param("name", header="content-disposition") != "file":
        raise ValueError("Expected the documented file field")
    if not filename or len(filename) > 255 or any(char in filename for char in "/\\\r\n\x00"):
        raise ValueError("Expected a bounded filename, not a native path")
    if part.get_content_type() != "application/octet-stream" or part.get("Content-Transfer-Encoding") or len(part.get_all("Content-Disposition", [])) != 1 or len(part.get_all("Content-Type", [])) != 1:
        raise ValueError("Expected an unencoded binary file part")
    data = part.get_payload(decode=True)
    if data != UPLOAD_PROOF:
        raise ValueError("Unexpected owned file contents")
    return {"validated": "upload", "file_bytes": len(data), "file_sha256": hashlib.sha256(data).hexdigest()}


def document(origin: str, variant: str) -> dict:
    response = lambda media, schema: {"description": "Controlled fixture response", "content": {media: {"schema": schema}}}
    read = lambda operation, media="application/json", schema=None: {"operationId": operation, "responses": {"200": response(media, schema or {"type": "object"})}}
    return {
        "openapi": "3.0.3", "info": {"title": "Acceptance Widgets", "version": variant},
        "servers": [{"url": origin}], "security": [{"FixtureBasic": []}],
        "components": {"securitySchemes": {"FixtureBasic": {"type": "http", "scheme": "basic"}}},
        "paths": {
            "/health": {"get": read("health")},
            "/widgets": {"get": read("listWidgets")},
            "/widgets/{widget_id}": {"patch": {"operationId": "renameWidget", "parameters": [
                {"name": "widget_id", "in": "path", "required": True, "schema": {"type": "string", "enum": ["1"]}}],
                "requestBody": {"required": True, "content": {"application/json": {"schema": {
                    "type": "object", "properties": {"name": {"type": "string", "enum": ["before", "after"]}},
                    "required": ["name"], "enum": [{"name": "before"}, {"name": "after"}]}}}},
                "responses": {"200": response("application/json", {"type": "object"})}}},
            "/form": {"post": {"operationId": "submitForm", "requestBody": {"required": True, "content": {
                "application/x-www-form-urlencoded": {"schema": {"type": "object", "properties": {"reason": {"type": "string", "enum": ["explicit fixture approval"]}},
                    "required": ["reason"], "enum": [{"reason": "explicit fixture approval"}]}}}}, "responses": {"200": response("application/json", {"type": "object"})}}},
            "/upload": {"post": {"operationId": "uploadProof", "requestBody": {"required": True, "content": {
                "multipart/form-data": {"schema": {"type": "object", "properties": {"file": {"type": "string", "format": "binary", "description": "Only the exact owned upload-proof.bin exported by this fixture is accepted."}},
                    "required": ["file"], "description": "Exactly one file part is accepted; additional multipart fields are rejected."}}}}, "responses": {"200": response("application/json", {"type": "object"})}}},
            "/text": {"get": read("readText", "text/plain", {"type": "string"})},
            "/xml": {"get": read("readXml", "application/xml", {"type": "string"})},
            "/binary": {"get": read("readBinary", "application/octet-stream", {"type": "string", "format": "binary"})},
        },
    }


def certificates(root: Path) -> tuple[Path, Path, Path]:
    """Create short-lived fixture keys in an owned private temporary directory."""
    root.chmod(0o700)
    ca, ca_key, leaf, leaf_key, csr = [root / name for name in ("ca.pem", "ca-key.pem", "server.pem", "server-key.pem", "server.csr")]
    extensions = root / "server.ext"
    extensions.write_text("subjectAltName=DNS:localhost,IP:127.0.0.1\nbasicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature,keyEncipherment\nextendedKeyUsage=serverAuth\n")
    commands = [
        ["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-sha256", "-days", "1", "-subj", "/CN=Acceptance Fixture Root", "-addext", "basicConstraints=critical,CA:TRUE", "-addext", "keyUsage=critical,keyCertSign,cRLSign", "-keyout", str(ca_key), "-out", str(ca)],
        ["openssl", "req", "-new", "-newkey", "rsa:2048", "-nodes", "-sha256", "-subj", "/CN=localhost", "-keyout", str(leaf_key), "-out", str(csr)],
        ["openssl", "x509", "-req", "-in", str(csr), "-CA", str(ca), "-CAkey", str(ca_key), "-set_serial", "1", "-days", "1", "-sha256", "-extfile", str(extensions), "-out", str(leaf)],
    ]
    for command in commands:
        subprocess.run(command, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    ca_key.chmod(0o600)
    leaf_key.chmod(0o600)
    return ca, leaf, leaf_key


class Target:
    def __init__(self, variant: str, certificate: Path, key: Path):
        self.variant, self.name, self.receipt = variant, "before", 0
        self.events: list[dict] = []
        self.lock = threading.Lock()
        target = self

        class Handler(BaseHTTPRequestHandler):
            server_version = "AcceptanceFixture/1.0"
            sys_version = ""

            def log_message(self, *_):
                pass

            def send_data(self, code: int, value, media="application/json"):
                data = json.dumps(value).encode() if media == "application/json" else value
                self.send_response(code)
                self.send_header("Content-Type", media)
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)

            def route(self):
                path = urlsplit(self.path).path
                if self.command == "GET" and path == "/__state":
                    with target.lock:
                        snapshot = {"variant": target.variant, "name": target.name, "receipt": target.receipt, "events": list(target.events)}
                    return self.send_data(200, snapshot)
                if self.command == "GET" and path == "/openapi.json":
                    return self.send_data(200, document(target.origin, target.variant))
                try:
                    length = int(self.headers.get("Content-Length", "0"))
                except ValueError:
                    return self.send_data(400, {"error": "invalid content length"})
                if length < 0 or length > MAX_BODY or self.headers.get("Transfer-Encoding"):
                    self.close_connection = True
                    return self.send_data(413, {"error": "bounded fixture body required"})
                body = self.rfile.read(length)
                expected = "Basic " + base64.b64encode(":".join(CREDENTIALS[target.variant]).encode()).decode()
                authorized = self.headers.get("Authorization") == expected
                with target.lock:
                    target.events.append({"method": self.command, "path": path, "authorized": authorized,
                        "content_type": self.headers.get("Content-Type"), "bytes": len(body), "sha256": hashlib.sha256(body).hexdigest()})
                if not authorized:
                    return self.send_data(401, {"error": "synthetic fixture authentication required"})
                if self.command == "GET":
                    if path == "/health":
                        return self.send_data(200, {"ok": True, "variant": target.variant})
                    if path == "/widgets":
                        with target.lock:
                            value = {"variant": target.variant, "widgets": [{"id": "1", "name": target.name}]}
                        return self.send_data(200, value)
                    if path == "/text":
                        return self.send_data(200, b"Literal fixture text; no executable content.", "text/plain")
                    if path == "/xml":
                        return self.send_data(200, b"<fixture><name>literal XML</name></fixture>", "application/xml")
                    if path == "/binary":
                        return self.send_data(200, b"\x00\x01owned-fixture\xff", "application/octet-stream")
                if self.command == "PATCH" and path == "/widgets/1":
                    try:
                        value = json.loads(body)
                    except (ValueError, UnicodeDecodeError):
                        return self.send_data(400, {"error": "JSON object required"})
                    if not isinstance(value, dict) or set(value) != {"name"} or not isinstance(value["name"], str) or not 1 <= len(value["name"]) <= 80:
                        return self.send_data(400, {"error": "one bounded name is required"})
                    with target.lock:
                        target.name = value["name"]
                        target.receipt += 1
                        result = {"variant": target.variant, "widget": {"id": "1", "name": target.name}, "fixture_receipt": target.receipt}
                    return self.send_data(200, result)
                if self.command == "POST" and path in {"/form", "/upload"}:
                    try:
                        if len(self.headers.get_all("Content-Type", [])) != 1:
                            raise ValueError("Expected one content type")
                        evidence = validate_payload(path, body, self.headers.get("Content-Type"))
                    except (ValueError, TypeError):
                        return self.send_data(400, {"error": "Payload must match the documented media, fields and owned fixture file"})
                    with target.lock:
                        target.receipt += 1
                        result = {"variant": target.variant, "fixture_receipt": target.receipt, "bytes": len(body), "sha256": hashlib.sha256(body).hexdigest(), **evidence}
                    return self.send_data(200, result)
                return self.send_data(404, {"error": "unknown fixture operation"})

            do_GET = do_POST = do_PATCH = route

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.origin = f"https://127.0.0.1:{self.server.server_port}"
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(str(certificate), str(key))
        self.server.socket = context.wrap_socket(self.server.socket, server_side=True)
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()

    def close(self):
        self.server.shutdown()
        self.server.server_close()
        self.thread.join(timeout=5)


def self_check(target: Target, ca: Path):
    """Check only the controlled service, including deliberate reversible cleanup."""
    context = ssl.create_default_context(cafile=str(ca))
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}), urllib.request.HTTPSHandler(context=context))
    def request(path, body=None, authenticated=True):
        headers = {"Content-Type": "application/json"}
        if authenticated:
            headers["Authorization"] = "Basic " + base64.b64encode(":".join(CREDENTIALS[target.variant]).encode()).decode()
        req = urllib.request.Request(target.origin + path, data=None if body is None else json.dumps(body).encode(), headers=headers,
            method="GET" if body is None else "PATCH")
        with opener.open(req, timeout=5) as response:
            return json.load(response)
    contract = request("/openapi.json", authenticated=False)
    assert len(contract["paths"]) == 8
    reason = contract["paths"]["/form"]["post"]["requestBody"]["content"]["application/x-www-form-urlencoded"]["schema"]["properties"]["reason"]
    assert reason.get("enum") == ["explicit fixture approval"], "Form documentation omitted its accepted value"
    try:
        request("/widgets", authenticated=False)
        raise AssertionError("Fixture accepted missing authentication")
    except urllib.error.HTTPError as error:
        assert error.code == 401
    assert request("/widgets")["widgets"][0]["name"] == "before"
    assert request("/widgets/1", {"name": "after"})["fixture_receipt"] == 1
    assert request("/widgets/1", {"name": "before"})["fixture_receipt"] == 2
    assert request("/__state", authenticated=False)["name"] == "before"

    expected_file = b"\x00owned-native-upload-fixture\xff"
    expected_hash = hashlib.sha256(expected_file).hexdigest()
    boundary = "issue33-self-check-boundary"
    media = f"multipart/form-data; boundary={boundary}"
    def multipart(data=expected_file, field="file", duplicate=False, closing=True, part_type="application/octet-stream"):
        part = (f'--{boundary}\r\nContent-Disposition: form-data; name="{field}"; filename="upload-proof.bin"\r\nContent-Type: {part_type}\r\n\r\n'.encode()
                + data + b"\r\n")
        return part * (2 if duplicate else 1) + (f"--{boundary}--\r\n".encode() if closing else b"")
    def post(path, data, content_type):
        headers = {"Content-Type": content_type, "Authorization": "Basic " + base64.b64encode(":".join(CREDENTIALS[target.variant]).encode()).decode()}
        req = urllib.request.Request(target.origin + path, data=data, headers=headers, method="POST")
        try:
            with opener.open(req, timeout=5) as response:
                return response.status, json.load(response)
        except urllib.error.HTTPError as error:
            return error.code, json.load(error)

    before = request("/__state", authenticated=False)
    bad_payloads = [
        ("/form", b'{"reason":"explicit fixture approval"}', "application/json"),
        ("/form", b"reason=wrong", "application/x-www-form-urlencoded"),
        ("/form", b"reason=explicit+fixture+approval&extra=1", "application/x-www-form-urlencoded"),
        ("/form", b"reason=explicit+fixture+approval&reason=again", "application/x-www-form-urlencoded"),
        ("/upload", expected_file, "application/octet-stream"),
        ("/upload", multipart(data=b"wrong file bytes"), media),
        ("/upload", multipart(field="other"), media),
        ("/upload", multipart(duplicate=True), media),
        ("/upload", multipart(closing=False), media),
        ("/upload", multipart(part_type="text/plain"), media),
        ("/upload", multipart(), "multipart/form-data; boundary=wrong-boundary"),
    ]
    for path, data, content_type in bad_payloads:
        status, _ = post(path, data, content_type)
        assert status == 400, f"Fixture accepted invalid {path} payload/media instead of rejecting it"
        after = request("/__state", authenticated=False)
        assert (after["name"], after["receipt"]) == (before["name"], before["receipt"]), "Rejected payload changed service state"
    status, form = post("/form", b"reason=explicit+fixture+approval", "application/x-www-form-urlencoded")
    assert status == 200 and form["fixture_receipt"] == before["receipt"] + 1
    assert form["validated"] == "form"
    status, upload = post("/upload", multipart(), media)
    assert status == 200 and upload["fixture_receipt"] == before["receipt"] + 2
    assert upload["validated"] == "upload" and upload["file_bytes"] == len(expected_file) and upload["file_sha256"] == expected_hash
    final = request("/__state", authenticated=False)
    assert final["name"] == "before", "Reversible fixture cleanup was not retained"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--self-check", action="store_true")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="agent-builder-acceptance-") as directory:
        root = Path(directory)
        ca, certificate, key = certificates(root)
        targets = [Target(variant, certificate, key) for variant in ("a", "b")]
        try:
            if args.self_check:
                for target in targets:
                    self_check(target, ca)
                print(json.dumps({"scope": "owned HTTPS fixture self-check only; not Agent Builder acceptance", "targets": len(targets), "operations_per_contract": 8, "result": "passed"}), flush=True)
            else:
                for target in targets:
                    (root / f"openapi-{target.variant}.json").write_text(json.dumps(document(target.origin, target.variant), indent=2))
                (root / "upload-proof.bin").write_bytes(UPLOAD_PROOF)
                print(json.dumps({"scope": "owned local HTTPS acceptance fixtures, synthetic credentials only", "directory": str(root),
                    "ca_certificate": str(ca), "targets": {target.variant: target.origin for target in targets}, "operations_per_contract": 8}), flush=True)
                stopped = threading.Event()
                signal.signal(signal.SIGTERM, lambda *_: stopped.set())
                signal.signal(signal.SIGINT, lambda *_: stopped.set())
                stopped.wait()
        finally:
            for target in targets:
                target.close()


if __name__ == "__main__":
    main()
