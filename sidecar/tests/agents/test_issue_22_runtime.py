"""Custom integrations at the NDJSON/real LangGraph seam; no product services."""
from __future__ import annotations

import copy
import io
import json
import socket
import subprocess
import sys
import threading
from pathlib import Path
from concurrent.futures import ThreadPoolExecutor
from uuid import uuid4

import pytest
from langchain_core.language_models.chat_models import BaseChatModel
from langchain_core.messages import AIMessage, ToolMessage
from langchain_core.outputs import ChatGeneration, ChatResult
from pydantic import Field

from ccie_sidecar import server


DESCRIPTOR = {
    "id": "synthetic-integration", "revision": 1, "name": "Synthetic API",
    "instructions": "Inspect devices using the catalog.",
    "operations": [
        {"id": "devices", "method": "GET", "path": "/devices", "summary": "List devices",
         "read_only": True, "executable": True},
        {"id": "delete", "method": "DELETE", "path": "/devices/{id}", "summary": "Delete device",
         "read_only": False, "executable": True},
        {"id": "unavailable", "method": "GET", "path": "/other", "summary": "Unavailable",
         "read_only": True, "executable": False},
    ],
}


class CatalogModel(BaseChatModel):
    bound: list = Field(default_factory=list)
    observed: list = Field(default_factory=list)
    script: list[AIMessage] = Field(default_factory=list)

    @property
    def _llm_type(self):
        return "issue-22-deterministic"

    def bind_tools(self, tools, **kwargs):
        self.bound[:] = tools
        return self

    def _generate(self, messages, stop=None, run_manager=None, **kwargs):
        self.observed[:] = messages
        if self.script:
            return ChatResult(generations=[ChatGeneration(message=self.script.pop(0))])
        results = [m for m in messages if isinstance(m, ToolMessage)]
        reads = [m for m in results if m.name == "read_custom_api"]
        if len(reads) == 2:
            answer = AIMessage(content="Found switch-a and switch-b.")
        else:
            # Repeated provider tool-call IDs across different turns must not
            # cause a native request ID to be dispatched a second time.
            name = "read_custom_api" if results else "search_custom_api_catalog"
            args = {"operation_id": "devices", "arguments": {"query": {"page": len(reads) + 1}}} if results else {"query": "devices"}
            answer = AIMessage(content="Inspecting devices", tool_calls=[{
                "id": "provider-reused-id", "name": name, "args": args,
            }])
        return ChatResult(generations=[ChatGeneration(message=answer)])


@pytest.fixture
def model(monkeypatch):
    from ccie_sidecar import agent
    from ccie_sidecar.providers import langchain_factory
    from ccie_sidecar.agents import architect_subagents

    model = CatalogModel()
    monkeypatch.setattr(agent, "get_saved_config", lambda: {"provider": "synthetic"})
    monkeypatch.setattr(langchain_factory, "build_chat_model", lambda config: model)
    monkeypatch.setattr(architect_subagents, "write_vendor_keyword_defaults_file", lambda: None)
    monkeypatch.setattr(server, "_start_heartbeat", lambda stdout: None)

    def forbidden(*args, **kwargs):
        raise AssertionError("custom integration attempted a network connection")

    monkeypatch.setattr(socket.socket, "connect", forbidden)
    monkeypatch.setattr(socket.socket, "connect_ex", forbidden)
    return model


def rpc(method, params, request_id=None):
    request_id = request_id or str(uuid4())
    output = io.StringIO()
    server.run_loop(io.StringIO(json.dumps({"id": request_id, "method": method, "params": params}) + "\n"), output)
    return [json.loads(line) for line in output.getvalue().splitlines()]


def start(thread_id=None, **extra):
    return {"thread_id": thread_id or str(uuid4()), "integration": copy.deepcopy(DESCRIPTOR),
            "message": "List devices twice", "history": [
                {"role": "user", "content": "Use the current inventory"},
                {"role": "assistant", "content": "Earlier answer, not this turn's final"},
            ], **extra}


def read_request(events):
    assert not [e for e in events if e["type"] in {"error", "iac_approval_request", "final"}], events
    requests = [e for e in events if e["type"] == "custom_integration_read_request"]
    assert len(requests) == 1, events
    assert events[-1]["type"] == "done"
    return requests[0]


