"""Mixed Architect builtins exercise real HTTP, never operator configuration."""
import json
import threading
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

import pytest
import requests


@contextmanager
def recording_service(responses=None, tls_context=None):
    calls = []
    responses = {} if responses is None else responses

    class Handler(BaseHTTPRequestHandler):
        def do_GET(self):
            calls.append((self.command, self.path, dict(self.headers)))
            if self.path == "/redirect":
                self.send_response(302)
                self.send_header("Location", "/escaped")
                self.end_headers()
                return
            self.respond({"ok": True})

        def respond(self, default):
            status, data, headers = responses.get(self.path, (200, default, {}))
            body = json.dumps(data).encode()
            self.send_response(status)
            for key, value in headers.items():
                self.send_header(key, value)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def do_POST(self):
            calls.append((self.command, self.path, dict(self.headers)))
            self.rfile.read(int(self.headers.get("Content-Length", "0")))
            self.respond("test-jwt" if self.path == "/api/v0/authenticate" else {"ok": True})

        def log_message(self, *_args):
            pass

    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    if tls_context:
        server.socket = tls_context.wrap_socket(server.socket, server_side=True)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        yield server.server_port, calls
    finally:
        server.shutdown()
        server.server_close()
        thread.join()


def test_real_pinned_transport_rejects_redirect_alias_and_unknown_origin(monkeypatch):
    from ccie_sidecar.agents.structured_architect_builtins import BuiltinSession

    with recording_service() as (port, calls):
        origin = f"http://builtin.invalid:{port}"
        monkeypatch.setenv("HTTP_PROXY", "http://127.0.0.1:1")
        session = BuiltinSession([origin], [], resolver=lambda _host: ["127.0.0.1"])
        assert session.get(origin + "/inventory").status_code == 200
        assert calls[-1][2]["Host"] == f"builtin.invalid:{port}"
        assert len(calls) == 1
        with pytest.raises(ValueError, match="redirect"):
            session.get(origin + "/redirect")
        assert [call[1] for call in calls] == ["/inventory", "/redirect"]
        with pytest.raises(ValueError):
            session.get(f"http://other.invalid:{port}/inventory")
        blocked = BuiltinSession([origin], [f"http://custom.invalid:{port}"], resolver=lambda _host: ["127.0.0.1"])
        with pytest.raises(ValueError, match="custom"):
            blocked.get(origin + "/inventory")
        assert len(calls) == 2


def test_existing_clients_use_injected_transport_for_api_and_auth():
    from ccie_sidecar.agents.structured_architect_builtins import BuiltinSession
    from ccie_sidecar.cml import CmlClient
    from ccie_sidecar.grafana import GrafanaClient

    with recording_service() as (port, calls):
        origin = f"http://builtin.invalid:{port}"
        factory = lambda: BuiltinSession([origin], [], resolver=lambda _host: ["127.0.0.1"])
        grafana = GrafanaClient({"url": origin, "token": "test-token"}, session_factory=factory)
        assert grafana.call("GET", "/api/health")["status_code"] == 200
        # The HTTPS-only CML client uses the same real session; the purpose-built
        # test subclass changes only its configured scheme, not request dispatch.
        class HttpCml(CmlClient):
            def _base_url(self):
                return origin + "/api/v0"

        cml = HttpCml({"host": "builtin.invalid", "username": "test", "password": "test-password"}, session_factory=factory)
        assert cml.call("GET", "/labs")["status_code"] == 200
        assert [call[1] for call in calls] == ["/api/health", "/api/v0/authenticate", "/api/v0/labs"]
        assert calls[0][2]["Authorization"] == "Bearer test-token"
        assert calls[-1][2]["Authorization"] == "Bearer test-jwt"


def test_structured_read_policy_rejects_exec_proxy_writes_and_overrides_before_http():
    from ccie_sidecar.agents.structured_architect_builtins import _build_read_tool

    class Client:
        def __init__(self):
            self.calls = []

        def call(self, *args, **kwargs):
            self.calls.append((args, kwargs))
            return {"status_code": 200, "data": [], "error": None}

    client = Client()
    tool = _build_read_tool("grafana", client)
    tool.invoke({"method": "GET", "path": "/api/health"})
    assert len(client.calls) == 1
    for request in (
        {"method": "POST", "path": "/api/health"},
        {"method": "GET", "path": "/api/datasources/proxy/1"},
        {"method": "GET", "path": "/api/../admin"},
        {"method": "GET", "path": "/api/%2e%2e/admin"},
        {"method": "GET", "path": "https://different.invalid/api/health"},
        {"method": "GET", "path": "/api/health", "query_params": {"Authorization": "override"}},
        {"method": "GET", "path": "/api/health", "body": {"code": "danger"}},
        {"method": "GET", "path": "/api/health", "headers": {"Host": "different.invalid"}},
    ):
        with pytest.raises((ValueError, TypeError)):
            tool.invoke(request)
    assert len(client.calls) == 1


