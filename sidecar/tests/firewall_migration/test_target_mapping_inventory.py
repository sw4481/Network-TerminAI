"""Offline mapping candidates only; this module owns its network denial."""
import inspect
import socket
from unittest.mock import patch

import pytest
import requests
from ccie_sidecar.firewall_migration import target as t
from test_target import D, E, HOST, SECRET, Response, Session, auth, page

GETTERS = (
    ("device_subinterfaces", (E,), "/devices/devicerecords/" + E + "/subinterfaces"),
    ("security_zones", (), "/object/securityzones"),
    ("device_global_ipv4_static_routes", (E,),
     "/devices/devicerecords/" + E + "/routing/ipv4staticroutes"),
)


@pytest.fixture(autouse=True)
def deny_network():
    with patch.object(socket, "socket", side_effect=AssertionError("socket forbidden")), \
         patch.object(socket, "getaddrinfo", side_effect=AssertionError("DNS forbidden")):
        yield


@pytest.fixture
def make():
    clients = []

    def create(responses, cloud=False):
        session = Session(responses)
        origin = (t.TargetOrigin("cdfmc", "https://api.us.security.cisco.com", "us")
                  if cloud else t.TargetOrigin("on_prem_fmc", HOST))
        secrets = t.EphemeralSecrets(bearer=SECRET) if cloud else t.EphemeralSecrets("user", SECRET)
        with patch.object(t.requests, "Session", return_value=session):
            client = t.TargetReadClient(origin, secrets, domain_id=D,
                                        manager_id="manager" if cloud else None)
        clients.append((client, session))
        return client, session

    yield create
    for client, session in clients:
        client.close()
        assert session.closed and client._secrets is None and client._token is None


def blocked(code, fn):
    with pytest.raises(t.TargetReadError) as caught:
        fn()
    error = caught.value
    assert error.code == code and error.__context__ is None
    assert str(error) == "Target read blocked."
    assert all(s not in str(error) + repr(error) for s in (SECRET, HOST, "body-canary"))


@pytest.mark.parametrize("name,args,suffix", GETTERS)
@pytest.mark.parametrize("cloud", [False, True])
def test_fixed_dispatch_evidence_and_cleanup(make, name, args, suffix, cloud):
    item = {"id": E, "name": "body-canary", "interfaceMode": "NON_ROUTED"}
    response = page([item], pages=1)
    responses = [response] if cloud else [auth(), response]
    client, session = make(responses, cloud)
    evidence = getattr(client, name)(*args)
    assert type(evidence) is t.ReadEvidence
    assert evidence._data == [item]
    assert "body-canary" not in repr(evidence)
    method, url, kw = session.calls[-1]
    origin = "https://api.us.security.cisco.com/firewall/v1/cdfmc" if cloud else HOST
    assert (method, url) == ("GET", origin + "/api/fmc_config/v1/domain/" + D + suffix)
    assert kw["params"] == {"offset": 0, "limit": 25}
    assert not {"auth", "data", "json"} & kw.keys()
    assert kw["headers"] == {"Accept": "application/json", **(
        {"Authorization": "Bearer " + SECRET} if cloud else {"X-auth-access-token": SECRET})}
    if not cloud:
        assert session.calls[0][0:2] == ("POST", HOST + "/api/fmc_platform/v1/auth/generatetoken")
        assert session.calls[0][2]["data"] == b""
        assert session.calls[0][2]["auth"] == ("user", SECRET)
    assert all(r.closed for r in responses)


@pytest.mark.parametrize("name,args,suffix", [GETTERS[0], GETTERS[2]])
@pytest.mark.parametrize("bad", [None, "slug", E + "?expanded=true", "../" + E,
                                "https://evil.invalid/", E + "/routing", E + "\n", 1])
@pytest.mark.parametrize("cloud", [False, True])
def test_invalid_device_before_config_or_auth(make, name, args, suffix, bad, cloud):
    client, session = make([], cloud)
    with patch.object(client, "_config", side_effect=AssertionError("config forbidden")):
        blocked("invalid_context", lambda: getattr(client, name)(bad))
    assert not session.calls


def test_invalid_domain_before_session():
    with patch.object(t.requests, "Session", side_effect=AssertionError("Session forbidden")):
        blocked("invalid_context", lambda: t.TargetReadClient(
            t.TargetOrigin("on_prem_fmc", HOST), t.EphemeralSecrets("user", SECRET),
            domain_id=D + "/evil"))


@pytest.mark.parametrize("name,args,suffix", GETTERS)
def test_numeric_pages_ignore_hostile_links(make, name, args, suffix):
    items = [{"id": f"00000000-0000-0000-0000-{i:012x}"} for i in range(26)]
    first = Response({"items": items[:25], "links": {"next": "https://evil.invalid/"},
                      "paging": {"count": 26, "offset": 0, "limit": 25, "pages": 2}})
    client, session = make([first, page(items[25:], count=26, offset=25, pages=2)], True)
    assert getattr(client, name)(*args)._data == items
    assert [c[2]["params"] for c in session.calls] == [
        {"offset": 0, "limit": 25}, {"offset": 25, "limit": 25}]
    assert session.calls[0][1] == session.calls[1][1]


