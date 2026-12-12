"""Issue 23 change proposals through the real plain graph and NDJSON seam."""
from __future__ import annotations

import copy
import io
import json
import socket
import subprocess
import sys
from pathlib import Path
from uuid import UUID, uuid4

import pytest
from langchain_core.language_models.chat_models import BaseChatModel
from langchain_core.messages import AIMessage, ToolMessage
from langchain_core.outputs import ChatGeneration, ChatResult
from pydantic import Field

from ccie_sidecar import server


READ = {"id": "list", "method": "GET", "path": "/widgets", "summary": "List widgets",
        "read_only": True, "executable": True}
CHANGE = {
    "id": "create", "method": "POST", "path": "/widgets", "summary": "Create widget",
    "read_only": False, "executable": False, "can_change": True,
    "parameters": [{"name": "tenant", "in": "query", "required": True, "schema": {"type": "string"}}],
    "request_body": {"required": True, "content": {"application/json": {"schema": {
        "type": "object", "required": ["name"], "properties": {"name": {"type": "string"}},
    }}}},
}
SAFE_TOOLS = {"search_custom_api_catalog", "read_custom_api", "propose_custom_api_change"}


class ProposalModel(BaseChatModel):
    script: list[AIMessage] = Field(default_factory=list)
    observed: list = Field(default_factory=list)
    bound: list = Field(default_factory=list)

    @property
    def _llm_type(self):
        return "issue-23-deterministic"

    def bind_tools(self, tools, **kwargs):
        self.bound[:] = tools
        return self

    def _generate(self, messages, stop=None, run_manager=None, **kwargs):
        self.observed[:] = messages
        assert self.script, "unexpected model step"
        return ChatResult(generations=[ChatGeneration(message=self.script.pop(0))])


@pytest.fixture
def model(monkeypatch, tmp_path):
    from ccie_sidecar import agent
    from ccie_sidecar.providers import langchain_factory

    model = ProposalModel()
    monkeypatch.setenv("HOME", str(tmp_path))
    monkeypatch.setenv("APPDATA", str(tmp_path))
    monkeypatch.setattr(agent, "get_saved_config", lambda: {})
    monkeypatch.setattr(langchain_factory, "build_chat_model", lambda config: model)
    monkeypatch.setattr(server, "_start_heartbeat", lambda stdout: None)

    def forbidden(*args, **kwargs):
        raise AssertionError("proposal runtime attempted network I/O")

    monkeypatch.setattr(socket.socket, "connect", forbidden)
    monkeypatch.setattr(socket.socket, "connect_ex", forbidden)
    return model


def start(*, operations=None, max_steps=4):
    return {"thread_id": str(uuid4()), "message": "synthetic widget", "max_steps": max_steps,
            "integration": {"id": "synthetic-api", "revision": 1, "name": "Synthetic API",
                            "instructions": "Use the documented catalog.",
                            "operations": copy.deepcopy([READ, CHANGE] if operations is None else operations)}}


def call(name, args, call_id="provider-reused-id"):
    return AIMessage(content="", tool_calls=[{"id": call_id, "name": name, "args": args}])


def rpc(method, params, request_id="current-rpc"):
    output = io.StringIO()
    server.run_loop(io.StringIO(json.dumps({"id": request_id, "method": f"agent.custom_integration_{method}", "params": params}) + "\n"), output)
    return [json.loads(line) for line in output.getvalue().splitlines()]


def change_request(events):
    assert not any(e["type"] in {"error", "final", "iac_approval_request", "custom_integration_read_request"} for e in events), events
    requests = [e for e in events if e["type"] == "custom_integration_change_request"]
    assert len(requests) == 1, events
    assert events[-1]["type"] == "done"
    return requests[0]