def test_tls_pin_preserves_sni_hostname_verification_and_host(tmp_path):
    import datetime
    import ssl
    from cryptography import x509
    from cryptography.hazmat.primitives import hashes, serialization
    from cryptography.hazmat.primitives.asymmetric import rsa
    from cryptography.x509.oid import NameOID
    from ccie_sidecar.agents.structured_architect_builtins import BuiltinSession

    key = rsa.generate_private_key(public_exponent=65537, key_size=2048)
    name = x509.Name([x509.NameAttribute(NameOID.COMMON_NAME, "builtin.invalid")])
    now = datetime.datetime.now(datetime.timezone.utc)
    certificate = (x509.CertificateBuilder().subject_name(name).issuer_name(name)
        .public_key(key.public_key()).serial_number(x509.random_serial_number())
        .not_valid_before(now - datetime.timedelta(minutes=1)).not_valid_after(now + datetime.timedelta(days=1))
        .add_extension(x509.SubjectAlternativeName([x509.DNSName("builtin.invalid")]), critical=False)
        .add_extension(x509.BasicConstraints(ca=True, path_length=None), critical=True)
        .sign(key, hashes.SHA256()))
    cert_path, key_path = tmp_path / "cert.pem", tmp_path / "key.pem"
    cert_path.write_bytes(certificate.public_bytes(serialization.Encoding.PEM))
    key_path.write_bytes(key.private_bytes(serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8, serialization.NoEncryption()))
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(cert_path, key_path)
    names = []
    context.set_servername_callback(lambda _socket, server_name, _context: names.append(server_name))
    with recording_service(tls_context=context) as (port, calls):
        origin = f"https://builtin.invalid:{port}"
        session = BuiltinSession([origin], [], resolver=lambda _host: ["127.0.0.1"])
        assert session.get(origin + "/inventory", verify=str(cert_path)).status_code == 200
        assert names == ["builtin.invalid"]
        assert calls[0][2]["Host"] == f"builtin.invalid:{port}"
        # Existing Verify SSL=False behavior remains available through the
        # pinned adapter, not by mounting a transport that bypasses the policy.
        with pytest.warns(requests.packages.urllib3.exceptions.InsecureRequestWarning):
            assert session.get(origin + "/inventory", verify=False).status_code == 200
        assert names[-1] == "builtin.invalid"


def test_meraki_pagination_cannot_leave_origin_or_reach_other_builtin_paths():
    from ccie_sidecar.agents.structured_architect_builtins import BuiltinSession
    from ccie_sidecar.meraki import MerakiClient

    responses = {}
    with recording_service(responses=responses) as (port, calls):
        origin = f"http://builtin.invalid:{port}"
        # Use the real Meraki client and real Session; only the configured test
        # scheme/root changes, never the production request implementation.
        class LocalMeraki(MerakiClient):
            def _url(self, path):
                return origin + "/api/v1" + path

        factory = lambda: BuiltinSession([origin], [], resolver=lambda _host: ["127.0.0.1"],
            request_rules=(("GET", r"/api/v1/organizations"),))
        client = LocalMeraki({"api_key": "test-meraki-key"}, session_factory=factory)
        for link in (origin + "/api/v1/proxy/escape", f"http://other.invalid:{port}/api/v1/organizations", origin + "/api/v1/organizations?_method=DELETE"):
            responses["/api/v1/organizations"] = (200, [{"id": "1"}], {"Link": f'<{link}>; rel="next"'})
            before = len(calls)
            result = client.call("GET", "/organizations")
            assert result["error"]
            assert len(calls) == before + 1
        responses["/api/v1/organizations"] = (200, [{"id": "1"}], {"Link": f'<{origin}/api/v1/organizations?startingAfter=1>; rel="next"'})
        responses["/api/v1/organizations?startingAfter=1"] = (200, [{"id": "2"}], {})
        result = client.call("GET", "/organizations")
        assert result["data"] == [{"id": "1"}, {"id": "2"}]
        assert calls[-1][2]["Authorization"] == "Bearer test-meraki-key"