def test_real_graph_reads_only_via_native_resume_and_uses_current_rpc_callback(model):
    params = start(max_steps=4)
    first = read_request(rpc("agent.custom_integration_start", params, "start-rpc"))
    assert set(first) == {"id", "type", "thread_id", "request_id", "integration_id", "operation_id", "arguments"}
    assert {k: v for k, v in first.items() if k not in {"id", "request_id"}} == {
        "type": "custom_integration_read_request", "thread_id": params["thread_id"],
        "integration_id": "synthetic-integration", "operation_id": "devices",
        "arguments": {"query": {"page": 1}},
    }
    assert {t.name for t in model.bound} == {"search_custom_api_catalog", "read_custom_api"}
    read_tool = next(t for t in model.bound if t.name == "read_custom_api")
    assert set(read_tool.tool_call_schema.model_json_schema()["properties"]) == {"operation_id", "arguments"}
    assert not any(m.name == "read_custom_api" for m in model.observed if isinstance(m, ToolMessage))
    second_events = rpc("agent.custom_integration_resume", {
        "thread_id": params["thread_id"], "request_id": first["request_id"],
        "result": {"data": [{"name": "switch-a"}]},
    }, "resume-1")
    second = read_request(second_events)
    assert all(e["id"] == "resume-1" for e in second_events)
    assert second["request_id"] != first["request_id"]
    assert second["arguments"] == {"query": {"page": 2}}
    final_events = rpc("agent.custom_integration_resume", {
        "thread_id": params["thread_id"], "request_id": second["request_id"],
        "result": {"data": [{"name": "switch-b"}]},
    }, "resume-2")
    assert all(e["id"] == "resume-2" for e in final_events)
    assert {e["type"] for e in final_events} >= {"tool_result", "token", "final", "done"}
    assert final_events[-2:] == [
        {"id": "resume-2", "type": "final", "response": "Found switch-a and switch-b."},
        {"id": "resume-2", "type": "done"},
    ]
    reads = [json.loads(m.content) for m in model.observed if isinstance(m, ToolMessage) and m.name == "read_custom_api"]
    assert reads == [{"data": [{"name": "switch-a"}]}, {"data": [{"name": "switch-b"}]}]
    assert any(m.content == "Use the current inventory" for m in model.observed)


def test_invalid_and_duplicate_resumes_preserve_the_current_pending_read(model):
    params = start()
    first = read_request(rpc("agent.custom_integration_start", params))
    valid = {"thread_id": params["thread_id"], "request_id": first["request_id"], "result": {"ok": True}}
    for invalid in (
        {**valid, "request_id": "wrong-request"},
        {**valid, "thread_id": str(uuid4())},
        {k: v for k, v in valid.items() if k != "result"},
        {**valid, "result": float("nan")},
        {**valid, "decision": "approve"},
    ):
        assert [e["type"] for e in rpc("agent.custom_integration_resume", invalid)] == ["error"]
    # A repeated start must not overwrite an existing checkpoint either.
    assert [e["type"] for e in rpc("agent.custom_integration_start", params)] == ["error"]
    second = read_request(rpc("agent.custom_integration_resume", valid))
    assert [e["type"] for e in rpc("agent.custom_integration_resume", valid)] == ["error"]
    last = {**valid, "request_id": second["request_id"], "result": None}
    events = rpc("agent.custom_integration_resume", last)
    assert events[-2]["type"] == "final", events
    assert [e["type"] for e in rpc("agent.custom_integration_resume", last)] == ["error"]
    assert [json.loads(m.content) for m in model.observed if isinstance(m, ToolMessage) and m.name == "read_custom_api"] == [{"ok": True}, None]


def test_concurrent_resume_is_rejected_without_consuming_next_read(model, monkeypatch):
    params = start()
    first = read_request(rpc("agent.custom_integration_start", params))
    valid = {"thread_id": params["thread_id"], "request_id": first["request_id"], "result": {"ok": True}}
    entered, release = threading.Event(), threading.Event()
    original = CatalogModel._generate

    def blocked(self, *args, **kwargs):
        entered.set()
        assert release.wait(10), "resume never released"
        return original(self, *args, **kwargs)

    monkeypatch.setattr(CatalogModel, "_generate", blocked)
    with ThreadPoolExecutor(max_workers=1) as executor:
        running = executor.submit(rpc, "agent.custom_integration_resume", valid)
        try:
            assert entered.wait(10), "resumed model never entered"
            assert [e["type"] for e in rpc("agent.custom_integration_resume", valid)] == ["error"]
            assert [e["type"] for e in rpc("agent.custom_integration_cancel", {"thread_id": params["thread_id"]})] == ["error"]
        finally:
            release.set()
        second = read_request(running.result(timeout=10))
    events = rpc("agent.custom_integration_resume", {**valid, "request_id": second["request_id"]})
    assert events[-2]["type"] == "final", events


