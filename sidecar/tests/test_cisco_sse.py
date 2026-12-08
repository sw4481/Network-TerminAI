"""Cisco SSE transport contracts; all HTTP is mocked."""
import json
from unittest.mock import Mock

import pytest

from ccie_sidecar import cisco_sse as sse

CONFIG = {"api_key": "test-key", "api_secret": "test-secret", "deployment": "global"}
PATH = "/deployments/v2/networktunnelgroups"


class Response:
    def __init__(self, status=200, data=None, raw=None):
        self.status_code = status
        self.raw = raw if raw is not None else json.dumps(data).encode()
        self.headers = {}
        self.closed = False

    def iter_content(self, chunk_size):
        for start in range(0, len(self.raw), chunk_size):
            yield self.raw[start:start + chunk_size]

    def close(self):
        self.closed = True


@pytest.fixture
def http(monkeypatch):
    request = Mock()
    monkeypatch.setattr(sse.requests.Session, "request", lambda self, **kwargs: request(**kwargs))
    return request


def token(value="test-token", expires=3600):
    return Response(data={"access_token": value, "expires_in": expires})


def test_basic_form_cache_expiry_and_org(http, monkeypatch):
    clock = Mock(return_value=100)
    monkeypatch.setattr(sse.time, "monotonic", clock)
    http.side_effect = [token(), Response(data=[]), Response(data=[]), token("next"), Response(data=[])]
    client = sse.CiscoSseClient({**CONFIG, "child_org_id": "123", "deployment": "australia"})
    assert client.call("GET", PATH)["error"] is None
    auth = http.call_args_list[0].kwargs
    assert auth["url"] == "https://api.au.sse.cisco.com/auth/v2/token"
    assert auth["auth"] == ("test-key", "test-secret")
    assert auth["data"] == {"grant_type": "client_credentials"}
    assert auth["headers"]["X-Umbrella-OrgId"] == "123"
    assert auth["stream"] and auth["verify"] and not auth["allow_redirects"]
    assert auth["timeout"] == (10, 30)
    client.call("GET", PATH)
    assert http.call_count == 3
    clock.return_value = 3700
    client.call("GET", PATH)
    assert http.call_count == 5
    assert http.call_args.kwargs["headers"]["Authorization"] == "Bearer next"


@pytest.mark.parametrize("path", ["https://evil.test/x", "//evil.test/x", "/auth/v2/token", "/admin/v2/../auth", "/admin/v2/%2e%2e/auth", "/admin/v2/%252e%252e/auth", "/admin/v2/a?access_token=x", "/admin/v2/a#x", "/admin/v2/a\\x", "/admin/v2//evil", "/admin/v2/a\n"])
def test_unsafe_path_rejected_before_auth(http, path):
    result = sse.CiscoSseClient(CONFIG).call("GET", path)
    assert result["error"] and result["status_code"] == 0
    http.assert_not_called()


@pytest.mark.parametrize("query", [{"access_token": "evil"}, {"Authorization": "evil"}, {"api_key": "evil"}, {"X-Umbrella-OrgId": "evil"}])
def test_caller_auth_override_rejected(http, query):
    assert sse.CiscoSseClient(CONFIG).call("GET", PATH, query_params=query)["error"]
    http.assert_not_called()


@pytest.mark.parametrize("config", [None, {}, {**CONFIG, "api_secret": " "}, {**CONFIG, "deployment": "evil"}, {**CONFIG, "child_org_id": "x\r\nHeader: value"}])
def test_bad_configuration_never_sends(http, config):
    assert sse.CiscoSseClient(config).call("GET", PATH)["error"]
    http.assert_not_called()


@pytest.mark.parametrize("status,data", [(400, {"error": "invalid_request"}), (403, {"message": "Missing scope"}), (429, {"message": "Rate limit"})])
def test_errors_preserved_no_blanket_retry(http, status, data):
    http.side_effect = [token(), Response(status, data)]
    result = sse.CiscoSseClient(CONFIG).call("GET", PATH)
    assert result["status_code"] == status
    assert str(status) in result["error"]
    assert result["data"] == data
    assert http.call_count == 2


@pytest.mark.parametrize("status,data", [(401, {}), (400, {"error": "invalid_request", "error_description": "The access token is expired"})])
def test_read_reauth_once(http, status, data):
    http.side_effect = [token(), Response(status, data), token("new"), Response(status, data)]
    result = sse.CiscoSseClient(CONFIG).call("GET", PATH)
    assert result["status_code"] == status
    assert http.call_count == 4


@pytest.mark.parametrize("method", ["POST", "PUT", "PATCH", "DELETE"])
def test_mutations_never_replayed(http, method):
    http.side_effect = [token(), Response(401, {"message": "expired"})]
    assert sse.CiscoSseClient(CONFIG).call(method, PATH, body={})["status_code"] == 401
    assert http.call_count == 2


