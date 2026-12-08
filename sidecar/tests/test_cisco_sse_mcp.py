import json
from unittest.mock import Mock

import pytest

from ccie_sidecar.mcp_servers import cisco_sse_mcp as mcp


def test_initialize_list_and_call(monkeypatch):
    assert mcp.handle_request({"id": 1, "method": "initialize"})["result"]["serverInfo"]["name"] == "cisco-sse-mcp"
    tools = mcp.handle_request({"id": 2, "method": "tools/list"})["result"]["tools"]
    assert [tool["name"] for tool in tools] == ["cisco_sse_api_call"]
    call = Mock(return_value={"status_code": 200, "data": [], "error": None, "blast_radius": "low"})
    monkeypatch.setattr(mcp, "call_api", call)
    result = mcp.handle_request({"id": 3, "method": "tools/call", "params": {"name": "cisco_sse_api_call", "arguments": {"method": "GET", "path": "/admin/v2/users"}}})
    assert json.loads(result["result"]["content"][0]["text"]) == []
    call.assert_called_once_with("GET", "/admin/v2/users", None, None)


@pytest.mark.parametrize("params", [None, [], {}, {"name": "other"}, {"name": "cisco_sse_api_call", "arguments": []}, {"name": "cisco_sse_api_call", "arguments": {"method": 1, "path": "/admin/v2/users"}}, {"name": "cisco_sse_api_call", "arguments": {"method": "GET", "path": "/admin/v2/users", "headers": {}}}])
def test_malformed_call_is_protocol_error(params):
    assert mcp.handle_request({"id": 1, "method": "tools/call", "params": params})["error"]["code"] == -32602


def test_running_mcp_uses_db_change(tmp_path, monkeypatch):
    import sqlite3
    from ccie_sidecar import cisco_sse_config, cisco_sse
    def response(data):
        return Mock(status_code=200, iter_content=lambda **kwargs: iter([json.dumps(data).encode()]))

    def token(value="old-token"):
        return response({"access_token": value, "expires_in": 3600})
    path = tmp_path / "sessions.db"
    monkeypatch.setattr(cisco_sse_config, "_db_path", lambda: path)
    monkeypatch.setenv("CISCO_SSE_API_KEY", "old-key")
    monkeypatch.setenv("CISCO_SSE_API_SECRET", "old-secret")
    monkeypatch.setenv("CISCO_SSE_DEPLOYMENT", "global")
    monkeypatch.delenv("CISCO_SSE_CHILD_ORG_ID", raising=False)
    monkeypatch.setattr(mcp, "_client", None)
    request = Mock(side_effect=[token(), response([]), token("new"), response([])])
    monkeypatch.setattr(cisco_sse.requests.Session, "request", lambda self, **kwargs: request(**kwargs))
    assert mcp.call_api("GET", "/deployments/v2/networktunnelgroups")["error"] is None
    client = mcp._get_client()
    with sqlite3.connect(path) as conn:
        conn.execute("CREATE TABLE cisco_sse_config (id INTEGER PRIMARY KEY, api_key TEXT, api_secret TEXT, deployment TEXT, child_org_id TEXT)")
        conn.execute("INSERT INTO cisco_sse_config VALUES (1, 'new-key', 'new-secret', 'australia', '42')")
    assert mcp.call_api("GET", "/deployments/v2/networktunnelgroups")["error"] is None
    assert mcp._get_client() is client
    auth = request.call_args_list[2].kwargs
    assert auth["auth"] == ("new-key", "new-secret")
    assert auth["headers"]["X-Umbrella-OrgId"] == "42"
    assert auth["url"] == "https://api.au.sse.cisco.com/auth/v2/token"
