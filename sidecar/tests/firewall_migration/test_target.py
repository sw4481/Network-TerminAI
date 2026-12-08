"""Synthetic only: patched Session and denied sockets, no settings imports."""
import json
import socket
from email.utils import formatdate
from unittest.mock import patch

import pytest
import requests
from ccie_sidecar.firewall_migration import target as t

D = "00000000-0000-0000-0000-000000000001"
E = "00000000-0000-0000-0000-000000000002"
HOST = "https://private-canary.invalid"
SECRET = "secret-canary"


class Response:
    def __init__(self, data=None, status=200, headers=None, raw=None):
        self.status_code = status
        self.headers = headers or {}
        self.raw = raw if raw is not None else json.dumps(data).encode()
        self.closed = False

    def iter_content(self, chunk_size):
        for i in range(0, len(self.raw), chunk_size):
            yield self.raw[i:i + chunk_size]

    def close(self):
        self.closed = True

    @property
    def content(self):
        raise AssertionError("unbounded content")

    def json(self):
        raise AssertionError("unbounded json")


def auth(token=SECRET):
    return Response(status=204, headers={"X-auth-access-token": token} if token else {})


def page(items=(), count=None, offset=0, **extra):
    return Response({"items": list(items), "paging": {
        "count": len(items) if count is None else count,
        "offset": offset, "limit": 25, **extra}})


class Session:
    def __init__(self, responses):
        self.responses = list(responses)
        self.calls = []
        self.cookies = {}
        self.proxies = {"https": "bad"}
        self.headers = {"Authorization": "bad"}
        self.auth = "bad"
        self.trust_env = True
        self.closed = False

    def request(self, method, url, **kwargs):
        self.calls.append((method, url, kwargs))
        assert self.trust_env is False
        assert not self.proxies and self.auth is None and not self.cookies
        assert not self.headers
        assert kwargs["verify"] is not False
        assert kwargs["allow_redirects"] is False
        assert kwargs["stream"] is True
        assert all(0 < x <= 10 for x in kwargs["timeout"])
        response = self.responses.pop(0)
        if isinstance(response, Exception):
            raise response
        return response

    def close(self):
        self.closed = True


@pytest.fixture(autouse=True)
def deny_sockets():
    with patch.object(socket, "socket", side_effect=AssertionError("socket forbidden")), \
         patch.object(socket, "getaddrinfo", side_effect=AssertionError("DNS forbidden")):
        yield


@pytest.fixture
def make():
    sessions = []
    clients = []

    def create(responses, *, cloud=False, region="us", ca=None):
        session = Session(responses)
        origin = t.TargetOrigin("cdfmc" if cloud else "on_prem_fmc",
                                f"https://api.{region}.security.cisco.com" if cloud else HOST,
                                region if cloud else None, ca)
        secrets = t.EphemeralSecrets(bearer=SECRET) if cloud else t.EphemeralSecrets("user", SECRET)
        with patch.object(t.requests, "Session", return_value=session):
            client = t.TargetReadClient(origin, secrets, domain_id=D,
                                        manager_id="manager-explicit" if cloud else None)
        clients.append(client)
        sessions.append(session)
        return client, session

    yield create
    for client in clients:
        client.close()
    assert all(s.closed for s in sessions)


def test_named_version_read_returns_evidence(make):
    a, r = auth(), Response({"items": []})
    client, session = make([a, r])
    assert client.server_version()._data == {"items": []}
    first, second = session.calls
    assert first[0:2] == ("POST", HOST + "/api/fmc_platform/v1/auth/generatetoken")
    assert first[2]["data"] == b""
    assert first[2]["auth"] == ("user", SECRET)
    assert "Authorization" not in first[2]["headers"]
    assert second[0:2] == ("GET", HOST + "/api/fmc_platform/v1/info/serverversion")
    assert second[2]["headers"]["X-auth-access-token"] == SECRET
    assert "auth" not in second[2] and "data" not in second[2] and "json" not in second[2]
    assert a.closed and r.closed
    assert all(x not in repr(client) + repr(client._origin) + repr(client._secrets)
               + repr(client.server_version) for x in (SECRET, "private-canary"))


def blocked(code, fn):
    with pytest.raises(t.TargetReadError) as error:
        fn()
    assert error.value.code == code
    assert str(error.value) == "Target read blocked."
    assert not any(x in str(error.value) + repr(error.value) for x in (SECRET, "private-canary", "body-canary"))


@pytest.mark.parametrize("status", [200, 204])
def test_candidate_auth_success_statuses(make, status):
    client, _ = make([Response(status=status, headers={"X-auth-access-token": SECRET}), Response({})])
    client.server_version()