@pytest.mark.parametrize("name,args,suffix", GETTERS)
@pytest.mark.parametrize("case,code", [
    ("duplicate", "duplicate_inventory"), ("changed", "inconsistent_paging"),
    ("short", "incomplete_inventory"), ("bound", "inconsistent_paging"),
    ("limit", "inconsistent_paging"), ("offset", "inconsistent_paging"),
    ("pages", "inconsistent_paging"), ("boolean", "inconsistent_paging")])
def test_pager_fail_closed(make, name, args, suffix, case, code):
    items = [{"id": f"00000000-0000-0000-0000-{i:012x}"} for i in range(25)]
    responses = {
        "duplicate": [page(items, count=26), page([items[0]], count=26, offset=25)],
        "changed": [page(items, count=26), page([{"id": E}], count=27, offset=25)],
        "short": [page([{"id": E}], count=2)], "bound": [page([], count=1001)],
        "limit": [page([], limit=26)], "offset": [page([], offset=1)],
        "pages": [page([], pages=1)], "boolean": [page([], count=False)],
    }[case]
    client, session = make(responses, True)
    blocked(code, lambda: getattr(client, name)(*args))
    assert all(r.closed for r in responses)


@pytest.mark.parametrize("name,args,suffix", GETTERS)
@pytest.mark.parametrize("cloud", [False, True])
def test_401_policy(make, name, args, suffix, cloud):
    responses = [Response(status=401)] if cloud else [
        auth(), Response(status=401), auth("renewed"), page(), page()]
    client, session = make(responses, cloud)
    if cloud:
        blocked("credential_action", lambda: getattr(client, name)(*args))
        assert len(session.calls) == 1
    else:
        assert getattr(client, name)(*args)._data == []
        assert getattr(client, name)(*args)._data == []
        assert [c[0] for c in session.calls] == ["POST", "GET", "POST", "GET", "GET"]
        assert session.calls[-1][2]["headers"]["X-auth-access-token"] == "renewed"


@pytest.mark.parametrize("name,args,suffix", GETTERS)
@pytest.mark.parametrize("bound,code", [("requests", "request_bound"), ("deadline", "deadline"),
                                        ("pages", "page_bound")])
def test_existing_budgets_apply(make, name, args, suffix, bound, code):
    client, session = make([], True)
    if bound == "requests":
        client._calls = 128
    elif bound == "deadline":
        client._end = 0
    else:
        client._get = lambda *a: {"items": [{"id": E}], "paging": {
            "count": 2, "offset": 0, "limit": 1}}
    if bound == "pages":
        with patch.object(t, "_PAGES", 1), patch.object(t, "_LIMIT", 1):
            blocked(code, lambda: getattr(client, name)(*args))
    else:
        blocked(code, lambda: getattr(client, name)(*args))
    assert not session.calls


@pytest.mark.parametrize("name,args,suffix", GETTERS)
def test_second_401_stops(make, name, args, suffix):
    responses = [auth(), Response(status=401), auth(), Response(status=401)]
    client, session = make(responses)
    blocked("credential_action", lambda: getattr(client, name)(*args))
    assert [c[0] for c in session.calls] == ["POST", "GET", "POST", "GET"]
    assert all(r.closed for r in responses)


@pytest.mark.parametrize("name,args,suffix", GETTERS)
@pytest.mark.parametrize("error,code", [
    (requests.exceptions.SSLError("body-canary"), "tls"),
    (requests.exceptions.Timeout("body-canary"), "timeout"),
    (requests.exceptions.ConnectionError("body-canary"), "transport")])
def test_transport_errors_do_not_leak_or_retry(make, name, args, suffix, error, code):
    client, session = make([error], True)
    blocked(code, lambda: getattr(client, name)(*args))
    assert len(session.calls) == 1


@pytest.mark.parametrize("name,args,suffix", GETTERS)
def test_no_expanded_filter_or_public_raw_request(make, name, args, suffix):
    client, session = make([], True)
    assert tuple(inspect.signature(getattr(client, name)).parameters) == (("device_id",) if args else ())
    for option in ("expanded", "filter", "url", "path", "headers", "body", "method"):
        with pytest.raises(TypeError):
            getattr(client, name)(*args, **{option: True})
    assert not session.calls
    assert {n for n in dir(client) if not n.startswith("_")} == {
        "close", "server_version", "domains", "cloud_managers", "devices", "ha_pairs",
        "realms", "realm_user_groups", "preflight", *(g[0] for g in GETTERS)}