def test_dns_rebinding_exclusions_and_metadata_are_checked_at_actual_pool():
    from ccie_sidecar.agents.structured_architect_builtins import BuiltinSession

    with recording_service() as (port, calls):
        origin = f"http://builtin.invalid:{port}"
        answers = iter((["127.0.0.1"], ["169.254.169.254"]))
        session = BuiltinSession([origin], [], resolver=lambda _host: next(answers))
        with pytest.raises(ValueError, match="unsafe"):
            session.get(origin + "/inventory")
        assert not calls
        for address in ("169.254.169.254", "0.0.0.0", "::", "fe80::1", "::ffff:169.254.169.254", "100.100.100.200", "fd00:ec2::254"):
            session = BuiltinSession([origin], [], resolver=lambda _host, ip=address: [ip])
            with pytest.raises(ValueError):
                session.get(origin + "/inventory")
        assert not calls


def test_cookie_auth_is_private_same_origin_and_never_ambient():
    from ccie_sidecar.agents.structured_architect_builtins import BuiltinSession
    from ccie_sidecar.aci import AciClient

    responses = {"/api/aaaLogin.json": (200, {}, {"Set-Cookie": "APIC-cookie=test-apic; Path=/"})}
    with recording_service(responses=responses) as (port, calls):
        origin = f"http://builtin.invalid:{port}"
        class HttpAci(AciClient):
            def _base_url(self):
                return origin
        client = HttpAci({"host": "builtin.invalid", "username": "test", "password": "test-password"},
            session_factory=lambda: BuiltinSession([origin], [], resolver=lambda _host: ["127.0.0.1"], auth_cookies=True))
        assert client.call("GET", "/api/node/class/fabricNode.json")["status_code"] == 200
        assert calls[-1][2]["Cookie"] == "APIC-cookie=test-apic"
        other = BuiltinSession([origin], [], resolver=lambda _host: ["127.0.0.1"])
        other.get(origin + "/inventory", headers={"Cookie": "ambient=forbidden"})
        assert "Cookie" not in calls[-1][2]
        with pytest.raises(ValueError):
            client._session.get(f"http://other.invalid:{port}/inventory")


def test_mixed_meraki_returns_one_bounded_page_and_safe_continuation():
    from ccie_sidecar.agents.structured_architect_builtins import BuiltinSession, _build_read_tool
    from ccie_sidecar.meraki import MerakiClient

    responses = {}
    with recording_service(responses=responses) as (port, calls):
        origin = f"http://builtin.invalid:{port}"
        first = [{"id": str(i), "description": "x" * 2048} for i in range(10)]
        for page in range(4):
            suffix = "?perPage=10" if page == 0 else f"?perPage=10&startingAfter={page * 10}"
            following = f"<{origin}/api/v1/organizations?perPage=10&startingAfter={(page + 1) * 10}>; rel=next"
            responses["/api/v1/organizations" + suffix] = (200, first, {"Link": following} if page < 3 else {})
        class LocalMeraki(MerakiClient):
            def _url(self, path):
                return origin + "/api/v1" + path
        client = LocalMeraki({"api_key": "test-meraki-key"}, session_factory=lambda: BuiltinSession(
            [origin], [], resolver=lambda _host: ["127.0.0.1"], request_rules=(("GET", r"/api/v1/organizations"),)))
        tool = _build_read_tool("meraki", client)
        result = json.loads(tool.invoke({"method": "GET", "path": "/organizations", "query_params": {"perPage": 10}}))
        assert result.get("data") == first
        assert len(calls) == 1
        assert result["pagination"]["has_more"] is True
        assert result["pagination"]["next"] == {
            "method": "GET", "path": "/organizations", "query_params": {"perPage": 10, "startingAfter": "10"},
        }
        assert origin not in json.dumps(result)
        next_result = json.loads(tool.invoke(result["pagination"]["next"]))
        assert next_result["data"] == first
        assert len(calls) == 2
        for link in (f"http://private-custom.invalid:{port}/api/v1/organizations?startingAfter=10",
                     origin + "/api/v1/proxy/escape?startingAfter=10",
                     origin + "/api/v1/organizations?startingAfter=10&api_key=forbidden"):
            responses["/api/v1/organizations?perPage=10"] = (200, first, {"Link": f'<{link}>; rel=next'})
            before = len(calls)
            result = json.loads(tool.invoke({"method": "GET", "path": "/organizations"}))
            assert result["data"] == first
            assert result["pagination"]["next"] is None
            assert result["pagination"]["error"]
            assert link not in json.dumps(result)
            assert len(calls) == before + 1