def test_missing_token_and_no_retries(make):
    client, session = make([auth(None)])
    blocked("credential_action", client.server_version)
    assert len(session.calls) == 1


def test_one_401_reauth_only(make):
    responses = [auth(), Response(status=401), auth("new-token"), Response(status=401)]
    client, session = make(responses)
    blocked("credential_action", client.server_version)
    assert [c[0] for c in session.calls] == ["POST", "GET", "POST", "GET"]
    assert session.calls[-1][2]["headers"]["X-auth-access-token"] == "new-token"
    assert all(r.closed for r in responses)


def test_401_replay_success(make):
    client, session = make([auth(), Response(status=401), auth(), Response({"ok": True})])
    assert client.server_version()._data == {"ok": True}
    assert len(session.calls) == 4


@pytest.mark.parametrize("region", ["us", "eu", "apj", "au", "in", "uae"])
def test_explicit_cloud_routing_no_manager_in_proxy_path(make, region):
    client, session = make([page([{"uid": "manager-explicit", "fmcDomainUid": D}]), Response({})], cloud=True, region=region)
    client.cloud_managers()
    client.server_version()
    base = f"https://api.{region}.security.cisco.com/firewall"
    assert session.calls[0][1] == base + "/v1/inventory/managers"
    assert session.calls[0][2]["params"]["q"] == "deviceType:CDFMC"
    assert session.calls[1][1] == base + "/v1/cdfmc/api/fmc_platform/v1/info/serverversion"
    assert all(c[0] == "GET" and c[2]["headers"]["Authorization"] == "Bearer " + SECRET
               and "auth" not in c[2] for c in session.calls)


def test_cloud_401_never_reauth(make):
    client, session = make([Response(status=401)], cloud=True)
    blocked("credential_action", client.server_version)
    assert len(session.calls) == 1


@pytest.mark.parametrize("status", [301, 302, 303, 307, 308])
@pytest.mark.parametrize("cloud", [True, False])
def test_redirect_closed_never_forwarded(make, status, cloud):
    response = Response(status=status, headers={"Location": "https://other.invalid/"})
    client, session = make([response], cloud=cloud)
    blocked("redirect", client.server_version)
    assert len(session.calls) == 1 and response.closed


@pytest.mark.parametrize("origin", ["http://example.invalid", "https://example.invalid/", "https://u:p@example.invalid", "https://example.invalid?x", "https://example.invalid/#x", "https://example.invalid/%2f", "https://example.invalid\\evil", "https://example.invalid:0", "https://example.invalid\n", "https://example.invalid:wrong"])
def test_origin_rejected_before_session(origin):
    with patch.object(t.requests, "Session", side_effect=AssertionError("dispatch")):
        blocked("invalid_origin", lambda: t.TargetOrigin("on_prem_fmc", origin))


@pytest.mark.parametrize("domain", ["../x", D + "/x", D + "%2f", D + "?x", D + "\n", "", None])
def test_domain_escape_rejected_before_session(domain):
    with patch.object(t.requests, "Session", side_effect=AssertionError("dispatch")):
        blocked("invalid_context", lambda: t.TargetReadClient(t.TargetOrigin("on_prem_fmc", HOST),
                t.EphemeralSecrets("u", SECRET), domain_id=domain))


def test_cloud_origin_region_must_agree():
    blocked("invalid_origin", lambda: t.TargetOrigin("cdfmc", "https://api.eu.security.cisco.com", "us"))
    blocked("invalid_origin", lambda: t.TargetOrigin("cdfmc", HOST))
    blocked("invalid_tls", lambda: t.TargetOrigin("on_prem_fmc", HOST, ca_path=False))


@pytest.mark.parametrize("method,suffix", [("devices", "/devices/devicerecords"), ("ha_pairs", "/devicehapairs/ftddevicehapairs"), ("realms", "/object/realms"), ("realm_user_groups", "/object/realmusergroups")])
def test_only_named_config_gets(make, method, suffix):
    client, session = make([auth(), page()])
    assert getattr(client, method)()._data == []
    assert session.calls[-1][1] == HOST + "/api/fmc_config/v1/domain/" + D + suffix
    assert session.calls[-1][0] == "GET"
    assert not hasattr(client, "request") and not hasattr(client, "call")