def test_redirect_and_transport_error_do_not_leak(http):
    http.side_effect = [token(), Response(302, {"message": "test-secret test-token"})]
    result = sse.CiscoSseClient(CONFIG).call("GET", PATH)
    assert result["error"] and result["data"] is None
    http.side_effect = sse.requests.exceptions.ConnectionError("https://test-key:test-secret@host/?test-token")
    result = sse.CiscoSseClient(CONFIG).call("POST", PATH)
    assert "test-secret" not in json.dumps(result)
    assert "https://" not in result["error"]


def test_bounded_stream_before_parsing_and_closes(http, monkeypatch):
    monkeypatch.setattr(sse, "MAX_RESPONSE_BYTES", 64)
    response = Response(raw=b"x" * 65)
    http.side_effect = [token(), response]
    result = sse.CiscoSseClient(CONFIG).call("GET", PATH)
    assert "limit" in result["error"].lower()
    assert result["data"] is None and response.closed


def test_non_json_and_secrets_redacted(http):
    http.side_effect = [token(), Response(raw=b"csv,rows\n1,2"), Response(403, {"message": "test-secret test-token", "access_token": "other"})]
    client = sse.CiscoSseClient(CONFIG)
    assert client.call("GET", PATH)["data"] == "csv,rows\n1,2"
    result = client.call("GET", PATH)
    assert "test-secret" not in json.dumps(result)
    assert "test-token" not in json.dumps(result)
    assert "other" not in json.dumps(result)


def test_slow_stream_checked_per_byte_and_closed(http, monkeypatch):
    clock = Mock(return_value=100)
    monkeypatch.setattr(sse.time, "monotonic", clock)
    response = Response(data=[])

    consumed = []

    def slow_chunks(chunk_size):
        for start in range(0, 8192, chunk_size):
            consumed.extend(b"x" * chunk_size)
            clock.return_value = 100 + len(consumed)
            yield b"x" * chunk_size

    response.iter_content = slow_chunks
    http.side_effect = [token(), response]
    result = sse.CiscoSseClient(CONFIG).call("GET", PATH)
    assert len(consumed) <= 47
    assert "progress" in result["error"]
    assert result["data"] is None and response.closed


def test_credential_bearing_json_keys_redacted(http):
    http.side_effect = [token(), Response(data={"test-secret": "value", "nested": {"test-token": "value"}})]
    result = sse.CiscoSseClient(CONFIG).call("GET", PATH)
    assert "test-secret" not in json.dumps(result)
    assert "test-token" not in json.dumps(result)


def test_connection_uses_bounded_probe_and_distinguishes_scope(http):
    http.side_effect = [token(), Response(403, {"message": "Missing scope"})]
    result = sse.test_connection(CONFIG)
    assert result["ok"] is False and result["authenticated"] is True
    assert "deployments.networktunnelgroups:read" in result["message"]
    assert http.call_args.kwargs["url"].endswith(PATH)
    assert http.call_args.kwargs["params"] == {"limit": 1}


def test_installer_exposes_only_catalog_guarded_helper(http, monkeypatch):
    from ccie_sidecar import cisco_sse_config
    from ccie_sidecar.agents.catalog_grounding import CatalogGroundingError, install_catalog_grounding
    monkeypatch.setattr(cisco_sse_config, "get_cisco_sse_config", lambda: CONFIG)
    namespace = {}
    client = sse.install_cisco_sse(namespace)
    import cisco_sse_api

    assert isinstance(client, sse.CiscoSseClient)
    assert "cisco_sse" not in namespace
    assert not hasattr(cisco_sse_api, "client")
    entries = [{"name": "listNetworkTunnelGroups", "description": "List network tunnel groups", "endpoint": {"method": "GET", "path": PATH}}]
    install_catalog_grounding(namespace, [{"id": "cisco_sse", "entries": entries}])
    for helper in (namespace["cisco_sse_api_call"], cisco_sse_api.cisco_sse_api_call):
        for path in (PATH, "/investigate/v2/topmillion", "/admin/v2/undiscovered"):
            with pytest.raises(CatalogGroundingError):
                helper("GET", path)
    http.assert_not_called()


def test_installed_helper_rereads_identity(http, monkeypatch):
    from ccie_sidecar import cisco_sse_config
    config = dict(CONFIG)
    monkeypatch.setattr(cisco_sse_config, "get_cisco_sse_config", lambda: dict(config))
    http.side_effect = [token(), Response(data=[]), token("new"), Response(data=[])]
    namespace = {}
    sse.install_cisco_sse(namespace)
    assert json.loads(namespace["cisco_sse_api_call"]("GET", PATH))["error"] is None
    config.update(api_key="changed", deployment="australia", child_org_id="456")
    namespace["cisco_sse_api_call"]("GET", PATH)
    assert http.call_args_list[2].kwargs["auth"][0] == "changed"
    assert http.call_args_list[2].kwargs["headers"]["X-Umbrella-OrgId"] == "456"
    assert "api.au.sse.cisco.com" in http.call_args.kwargs["url"]
    import cisco_sse_api
    assert cisco_sse_api.cisco_sse_api_call is namespace["cisco_sse_api_call"]
    assert not hasattr(cisco_sse_api, "client")
    assert "cisco_sse" not in namespace