def test_parallel_reads_resume_independently_without_redispatching_completed_read(model):
    model.script[:] = [AIMessage(content="", tool_calls=[
        {"id": "parallel-a", "name": "read_custom_api", "args": {"operation_id": "devices"}},
        {"id": "parallel-b", "name": "read_custom_api", "args": {"operation_id": "devices", "arguments": {"query": {"page": 2}}}},
    ]), AIMessage(content="Both native reads completed")]
    params = start()
    first = read_request(rpc("agent.custom_integration_start", params))
    second = read_request(rpc("agent.custom_integration_resume", {
        "thread_id": params["thread_id"], "request_id": first["request_id"], "result": {"first": True},
    }))
    assert first["request_id"] != second["request_id"]
    assert {json.dumps(first["arguments"], sort_keys=True), json.dumps(second["arguments"], sort_keys=True)} == {"{}", '{"query": {"page": 2}}'}
    final_events = rpc("agent.custom_integration_resume", {
        "thread_id": params["thread_id"], "request_id": second["request_id"], "result": {"second": True},
    })
    assert final_events[-2]["response"] == "Both native reads completed", final_events
    assert not any(e["type"] == "custom_integration_read_request" for e in final_events)
    reads = [m for m in model.observed if isinstance(m, ToolMessage)]
    assert len(reads) == 2
    assert {m.content for m in reads} == {'{"first": true}', '{"second": true}'}


def test_no_inherited_executable_tools_or_unavailable_operations(model):
    forbidden_tools = ["execute_python_code", "task", "write_todos", "ls", "read_file", "shell", "mcp_call"]
    calls = [{"id": name, "name": name, "args": {"code": "print('must not execute')"}} for name in forbidden_tools]
    calls += [{"id": operation_id, "name": "read_custom_api", "args": {"operation_id": operation_id}}
              for operation_id in ("delete", "unavailable", "invented")]
    model.script[:] = [AIMessage(content="", tool_calls=calls), AIMessage(content="Unavailable operations were not executed")]
    events = rpc("agent.custom_integration_start", start())
    assert {t.name for t in model.bound} == {"search_custom_api_catalog", "read_custom_api"}
    assert not any(e["type"] in {"custom_integration_read_request", "iac_approval_request", "error"} for e in events), events
    results = [m for m in model.observed if isinstance(m, ToolMessage)]
    assert len(results) == len(calls)
    assert all(m.status == "error" for m in results if m.name in forbidden_tools)
    assert all(json.loads(m.content) == {"error": "Operation is not an executable catalog read"}
               for m in results if m.name == "read_custom_api")
    assert events[-2]["response"] == "Unavailable operations were not executed"


@pytest.mark.parametrize("location,key,value", [
    ("start", "vault_secrets", {"token": "synthetic-not-a-secret"}),
    ("start", "base_url", "https://synthetic.invalid"),
    ("start", "runtime_grants", {"allow": True}),
    ("start", "attached_tools", [{"id": "python"}]),
    ("integration", "credentials", {"token": "synthetic-not-a-secret"}),
    ("integration", "base_url", "https://synthetic.invalid"),
    ("operation", "executable", "true"),
    ("operation", "read_only", "true"),
    ("start", "thread_id", "not-a-native-uuid"),
])
def test_rpc_rejects_transport_secrets_grants_and_malformed_descriptors_before_model(model, location, key, value):
    params = start()
    target = params if location == "start" else params["integration"]
    if location == "operation":
        target = target["operations"][0]
    target[key] = value
    events = rpc("agent.custom_integration_start", params)
    assert [e["type"] for e in events] == ["error"]
    assert model.bound == []
    assert "synthetic-not-a-secret" not in json.dumps(events)


def test_cancel_drops_only_its_paused_graph_and_is_idempotent(model):
    first_params, other_params = start(), start()
    first = read_request(rpc("agent.custom_integration_start", first_params))
    other = read_request(rpc("agent.custom_integration_start", other_params))
    cancel = {"thread_id": first_params["thread_id"]}
    for _ in range(2):
        assert rpc("agent.custom_integration_cancel", cancel, "cancel-rpc") == [{"id": "cancel-rpc", "type": "done"}]
    assert [e["type"] for e in rpc("agent.custom_integration_resume", {
        "thread_id": first_params["thread_id"], "request_id": first["request_id"], "result": {},
    })] == ["error"]
    next_read = read_request(rpc("agent.custom_integration_resume", {
        "thread_id": other_params["thread_id"], "request_id": other["request_id"], "result": {},
    }))
    events = rpc("agent.custom_integration_resume", {
        "thread_id": other_params["thread_id"], "request_id": next_read["request_id"], "result": {},
    })
    assert events[-2]["type"] == "final", events
    assert [e["type"] for e in rpc("agent.custom_integration_cancel", {"thread_id": str(uuid4())})] == ["done"]


@pytest.mark.parametrize("params", [
    {}, {"thread_id": "not-a-uuid"}, {"thread_id": str(uuid4()), "request_id": "not-accepted"},
])
def test_cancel_validates_native_only_uuid_contract(model, params):
    assert [e["type"] for e in rpc("agent.custom_integration_cancel", params)] == ["error"]
    assert model.bound == []