def test_stop_after_first_page_blocks_next_http_and_new_tool_invocation():
    from ccie_sidecar.agents.structured_architect_builtins import BuiltinSession, _build_read_tool
    from ccie_sidecar.meraki import MerakiClient

    responses = {}
    with recording_service(responses=responses) as (port, calls):
        origin = f"http://builtin.invalid:{port}"
        responses["/api/v1/organizations?perPage=10"] = (
            200, [{"id": "1"}], {"Link": f'<{origin}/api/v1/organizations?startingAfter=1>; rel=next'})
        class LocalMeraki(MerakiClient):
            def _url(self, path):
                return origin + "/api/v1" + path
        check = lambda: not calls
        session = BuiltinSession([origin], [], resolver=lambda _host: ["127.0.0.1"], cancel_check=check)
        client = LocalMeraki({"api_key": "test-meraki-key"}, session_factory=lambda: session)
        tool = _build_read_tool("meraki", client, cancel_check=check)
        page = json.loads(tool.invoke({"method": "GET", "path": "/organizations"}))
        assert page["data"] == [{"id": "1"}]
        assert len(calls) == 1
        # A subsequent model-selected tool call is rejected before client work.
        with pytest.raises(ValueError, match="cancel"):
            tool.invoke(page["pagination"]["next"])
        # Existing client pagination/auth retry loops cannot bypass the same gate.
        with pytest.raises(ValueError, match="cancel"):
            session.get(origin + "/api/v1/organizations?startingAfter=1")
        assert len(calls) == 1


def test_stop_during_dns_is_checked_again_before_actual_pool_admission():
    from ccie_sidecar.agents.structured_architect_builtins import BuiltinSession

    active, resolutions = [True], []
    with recording_service() as (port, calls):
        origin = f"http://builtin.invalid:{port}"
        def resolver(_host):
            resolutions.append(_host)
            if len(resolutions) == 2:
                active[0] = False
            return ["127.0.0.1"]
        session = BuiltinSession([origin], [], resolver=resolver, cancel_check=lambda: active[0])
        with pytest.raises(ValueError, match="cancel"):
            session.get(origin + "/inventory")
        assert len(resolutions) == 2
        assert not calls
        def broken_control():
            raise RuntimeError("private-control-capability")
        session = BuiltinSession([origin], [], resolver=lambda _host: ["127.0.0.1"], cancel_check=broken_control)
        with pytest.raises(ValueError, match="cancel") as stopped:
            session.get(origin + "/inventory")
        assert "private-control-capability" not in str(stopped.value)
        assert not calls


def test_stop_prevents_cml_reauthentication_after_unauthorized_inventory_response():
    from ccie_sidecar.agents.structured_architect_builtins import BuiltinSession
    from ccie_sidecar.cml import CmlClient

    responses = {"/api/v0/labs": (401, {"error": "expired"}, {})}
    with recording_service(responses=responses) as (port, calls):
        origin = f"http://builtin.invalid:{port}"
        class HttpCml(CmlClient):
            def _base_url(self):
                return origin + "/api/v0"
        client = HttpCml({"host": "builtin.invalid", "username": "test", "password": "test-password"},
            session_factory=lambda: BuiltinSession([origin], [], resolver=lambda _host: ["127.0.0.1"], cancel_check=lambda: len(calls) < 2))
        result = client.call("GET", "/labs")
        assert result["error"]
        assert [call[1] for call in calls] == ["/api/v0/authenticate", "/api/v0/labs"]


