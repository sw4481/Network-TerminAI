"""Public NDJSON graph: standalone/root/delegated share data-only payload proposals."""
import importlib.util
import io
import json
from pathlib import Path
from uuid import uuid4

import pytest

from ccie_sidecar import server


def rpc(method, params):
    output = io.StringIO()
    server.run_loop(io.StringIO(json.dumps({"id": "issue32", "method": method, "params": params}) + "\n"), output)
    return [json.loads(line) for line in output.getvalue().splitlines()]


@pytest.mark.parametrize("mode", ["standalone", "root", "delegated"])
def test_native_file_metadata_survives_real_graph_and_content_type_is_data_only(monkeypatch, mode):
    from ccie_sidecar import agent
    from ccie_sidecar.providers import langchain_factory
    path = Path(__file__).parents[1] / "fixtures" / "issue_32_sidecar.py"
    spec = importlib.util.spec_from_file_location("issue_32_model", path)
    fixture = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(fixture)
    monkeypatch.setattr(agent, "get_saved_config", lambda: {})
    monkeypatch.setattr(langchain_factory, "build_chat_model", lambda config: fixture.PayloadModel())
    monkeypatch.setattr(server, "_start_heartbeat", lambda stdout: None)
    if mode != "standalone":
        from ccie_sidecar.agents import structured_architect_builtins
        monkeypatch.setattr(structured_architect_builtins, "build_structured_builtin_tools", lambda *args, **kwargs: ([], []))
    handle = {"id": "native-file-00000000-0000-4000-8000-000000000032", "filename": "fixture.bin", "sha256": "a" * 64,
              "size": 11, "expires_at_ms": 9999999999999}
    integration = {"id": "payload", "revision": 1, "name": "Payload", "instructions": "Use native authority",
                   "serialization": "Documented multipart only", "files": [handle], "operations": [
        {"id": "upload", "method": "GET", "path": "/upload", "summary": "Upload attachment", "read_only": False,
         "executable": False, "can_change": True, "unsupported_reason": None, "parameters": [],
         "request_body": {"required": True, "content": {"multipart/form-data": {"schema": {"type": "object"}}}}}]}
    params = {"thread_id": str(uuid4()), "message": mode, "history": [], "max_steps": 16}
    if mode == "standalone":
        params["integration"] = integration
        method = "agent.custom_integration_start"
    else:
        params.update(integrations=[integration], blocked_origins=[])
        method = "agent.custom_architect_start"
    events = rpc(method, params)
    requests = [event for event in events if event["type"] == "custom_integration_change_request"]
    assert len(requests) == 1, events
    request = requests[0]
    assert request["integration_id"] == "payload"
    assert request["arguments"] == {"content_type": "multipart/form-data", "body": {
        "attachment": {"file_handle": handle["id"]}, "note": "review this"}}
    resumed = rpc("agent.custom_integration_resume", {"thread_id": params["thread_id"], "request_id": request["request_id"],
                                                     "result": {"ok": False, "error": "Native user denied; no bytes sent"}})
    assert any(event["type"] == "final" and "Native user denied" in event["response"] for event in resumed), resumed
    replay = rpc("agent.custom_integration_resume", {"thread_id": params["thread_id"], "request_id": request["request_id"], "result": {"approved": True}})
    assert [event["type"] for event in replay] == ["error"]
