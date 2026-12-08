"""Review regressions: real requests preparation, never send or sockets."""
from unittest.mock import patch
import socket

import pytest
import requests
from ccie_sidecar.firewall_migration import target as t

D = "00000000-0000-0000-0000-000000000001"
SECRET = "PRIVATE-CREDENTIAL-☃"
BODY = "PRIVATE-BODY-CANARY"
HOST = "https://private-review.invalid"


@pytest.fixture(autouse=True)
def offline():
    with patch.object(socket, "socket", side_effect=AssertionError("no sockets")), \
         patch.object(socket, "getaddrinfo", side_effect=AssertionError("no DNS")), \
         patch.object(requests.Session, "send", side_effect=AssertionError("no send")):
        yield


class Response:
    status_code = 200
    headers = {}
    closed = False

    def iter_content(self, chunk_size):
        yield BODY.encode()

    def close(self):
        self.closed = True


class PreparingSession:
    def __init__(self, failure=None, token="ascii-token"):
        self.cookies = {}
        self.proxies = {}
        self.headers = {}
        self.failure = failure
        self.token = token
        self.prepared = []
        self.response = Response()
        self.closed = False

    def request(self, method, url, **kwargs):
        prepared = requests.Request(method, url, headers=kwargs["headers"],
                                    auth=kwargs.get("auth"), data=kwargs.get("data")).prepare()
        self.prepared.append(prepared)
        if self.failure:
            self.failure.request = prepared
            self.failure.response = self.response
            raise self.failure
        if method == "POST":
            response = Response()
            response.status_code = 204
            response.headers = {"X-auth-access-token": self.token}
            return response
        return self.response

    def close(self):
        self.closed = True


def client(session, *, username="user", password="password", bearer=None):
    cloud = bearer is not None
    origin = t.TargetOrigin("cdfmc" if cloud else "on_prem_fmc",
                            "https://api.us.security.cisco.com" if cloud else HOST,
                            "us" if cloud else None)
    secrets = t.EphemeralSecrets(bearer=bearer) if cloud else t.EphemeralSecrets(username, password)
    with patch.object(t.requests, "Session", return_value=session):
        return t.TargetReadClient(origin, secrets, domain_id=D,
                                  manager_id="manager" if cloud else None)


def rejected(call, code):
    with pytest.raises(t.TargetReadError) as caught:
        call()
    error = caught.value
    assert error.code == code
    assert error.__context__ is None
    assert error.__cause__ is None
    assert str(error) == "Target read blocked."
    assert all(s not in str(error) + repr(error) for s in (SECRET, BODY, HOST))


@pytest.mark.parametrize("failure,code", [(None, "invalid_json"),
    (requests.exceptions.ConnectionError(SECRET), "transport"),
    (requests.exceptions.SSLError(SECRET), "tls"),
    (requests.exceptions.Timeout(SECRET), "timeout")])
def test_error_chain_does_not_retain_raw_body_or_request(failure, code):
    session = PreparingSession(failure)
    with client(session, bearer="ascii-token") as c:
        rejected(c.server_version, code)
    assert session.closed
    if failure is None:
        assert session.response.closed


@pytest.mark.parametrize("raw", [b'\xffPRIVATE-BODY-CANARY', b'{"a":1,"a":2}',
                                  b'{"s":"\\ud800"}', b'{"n":NaN}', b'{"n":1e999}'])
def test_all_json_rejections_have_no_raw_context(raw):
    session = PreparingSession()
    session.response.iter_content = lambda chunk_size: iter((raw,))
    with client(session, bearer="ascii-token") as c:
        rejected(c.server_version, "invalid_json")
    assert session.response.closed


@pytest.mark.parametrize("origin", ["https://[PRIVATE-BODY-CANARY", "https://private-review.invalid:PRIVATE-BODY-CANARY", "https://bad_host.invalid"])
def test_origin_error_context_cleared(origin):
    rejected(lambda: t.TargetOrigin("on_prem_fmc", origin), "invalid_origin")


@pytest.mark.parametrize("field", ["username", "password"])
def test_basic_non_latin1_rejected_before_session(field):
    values = {"username": "user", "password": "password", field: SECRET}
    with patch.object(t.requests, "Session", side_effect=AssertionError("Session must not be created")):
        rejected(lambda: t.TargetReadClient(t.TargetOrigin("on_prem_fmc", HOST),
                 t.EphemeralSecrets(**values), domain_id=D), "credential_action")


def test_real_prepare_accepts_valid_latin1_basic():
    session = PreparingSession()
    with client(session, username="usér", password="päss") as c:
        rejected(c.server_version, "invalid_json")
    assert session.prepared[0].headers["Authorization"] == "Basic dXPpcjpw5HNz"


@pytest.mark.parametrize("value", [SECRET, "a\r\nb", "a\x00b", 42, None, b"bytes", "", "é"])
def test_cloud_bearer_requires_printable_ascii_before_session(value):
    with patch.object(t.requests, "Session", side_effect=AssertionError("no Session")):
        rejected(lambda: t.TargetReadClient(
            t.TargetOrigin("cdfmc", "https://api.us.security.cisco.com", "us"),
            t.EphemeralSecrets(bearer=value), domain_id=D, manager_id="manager"), "credential_action")


@pytest.mark.parametrize("value", [SECRET, "a\r\nb", 42, b"bytes", "é"])
def test_token_header_requires_printable_ascii(value):
    session = PreparingSession(token=value)
    with client(session) as c:
        rejected(c.server_version, "credential_action")
    assert len(session.prepared) == 1