def test_serial_paging_ignores_links(make):
    items = [{"id": f"00000000-0000-0000-0000-{i:012d}"} for i in range(1, 27)]
    first = page(items[:25], count=26)
    first.raw = json.dumps({"items": items[:25], "paging": {"count": 26, "limit": 25, "offset": 0,
                            "next": ["https://evil.invalid/steal"]}}).encode()
    client, session = make([auth(), first, page(items[25:], count=26, offset=25)])
    assert len(client.devices()._data) == 26
    assert [c[2]["params"] for c in session.calls[1:]] == [
        {"offset": 0, "limit": 25}, {"offset": 25, "limit": 25}]


@pytest.mark.parametrize("response,code", [
    (Response({}), "unknown_schema"), (Response({"items": []}), "unknown_schema"),
    (page([], count=1), "incomplete_inventory"), (page([], count=1001), "inconsistent_paging"),
    (page([], offset=1), "inconsistent_paging"), (page([], pages=9), "inconsistent_paging"),
    (page([{"id": D}, {"id": D}]), "duplicate_inventory"),
    (page([{"id": D, "name": "a"}, {"id": D, "name": "b"}]), "duplicate_inventory"),
    (page([{}]), "invalid_context"), (page([], count=True), "inconsistent_paging"),
])
def test_incomplete_paging_never_ready(make, response, code):
    client, _ = make([auth(), response])
    blocked(code, client.devices)
    assert response.closed


def test_changed_count_and_repeated_page(make):
    items = [{"id": f"00000000-0000-0000-0000-{i:012d}"} for i in range(25)]
    client, _ = make([auth(), page(items, count=50), page(items, count=51, offset=25)])
    blocked("inconsistent_paging", client.devices)
    client, _ = make([auth(), page(items, count=50), page(items, count=50, offset=25)])
    blocked("duplicate_inventory", client.devices)


def clock(client):
    now = [0.0]
    sleeps = []
    client._clock = lambda: now[0]
    client._wall = lambda: 0.0
    def sleep(n):
        sleeps.append(n)
        now[0] += n
    client._sleep = sleep
    return now, sleeps


@pytest.mark.parametrize("header,delay", [("3", 3), (formatdate(7, usegmt=True), 7), ("bad", 1), ("-3", 1)])
def test_retry_after_bounded_seconds_date_fallback(make, header, delay):
    response = Response(status=429, headers={"Retry-After": header})
    client, session = make([response, Response({})], cloud=True)
    _, sleeps = clock(client)
    client.server_version()
    assert sleeps == [delay] and len(session.calls) == 2 and response.closed


def test_retry_after_exceeding_deadline_stops_without_early_retry(make):
    client, session = make([Response(status=429, headers={"Retry-After": "120"})], cloud=True)
    _, sleeps = clock(client)
    blocked("deadline", client.server_version)
    assert sleeps == [] and len(session.calls) == 1


@pytest.mark.parametrize("status", [400, 403, 404, 500])
def test_no_auth_or_unsupported_inference_on_other_errors(make, status):
    client, session = make([Response(status=status)], cloud=True)
    blocked("http_status", client.server_version)
    assert len(session.calls) == 1


@pytest.mark.parametrize("status", [429, 502, 503, 504])
def test_retry_exhausted(make, status):
    client, session = make([Response(status=status) for _ in range(3)], cloud=True)
    _, sleeps = clock(client)
    blocked("http_status", client.server_version)
    assert sleeps == [1, 2] and len(session.calls) == 3


@pytest.mark.parametrize("exc,code", [(requests.exceptions.SSLError(SECRET + HOST), "tls"),
    (requests.exceptions.Timeout(SECRET), "timeout"), (requests.exceptions.ConnectionError(SECRET), "transport")])
def test_owned_transport_errors(make, exc, code):
    client, session = make([exc], cloud=True)
    blocked(code, client.server_version)
    assert len(session.calls) == 1


@pytest.mark.parametrize("raw,code", [(b"body-canary", "invalid_json"), (b'{"a":1,"a":2}', "invalid_json"),
    (b'{"a":NaN}', "invalid_json"), (b"[]", "unknown_schema"), (b" " * (1048576 + 1), "response_bound")])
def test_stream_byte_bound_and_strict_json(make, raw, code):
    r = Response(raw=raw)
    client, _ = make([r], cloud=True)
    blocked(code, client.server_version)
    assert r.closed


@pytest.mark.parametrize("domains", [[], [{"id": D}], [{"id": D}, {"id": E}], {"unexpected": D}])
def test_domain_schema_never_certifies_even_matching_devices(make, domains):
    client, _ = make([auth(), Response(domains if isinstance(domains, dict) else {"items": domains}),
                      Response({}), page([{"id": D}]), page()])
    evidence = client.preflight((D,))
    assert evidence.connected and evidence.inventory_complete
    assert evidence.context_matches_inventory is None
    assert not evidence.target_binding_valid and evidence.feature_status == "unknown"
    assert "ha_relationship_unknown" in evidence.blockers
    assert "domain_schema_unknown" in evidence.blockers