@pytest.mark.parametrize("native_result,success", [
    ({"ok": True, "data": {"id": "created-widget"}}, True),
    ({"ok": False, "error": "Native user denied the proposal"}, False),
])
def test_change_proposal_interrupts_for_native_then_preserves_decision_json(model, native_result, success):
    arguments = {"path": {}, "query": {"tenant": "synthetic"}, "headers": {}, "body": {"name": "synthetic widget"}}
    model.script[:] = [
        call("search_custom_api_catalog", {"query": "create"}),
        call("propose_custom_api_change", {"operation_id": "create", "arguments": arguments}),
        AIMessage(content="Native decision handled"),
    ]
    params = start()
    event = change_request(rpc("start", params, "start-rpc"))
    assert set(event) == {"id", "type", "thread_id", "request_id", "integration_id", "operation_id", "arguments"}
    assert event["arguments"] == arguments
    assert event["thread_id"] == params["thread_id"]
    assert event["integration_id"] == "synthetic-api"
    assert event["operation_id"] == "create"
    assert UUID(event["request_id"]).version == 5
    assert {tool.name for tool in model.bound} == SAFE_TOOLS
    proposal = next(tool for tool in model.bound if tool.name == "propose_custom_api_change")
    assert set(proposal.tool_call_schema.model_json_schema()["properties"]) == {"operation_id", "arguments"}
    catalog = next(m for m in model.observed if isinstance(m, ToolMessage))
    operation = json.loads(catalog.content)["operations"][0]
    assert operation == CHANGE
    assert not any(m.name == "propose_custom_api_change" for m in model.observed if isinstance(m, ToolMessage))
    valid = {"thread_id": params["thread_id"], "request_id": event["request_id"], "result": native_result}
    assert [e["type"] for e in rpc("resume", {**valid, "request_id": "incorrect"})] == ["error"]
    events = rpc("resume", valid, "resume-rpc")
    assert all(e["id"] == "resume-rpc" for e in events)
    result = next(e for e in events if e["type"] == "tool_result")
    assert result["success"] is success
    assert json.loads(result["result"]) == native_result
    message = next(m for m in model.observed if isinstance(m, ToolMessage) and m.name == "propose_custom_api_change")
    assert json.loads(message.content) == native_result
    assert message.status == ("success" if success else "error")
    assert events[-2:] == [
        {"id": "resume-rpc", "type": "final", "response": "Native decision handled"},
        {"id": "resume-rpc", "type": "done"},
    ]
    assert [e["type"] for e in rpc("resume", valid)] == ["error"]


@pytest.mark.parametrize("explicit_false", [False, True])
def test_read_only_descriptors_keep_exactly_two_safe_tools(model, explicit_false):
    operation = {**READ, **({"can_change": False} if explicit_false else {})}
    unavailable = ["propose_custom_api_change", "execute_python_code", "task", "read_file", "shell", "mcp_call"]
    model.script[:] = [AIMessage(content="", tool_calls=[
        {"id": name, "name": name, "args": {"operation_id": "list"}} for name in unavailable
    ]), AIMessage(content="No extra capabilities")]
    events = rpc("start", start(operations=[operation]))
    assert {tool.name for tool in model.bound} == SAFE_TOOLS - {"propose_custom_api_change"}
    assert not any(e["type"] in {"custom_integration_change_request", "custom_integration_read_request", "error"} for e in events)
    messages = [m for m in model.observed if isinstance(m, ToolMessage)]
    assert {m.name for m in messages} == set(unavailable)
    assert all(m.status == "error" for m in messages)
    assert events[-2]["response"] == "No extra capabilities"


@pytest.mark.parametrize("name,operation_id", [
    ("read_custom_api", "create"),
    ("propose_custom_api_change", "list"),
    ("propose_custom_api_change", "unknown"),
])
def test_no_read_write_escape_or_proposal_without_can_change(model, name, operation_id):
    # Even executable=true cannot turn a documented write into a read.
    change = {**CHANGE, "executable": True}
    model.script[:] = [call(name, {"operation_id": operation_id}), AIMessage(content="Blocked")]
    events = rpc("start", start(operations=[READ, change]))
    assert not any(e["type"] in {"custom_integration_change_request", "custom_integration_read_request", "error"} for e in events), events
    result = next(e for e in events if e["type"] == "tool_result")
    assert result["success"] is False
    assert "error" in json.loads(result["result"])
    assert events[-2]["response"] == "Blocked"