def test_legacy_adapter_retry_settings_cannot_skip_cancel_admission():
    from urllib3.util.retry import Retry
    from ccie_sidecar.agents.structured_architect_builtins import BuiltinSession

    with recording_service(responses={"/inventory": (503, {}, {})}) as (port, calls):
        origin = f"http://builtin.invalid:{port}"
        session = BuiltinSession([origin], [], resolver=lambda _host: ["127.0.0.1"], cancel_check=lambda: not calls)
        # Legacy Zabbix configures retries on its session's adapter. A retry
        # inside urllib3 never re-enters Session.send or rechecks native Stop.
        session.get_adapter(origin).max_retries = Retry(total=1, status=1, status_forcelist=[503], raise_on_status=False)
        assert session.get(origin + "/inventory").status_code == 503
        assert len(calls) == 1


def test_public_fmc_domain_template_reaches_recording_http_for_uuid_and_configured_placeholder():
    from ccie_sidecar import fmc
    from ccie_sidecar.agents.structured_architect_builtins import BuiltinSession, _build_read_tool, _request_rules

    domain = "11111111-2222-3333-4444-555555555555"
    inventory = f"/api/fmc_config/v1/domain/{domain}/devices/devicerecords"
    template = "/api/fmc_config/v1/domain/{domainUUID}/devices/devicerecords"
    responses = {
        "/api/fmc_platform/v1/auth/generatetoken": (
            204, None, {"X-auth-access-token": "synthetic-fmc-token", "DOMAIN_UUID": domain}),
        inventory: (200, {"items": [{"id": "test-device"}]}, {}),
    }
    with recording_service(responses=responses) as (port, calls):
        origin = f"http://builtin.invalid:{port}"
        class HttpFmc(fmc.FmcClient):
            def _base_url(self):
                return origin
        config = {"host": "builtin.invalid", "username": "test", "password": "synthetic-password"}
        probe = HttpFmc(config)
        rules = _request_rules("fmc", probe, fmc, (origin,))
        client = HttpFmc(config, session_factory=lambda: BuiltinSession(
            [origin], [], resolver=lambda _host: ["127.0.0.1"], request_rules=rules))
        tool = _build_read_tool("fmc", client)
        for path in (inventory, template):
            result = json.loads(tool.invoke({"method": "GET", "path": path}))
            assert result["status_code"] == 200
            assert result["data"]["items"] == [{"id": "test-device"}]
        assert [call[1] for call in calls] == ["/api/fmc_platform/v1/auth/generatetoken", inventory, inventory]
        assert all(call[2]["X-auth-access-token"] == "synthetic-fmc-token" for call in calls[1:])
        for invalid in ("../proxy", "x%2fproxy", "x/exec", "x" * 129):
            with pytest.raises(ValueError):
                tool.invoke({"method": "GET", "path": template.replace("{domainUUID}", invalid)})
        assert len(calls) == 3


def test_all_rest_registry_clients_assemble_without_sandbox_or_secret_disclosure(monkeypatch):
    import importlib
    from ccie_sidecar.agents import structured_architect_builtins as builtins

    config = {"host": "builtin.invalid", "url": "https://builtin.invalid", "username": "test",
              "password": "secret-password", "token": "secret-token", "api_key": "secret-key",
              "api_secret": "secret-api-secret", "api_token": "secret-mist-token", "org_id": "testorg",
              "client_id": "test-client", "client_password": "secret-client-password", "region": "nam"}
    for vendor in builtins._CLIENTS:
        if vendor == "devnet":
            continue
        source = "meraki" if vendor == "cisco_workflows" else vendor
        module = importlib.import_module(f"ccie_sidecar.{source}_config")
        monkeypatch.setattr(module, f"get_{source}_config", lambda: dict(config))
    tools, diagnostics = builtins.build_structured_builtin_tools(["https://private-custom.invalid:9443"])
    assert {tool.name for tool in tools} == {f"{vendor}_api_call" for vendor in builtins._CLIENTS}
    assert len(tools) == 20
    visible = json.dumps([diagnostics, [(tool.name, tool.description, tool.args) for tool in tools]])
    for secret in ("private-custom.invalid", "secret-password", "secret-token", "secret-key", "secret-api-secret"):
        assert secret not in visible
    assert all(name not in {tool.name for tool in tools} for name in ("execute_python_code", "task", "shell", "browser", "mcp"))
    for vendor in builtins.READ_PATHS:
        tool = next(tool for tool in tools if tool.name == f"{vendor}_api_call")
        for path in ("/exec", "/proxy", "/script", "/jobs", "@private-custom.invalid/escape"):
            with pytest.raises(ValueError):
                tool.invoke({"method": "GET", "path": path})