@pytest.mark.parametrize("pair,match", [(("manager-explicit", D), True), (("other", D), False), (("manager-explicit", E), False)])
def test_cloud_pair_explicit_not_first_and_no_binding_certification(make, pair, match):
    inventory = [{"uid": "first", "fmcDomainUid": E}, {"uid": pair[0], "fmcDomainUid": pair[1]}]
    client, _ = make([page(inventory), Response({}), page([{"id": D}]), page()], cloud=True)
    e = client.preflight((D,))
    assert e.context_matches_inventory is match
    assert not e.target_binding_valid and e.feature_status == "unknown"


def test_unknown_selected_device_blocks(make):
    client, _ = make([auth(), Response({}), Response({}), page([{"id": E}]), page()])
    e = client.preflight((D,))
    assert e.blockers == ("device_mismatch",) and not e.target_binding_valid


def test_ca_and_close_no_reuse(make):
    client, session = make([auth(), Response({})], ca="/native-approved/ca.pem")
    with client:
        evidence = client.server_version()
        assert all(c[2]["verify"] == "/native-approved/ca.pem" for c in session.calls)
        assert "private-canary" not in repr(evidence)
    assert session.closed and client._secrets is None and client._token is None
    blocked("closed", client.server_version)


@pytest.mark.parametrize("raw", [b'{"n":1e999}', b'{"s":"\\ud800"}'])
def test_nonfinite_and_invalid_unicode_json_rejected(make, raw):
    client, _ = make([Response(raw=raw)], cloud=True)
    blocked("invalid_json", client.server_version)


def test_huge_valid_retry_after_stops_not_fallback(make):
    client, session = make([Response(status=429, headers={"Retry-After": "999999999999"})], cloud=True)
    _, sleeps = clock(client)
    blocked("deadline", client.server_version)
    assert sleeps == [] and len(session.calls) == 1


def test_page_ceiling_is_not_complete(make):
    items = [{"id": f"00000000-0000-0000-0000-{i:012d}"} for i in range(25)]
    client, _ = make([auth(), page(items, count=50)])
    with patch.object(t, "_PAGES", 1):
        blocked("page_bound", client.devices)


def test_response_stream_deadline_closes(make):
    response = Response({})
    client, _ = make([response], cloud=True)
    now, _ = clock(client)
    def stalled(chunk_size):
        now[0] = 121
        yield b"{}"
    response.iter_content = stalled
    blocked("deadline", client.server_version)
    assert response.closed


@pytest.mark.parametrize("ids", [(), (D, D), ("../x",), (D,) * 129])
def test_invalid_selection_before_dispatch(make, ids):
    client, session = make([], cloud=True)
    blocked("invalid_context", lambda: client.preflight(ids))
    assert session.calls == []


def test_empty_cloud_inventory_no_autochoose(make):
    client, session = make([page()], cloud=True)
    e = client.preflight((D,))
    assert e.context_matches_inventory is False and not e.target_binding_valid
    assert len(session.calls) == 1


def test_unknown_ha_shapes_never_validate_binding(make):
    client, _ = make([auth(), Response({}), Response({}), page([{"id": D}]),
                     page([{"id": E, "primary": {"id": D}}])])
    e = client.preflight((D,))
    assert not e.target_binding_valid and "ha_relationship_unknown" in e.blockers


def test_all_calls_ignore_environment_and_netrc(make, monkeypatch):
    monkeypatch.setenv("HTTPS_PROXY", "http://proxy-canary.invalid")
    monkeypatch.setenv("REQUESTS_CA_BUNDLE", "/unapproved/canary")
    monkeypatch.setenv("NETRC", "/unapproved/netrc")
    client, session = make([auth(), Response({})])
    client.server_version()
    assert session.trust_env is False and all(c[2]["verify"] is True for c in session.calls)


def test_evidence_repr_does_not_disclose_body(make):
    client, _ = make([Response({"hostname": "body-canary", "token": SECRET})], cloud=True)
    evidence = client.server_version()
    assert all(x not in repr(evidence) for x in ("body-canary", SECRET))


def test_deadline_and_request_ceiling(make):
    client, session = make([Response({})], cloud=True)
    now, _ = clock(client)
    client.server_version()
    now[0] = 120
    blocked("deadline", client.server_version)
    assert len(session.calls) == 1
    client, session = make([], cloud=True)
    client._calls = 128
    blocked("request_bound", client.server_version)
    assert not session.calls