def test_native_fixture_process_emits_real_read_request_under_isolated_python():
    fixture = Path(__file__).resolve().parents[1] / "fixtures" / "issue_22_sidecar.py"
    params = start()
    params["integration"]["operations"][0]["id"] = "list"
    request = {"id": "subprocess-start", "method": "agent.custom_integration_start", "params": params}
    completed = subprocess.run(
        [sys.executable, "-I", str(fixture)], input=json.dumps(request) + "\n",
        text=True, capture_output=True, timeout=30,
    )
    assert completed.returncode == 0, completed.stderr
    events = [json.loads(line) for line in completed.stdout.splitlines()]
    own_events = [event for event in events if event.get("id") == request["id"]]
    read = read_request(own_events)
    assert read["operation_id"] == "list"
    assert read["arguments"] == {}
    assert read["thread_id"] == params["thread_id"]
    assert read["integration_id"] == DESCRIPTOR["id"]
    assert {event["name"] for event in own_events if event["type"] == "tool_call"} == {"read_custom_api"}


@pytest.mark.parametrize("name,args", [
    ("search_custom_api_catalog", {"query": "devices"}),
    ("read_custom_api", {"operation_id": "delete"}),
])
def test_model_step_budget_stops_catalog_and_rejected_operation_thrashing(model, name, args):
    model.script[:] = [
        AIMessage(content="", tool_calls=[{"id": "bounded", "name": name, "args": args}]),
        AIMessage(content="Must not invoke another model step"),
    ]
    events = rpc("agent.custom_integration_start", start(max_steps=1))
    assert events[-1]["type"] == "error", events
    assert not any(e["type"] in {"final", "custom_integration_read_request"} for e in events)
    assert len(model.script) == 1
    assert {t.name for t in model.bound} == {"search_custom_api_catalog", "read_custom_api"}


def test_model_step_budget_persists_across_native_resume(model):
    model.script[:] = [
        AIMessage(content="", tool_calls=[{"id": "bounded", "name": "read_custom_api", "args": {"operation_id": "devices"}}]),
        AIMessage(content="Must not invoke another model step"),
    ]
    params = start(max_steps=1)
    read = read_request(rpc("agent.custom_integration_start", params))
    resume = {"thread_id": params["thread_id"], "request_id": read["request_id"], "result": {"data": []}}
    events = rpc("agent.custom_integration_resume", resume)
    assert events[-1]["type"] == "error", events
    assert not any(e["type"] in {"final", "custom_integration_read_request"} for e in events)
    assert len(model.script) == 1
    assert [e["type"] for e in rpc("agent.custom_integration_resume", resume)] == ["error"]


def test_native_error_keeps_json_but_sets_real_toolmessage_error_status(model):
    model.script[:] = [
        AIMessage(content="", tool_calls=[{"id": "native-error", "name": "read_custom_api", "args": {"operation_id": "devices"}}]),
        AIMessage(content="Native read failed safely"),
    ]
    params = start(max_steps=2)
    read = read_request(rpc("agent.custom_integration_start", params))
    native_error = {"ok": False, "error": "synthetic native denial"}
    events = rpc("agent.custom_integration_resume", {
        "thread_id": params["thread_id"], "request_id": read["request_id"], "result": native_error,
    })
    result = next(e for e in events if e["type"] == "tool_result")
    assert result["success"] is False
    assert json.loads(result["result"]) == native_error
    message = next(m for m in model.observed if isinstance(m, ToolMessage))
    assert message.status == "error"
    assert json.loads(message.content) == native_error
    assert events[-2]["response"] == "Native read failed safely", events
    assert events[-1]["type"] == "done"


def test_configured_model_step_budget_applies_when_native_omits_override(model, monkeypatch):
    from ccie_sidecar import agent

    monkeypatch.setattr(agent, "get_saved_config", lambda: {"provider": "synthetic", "max_agent_steps": 1})
    events = rpc("agent.custom_integration_start", start())
    assert events[-1]["type"] == "error", events
    assert not any(e["type"] == "custom_integration_read_request" for e in events)
    assert [m for m in model.observed if isinstance(m, ToolMessage)] == []


def test_single_final_answer_completes_with_one_model_step(model):
    model.script[:] = [AIMessage(content="No API read needed")]
    events = rpc("agent.custom_integration_start", start(max_steps=1))
    assert events[-2]["response"] == "No API read needed", events
    assert events[-1]["type"] == "done"


@pytest.mark.parametrize("max_steps", [0, 33, True, "2", None, 1.5])
def test_native_model_step_override_is_a_strict_bounded_integer(model, max_steps):
    assert [e["type"] for e in rpc("agent.custom_integration_start", start(max_steps=max_steps))] == ["error"]
    assert model.bound == []
