"""Cleanup failures are owned, secondary, and offline-only."""
from unittest.mock import patch
import socket

import pytest
import requests
from ccie_sidecar.firewall_migration import target as t

D = "00000000-0000-0000-0000-000000000001"
CANARY = "PRIVATE-CLEANUP-CANARY"


def raw_failure():
    raise requests.ConnectionError(CANARY)


class Cookies(dict):
    fail = False

    def clear(self):
        if self.fail:
            raw_failure()
        super().clear()


class Response:
    def __init__(self, status=200, malformed=False, fail=True):
        self.status_code = status
        self.headers = {}
        self.malformed = malformed
        self.fail = fail
        self.close_calls = 0

    def iter_content(self, chunk_size):
        yield b"bad-json" if self.malformed else b"{}"

    def close(self):
        self.close_calls += 1
        if self.fail:
            raw_failure()


class Session:
    def __init__(self, response=None, failure=None):
        self.cookies = Cookies()
        self.proxies = {}
        self.headers = {}
        self.response = response or Response()
        self.failure = failure
        self.fail_close = False
        self.fail_clear_after_request = False
        self.close_calls = 0

    def request(self, *args, **kwargs):
        self.cookies.fail = self.fail_clear_after_request
        if self.failure:
            raise self.failure
        return self.response

    def close(self):
        self.close_calls += 1
        if self.fail_close:
            raw_failure()


@pytest.fixture(autouse=True)
def offline():
    with patch.object(socket, "socket", side_effect=AssertionError("no sockets")), \
         patch.object(socket, "getaddrinfo", side_effect=AssertionError("no DNS")):
        yield


def client(session):
    with patch.object(t.requests, "Session", return_value=session):
        return t.TargetReadClient(t.TargetOrigin("cdfmc", "https://api.us.security.cisco.com", "us"),
                                  t.EphemeralSecrets(bearer="synthetic-token"),
                                  domain_id=D, manager_id="manager")


def rejected(fn, code):
    with pytest.raises(t.TargetReadError) as caught:
        fn()
    e = caught.value
    assert e.code == code
    assert e.__context__ is None and e.__cause__ is None
    assert str(e) == "Target read blocked."
    assert CANARY not in str(e) + repr(e)


@pytest.mark.parametrize("status,malformed,code", [(200, False, "cleanup"),
    (200, True, "invalid_json"), (403, False, "http_status"), (302, False, "redirect")])
def test_response_close_failure_owned_and_primary_preserved(status, malformed, code):
    response = Response(status, malformed)
    c = client(Session(response))
    try:
        rejected(c.server_version, code)
        assert response.close_calls == 1
    finally:
        c.close()


@pytest.mark.parametrize("failure,code", [(None, "cleanup"),
    (requests.exceptions.SSLError(CANARY), "tls"), (requests.Timeout(CANARY), "timeout"),
    (requests.ConnectionError(CANARY), "transport")])
def test_cookie_cleanup_failure_preserves_primary(failure, code):
    session = Session(Response(fail=False), failure)
    session.fail_clear_after_request = True
    c = client(session)
    try:
        rejected(c.server_version, code)
    finally:
        session.cookies.fail = False
        c.close()


@pytest.mark.parametrize("fail_session,fail_cookies", [(True, False), (False, True), (True, True)])
def test_explicit_close_failure_owned_clears_references_and_is_idempotent(fail_session, fail_cookies):
    session = Session()
    c = client(session)
    session.fail_close = fail_session
    session.cookies.fail = fail_cookies
    rejected(c.close, "cleanup")
    assert c._closed and c._secrets is None and c._token is None
    assert session.close_calls == 1
    c.close()
    assert session.close_calls == 1


def test_constructor_cookie_cleanup_failure_is_owned_and_closes_session():
    session = Session()
    session.cookies.fail = True
    rejected(lambda: client(session), "cleanup")
    assert session.close_calls == 1


def test_streaming_tls_primary_survives_response_close_failure():
    session = Session()
    def broken_stream(chunk_size):
        raise requests.exceptions.SSLError(CANARY)
    session.response.iter_content = broken_stream
    with client(session) as c:
        rejected(c.server_version, "tls")
    assert session.response.close_calls == 1 and session.close_calls == 1


def test_context_exit_without_primary_reports_owned_cleanup():
    session = Session()
    c = client(session)
    session.fail_close = True
    def run():
        with c:
            pass
    rejected(run, "cleanup")
    assert c._closed and c._secrets is None


def test_context_exit_preserves_inner_primary_not_cleanup():
    session = Session()
    c = client(session)
    session.fail_close = True
    def run():
        with c:
            raise t.TargetReadError("invalid_context")
    rejected(run, "invalid_context")
    assert c._closed and c._secrets is None


def test_context_exit_preserves_unrelated_inner_exception():
    session = Session()
    c = client(session)
    session.fail_close = True
    primary = RuntimeError("non-private caller failure")
    with pytest.raises(RuntimeError) as caught:
        with c:
            raise primary
    assert caught.value is primary and caught.value.__context__ is None
    assert c._closed and c._secrets is None