@pytest.mark.parametrize("name,operation_id", [("read_custom_api", "list"), ("propose_custom_api_change", "create")])
@pytest.mark.parametrize("grant", [{"approved": True}, {"url": "https://synthetic.invalid"}, {"method": "DELETE"}])
def test_tools_reject_approval_and_transport_grants_before_native_dispatch(model, name, operation_id, grant):
    model.script[:] = [call(name, {"operation_id": operation_id, "arguments": grant}), AIMessage(content="Rejected arguments")]
    events = rpc("start", start())
    assert not any(e["type"] in {"custom_integration_change_request", "custom_integration_read_request", "error"} for e in events), events
    result = next(e for e in events if e["type"] == "tool_result")
    assert result["success"] is False
    assert "error" in json.loads(result["result"])
    assert events[-2]["response"] == "Rejected arguments"


@pytest.mark.parametrize("max_steps", [1, 2])
def test_model_budget_persists_across_change_resumes_with_reused_provider_ids(model, max_steps):
    model.script[:] = [
        call("propose_custom_api_change", {"operation_id": "create", "arguments": {"body": {"name": "first"}}}),
        call("propose_custom_api_change", {"operation_id": "create", "arguments": {"body": {"name": "second"}}}),
        AIMessage(content="Over budget"),
    ]
    params = start(max_steps=max_steps)
    first = change_request(rpc("start", params))
    valid = {"thread_id": params["thread_id"], "request_id": first["request_id"], "result": {"ok": True}}
    events = rpc("resume", valid)
    if max_steps == 2:
        second = change_request(events)
        assert second["request_id"] != first["request_id"]
        assert second["arguments"]["body"] == {"name": "second"}
        assert [e["type"] for e in rpc("resume", valid)] == ["error"]
        events = rpc("resume", {**valid, "request_id": second["request_id"]})
    assert events[-1]["type"] == "error", events
    assert not any(e["type"] in {"final", "custom_integration_change_request"} for e in events)
    assert len(model.script) == 3 - max_steps


def test_parallel_change_proposals_keep_distinct_pending_requests_under_replay(model):
    model.script[:] = [AIMessage(content="", tool_calls=[
        {"id": str(index), "name": "propose_custom_api_change", "args": {
            "operation_id": "create", "arguments": {"body": {"name": name}},
        }} for index, name in enumerate(("first", "second"))
    ]), AIMessage(content="Both native decisions handled")]
    params = start(max_steps=2)
    first = change_request(rpc("start", params))
    second = change_request(rpc("resume", {
        "thread_id": params["thread_id"], "request_id": first["request_id"], "result": {"ok": True},
    }))
    assert first["request_id"] != second["request_id"]
    assert {first["arguments"]["body"]["name"], second["arguments"]["body"]["name"]} == {"first", "second"}
    events = rpc("resume", {
        "thread_id": params["thread_id"], "request_id": second["request_id"], "result": {"ok": False, "error": "denied"},
    })
    assert events[-2]["response"] == "Both native decisions handled", events
    results = [m for m in model.observed if isinstance(m, ToolMessage)]
    assert len(results) == 2
    assert {m.status for m in results} == {"success", "error"}


def test_can_change_descriptor_field_is_strict_boolean(model):
    params = start(operations=[{**CHANGE, "can_change": "true"}])
    assert [e["type"] for e in rpc("start", params)] == ["error"]
    assert model.bound == []


def test_native_fixture_emits_real_change_interrupt_with_original_user_message():
    fixture = Path(__file__).resolve().parents[1] / "fixtures" / "issue_23_sidecar.py"
    params = start(max_steps=2)
    request = {"id": "fixture-start", "method": "agent.custom_integration_start", "params": params}
    completed = subprocess.run(
        [sys.executable, "-I", str(fixture)], input=json.dumps(request) + "\n",
        text=True, capture_output=True, timeout=30,
    )
    assert completed.returncode == 0, completed.stderr
    events = [json.loads(line) for line in completed.stdout.splitlines()]
    event = change_request([e for e in events if e.get("id") == request["id"]])
    assert event["arguments"] == {"body": {"name": params["message"]}}
    assert event["operation_id"] == "create"
    assert event["thread_id"] == params["thread_id"]
