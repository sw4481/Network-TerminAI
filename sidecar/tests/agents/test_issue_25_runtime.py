"""Delegated custom APIs at the real root graph/NDJSON/native-result seam."""
from __future__ import annotations

import copy
import io
import json
import socket
import subprocess
import sys
import threading
import types
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any
from uuid import uuid4

import pytest
from langchain.tools import tool
from langchain_core.language_models.chat_models import BaseChatModel
from langchain_core.messages import AIMessage, HumanMessage, ToolMessage
from langchain_core.outputs import ChatGeneration, ChatResult
from pydantic import Field

from ccie_sidecar import server


OPERATIONS = [
    {"id": "read", "method": "GET", "path": "/widgets", "summary": "List widgets", "read_only": True, "executable": True},
    {"id": "change", "method": "POST", "path": "/widgets", "summary": "Create widget", "read_only": False,
     "executable": False, "can_change": True},
]
CHILD_TOOLS = {"search_custom_api_catalog", "read_custom_api", "propose_custom_api_change"}


class DelegationModel(BaseChatModel):
    observer: Any = Field(exclude=True)
    names: list[str] = Field(default_factory=list)
    root: bool = False

    @property
    def _llm_type(self):
        return "issue-25-deterministic"

    def bind_tools(self, tools, **kwargs):
        schemas = {item.name: item.tool_call_schema.model_json_schema() for item in tools}
        self.names = list(schemas)
        # Root detection works against the pre-feature graph too, so the red
        # failure is the unavailable delegate at the public runtime boundary.
        self.root = "integration_id" in schemas["read_custom_api"]["properties"]
        self.observer["bindings"].append(("root" if self.root else "child", schemas))
        return self

    def _generate(self, messages, stop=None, run_manager=None, **kwargs):
        original = next(m.content for m in reversed(messages) if isinstance(m, HumanMessage))
        role = "root" if self.root else "child"
        self.observer["calls"].append((role, original))
        results = [m for m in messages if isinstance(m, ToolMessage)]
        if self.root:
            self.observer["root_messages"] = messages
            delegated = [m for m in results if m.name == "delegate_custom_api"]
            if delegated:
                response = AIMessage(id="root-final", content="ROOT_FINAL")
            else:
                targets = ["alpha"] if original.startswith("single") or original.startswith("builtin") else ["alpha", "alpha" if "same" in original else "beta"]
                if original.startswith("unknown"):
                    targets = ["unbound"]
                calls = [{"id": f"delegate-{index}", "name": "delegate_custom_api", "args": {
                    "integration_id": integration_id,
                    "message": ("CHANGE" if "change" in original else "READ") + f" child-{index}",
                }} for index, integration_id in enumerate(targets)]
                if original.startswith("builtin"):
                    calls.append({"id": "builtin", "name": "safe_builtin_inventory", "args": {}})
                response = AIMessage(id="root-plan", content="", tool_calls=calls)
        else:
            self.observer["child_messages"].append(messages)
            native = [m for m in results if m.name in {"read_custom_api", "propose_custom_api_change"}]
            if native:
                self.observer["native_results"].append((json.loads(native[-1].content), native[-1].status))
                response = AIMessage(id="shared-child-final", content="CHILD_ONLY:" + native[-1].content)
            else:
                change = original.startswith("CHANGE")
                response = AIMessage(id="shared-child-ai", content="", tool_calls=[{
                    "id": "shared-child-call", "name": "propose_custom_api_change" if change else "read_custom_api",
                    "args": {"operation_id": "change" if change else "read",
                             "arguments": {"body": {"name": original}} if change else {}},
                }])
        return ChatResult(generations=[ChatGeneration(message=response)])


@pytest.fixture
def observed(monkeypatch, tmp_path):
    from ccie_sidecar import agent
    from ccie_sidecar.providers import langchain_factory

    observed = {"bindings": [], "calls": [], "root_messages": [], "child_messages": [], "native_results": [],
                "control_ports": set()}
    monkeypatch.setenv("HOME", str(tmp_path))
    monkeypatch.setenv("APPDATA", str(tmp_path))
    monkeypatch.setattr(agent, "get_saved_config", lambda: {})
    monkeypatch.setattr(langchain_factory, "build_chat_model", lambda config: DelegationModel(observer=observed))
    monkeypatch.setattr(server, "_start_heartbeat", lambda stdout: None)

    @tool
    def safe_builtin_inventory() -> dict:
        """Return synthetic root-only inventory."""
        return {"data": ["builtin-only"]}

    module = types.ModuleType("ccie_sidecar.agents.structured_architect_builtins")
    module.build_structured_builtin_tools = lambda origins, **kwargs: ([safe_builtin_inventory], ["No executable builtin tools"])
    monkeypatch.setitem(sys.modules, module.__name__, module)

    connect = socket.socket.connect

    def forbidden(*args, **kwargs):
        raise AssertionError("delegation runtime attempted network I/O")

    def control_only(sock, address):
        if address[0] == "127.0.0.1" and address[1] in observed["control_ports"]:
            return connect(sock, address)
        return forbidden(sock, address)

    monkeypatch.setattr(socket.socket, "connect", control_only)
    monkeypatch.setattr(socket.socket, "connect_ex", forbidden)
    return observed


def start(message="parallel change", **extra):
    return {"thread_id": str(uuid4()), "message": message, "max_steps": 16, "history": [], "blocked_origins": [],
            "integrations": [{"id": identity, "revision": 1, "name": f"{identity.title()} API",
                              "instructions": f"Work only on {identity} widgets.", "operations": copy.deepcopy(OPERATIONS)}
                             for identity in ("alpha", "beta")], **extra}


def rpc(method, params, request_id="current-rpc"):
    output = io.StringIO()
    server.run_loop(io.StringIO(json.dumps({"id": request_id, "method": method, "params": params}) + "\n"), output)
    return [json.loads(line) for line in output.getvalue().splitlines()]


def native_request(events):
    assert not any(e["type"] in {"error", "final", "iac_approval_request"} for e in events), events
    requests = [e for e in events if e["type"] in {"custom_integration_read_request", "custom_integration_change_request"}]
    assert len(requests) == 1, events
    assert events[-1]["type"] == "done"
    return requests[0]


def resume(params, event, result, request_id="resume-rpc"):
    return rpc("agent.custom_integration_resume", {"thread_id": params["thread_id"],
               "request_id": event["request_id"], "result": result}, request_id)


@pytest.mark.parametrize("same_integration", [False, True])
def test_parallel_children_preserve_native_authority_namespace_ids_and_output_owner(observed, same_integration):
    params = start("parallel same change" if same_integration else "parallel change", max_steps=6)
    all_events = rpc("agent.custom_architect_start", params, "root-start")
    first = native_request(all_events)
    assert first["thread_id"] == params["thread_id"]
    assert first["type"] == "custom_integration_change_request"
    denied = {"ok": False, "error": "Exact native denial", "request_body": first["arguments"]["body"]}
    wrong = rpc("agent.custom_integration_resume", {"thread_id": params["thread_id"], "request_id": "wrong", "result": denied})
    assert [e["type"] for e in wrong] == ["error"]
    events = resume(params, first, denied, "resume-first")
    all_events += events
    second = native_request(events)
    assert all(e["id"] == "resume-first" for e in events)
    assert second["thread_id"] == params["thread_id"]
    assert second["request_id"] != first["request_id"]
    assert {first["integration_id"], second["integration_id"]} == ({"alpha"} if same_integration else {"alpha", "beta"})
    assert {first["arguments"]["body"]["name"], second["arguments"]["body"]["name"]} == {"CHANGE child-0", "CHANGE child-1"}
    assert [e["type"] for e in resume(params, first, denied)] == ["error"]
    approved = {"ok": True, "data": {"created": second["arguments"]["body"]}}
    events = resume(params, second, approved, "resume-second")
    all_events += events
    assert events[-2:] == [{"id": "resume-second", "type": "final", "response": "ROOT_FINAL"},
                          {"id": "resume-second", "type": "done"}]
    assert [e["type"] for e in resume(params, second, approved)] == ["error"]
    assert sorted((json.dumps(value, sort_keys=True), status) for value, status in observed["native_results"]) == sorted([
        (json.dumps(denied, sort_keys=True), "error"), (json.dumps(approved, sort_keys=True), "success"),
    ])
    # Parent tool replay must continue the saved child, not repeat child models.
    assert [role for role, _ in observed["calls"]].count("root") == 2
    assert [role for role, _ in observed["calls"]].count("child") == 4
    child_bindings = [schemas for role, schemas in observed["bindings"] if role == "child"]
    assert child_bindings
    for schemas in child_bindings:
        assert set(schemas) == CHILD_TOOLS
        for name in ("read_custom_api", "propose_custom_api_change"):
            assert set(schemas[name]["properties"]) == {"operation_id", "arguments"}
    parent_results = [m for m in observed["root_messages"] if isinstance(m, ToolMessage)]
    assert {m.name for m in parent_results} == {"delegate_custom_api"}
    assert {m.tool_call_id for m in parent_results} == {"delegate-0", "delegate-1"}
    assert all("CHILD_ONLY:" in str(m.content) for m in parent_results)
    assert not any("CHILD_ONLY:" in e.get("text", "") for e in all_events if e["type"] == "token")
    assert [e["response"] for e in all_events if e["type"] == "final"] == ["ROOT_FINAL"]
    attributed = [e for e in all_events if e["type"] == "tool_result" and "CHILD_ONLY:" in str(e.get("result", ""))]
    assert len(attributed) == 2 and all(e["name"] == "delegate_custom_api" for e in attributed)
    assert {e["integration_id"] for e in attributed} == ({"alpha"} if same_integration else {"alpha", "beta"})
    assert all(e["integration_name"] == f"{e['integration_id'].title()} API" for e in attributed)


def test_delegated_child_shares_root_budget_across_native_resume(observed):
    params = start("single read", max_steps=2)
    event = native_request(rpc("agent.custom_architect_start", params))
    events = resume(params, event, {"ok": True, "data": ["bounded"]})
    assert events[-1]["type"] == "error", events
    assert len(observed["calls"]) == 2
    assert [role for role, _ in observed["calls"]] == ["root", "child"]
    assert not any(e["type"] in {"final", "custom_integration_read_request"} for e in events)
    assert [e["type"] for e in resume(params, event, {})] == ["error"]


def test_delegated_cancel_and_cross_run_resume_cannot_consume_other_child(observed):
    first_params, other_params = start("single read"), start("single read")
    first = native_request(rpc("agent.custom_architect_start", first_params))
    other = native_request(rpc("agent.custom_architect_start", other_params))
    assert first["request_id"] != other["request_id"]
    assert [e["type"] for e in rpc("agent.custom_integration_cancel", {"thread_id": first_params["thread_id"]})] == ["done"]
    assert [e["type"] for e in resume(first_params, first, {"ok": True})] == ["error"]
    assert [e["type"] for e in resume(other_params, first, {"ok": True})] == ["error"]
    native = {"ok": True, "data": ["only-other-run"]}
    events = resume(other_params, other, native)
    assert events[-2]["response"] == "ROOT_FINAL", events
    assert observed["native_results"] == [(native, "success")]


def test_unknown_delegate_target_is_rejected_without_child_or_native_request(observed):
    events = rpc("agent.custom_architect_start", start("unknown read"))
    assert not any(e["type"] in {"custom_integration_read_request", "custom_integration_change_request"} for e in events)
    assert events[-2]["response"] == "ROOT_FINAL", events
    root_schemas = next(schemas for role, schemas in observed["bindings"] if role == "root")
    assert "delegate_custom_api" in root_schemas
    assert set(root_schemas["delegate_custom_api"]["properties"]) == {"integration_id", "message"}
    assert not any(role == "child" for role, _ in observed["calls"])
    rejected = next(m for m in observed["root_messages"] if isinstance(m, ToolMessage))
    assert rejected.name == "delegate_custom_api" and rejected.status == "error"


def test_root_builtin_and_delegated_custom_results_are_attributed_separately(observed):
    params = start("builtin read")
    event = native_request(rpc("agent.custom_architect_start", params))
    assert event["integration_id"] == "alpha"
    events = resume(params, event, {"ok": True, "data": ["delegated-custom"]})
    assert events[-2]["response"] == "ROOT_FINAL", events
    results = [m for m in observed["root_messages"] if isinstance(m, ToolMessage)]
    assert {m.name for m in results} == {"delegate_custom_api", "safe_builtin_inventory"}
    assert any("CHILD_ONLY:" in str(m.content) for m in results if m.name == "delegate_custom_api")
    assert all("safe_builtin_inventory" not in schemas for role, schemas in observed["bindings"] if role == "child")


def test_native_control_reaches_child_before_each_model_without_capability_leak(observed):
    checks = []
    capability = str(uuid4())

    class ControlHandler(BaseHTTPRequestHandler):
        def do_GET(self):
            checks.append((self.path, self.headers.get("X-Run-Capability")))
            self.send_response(204 if len(checks) <= 2 else 410)
            self.send_header("Content-Length", "0")
            self.end_headers()

        def log_message(self, *args):
            pass

    with ThreadingHTTPServer(("127.0.0.1", 0), ControlHandler) as control:
        thread = threading.Thread(target=control.serve_forever, daemon=True)
        thread.start()
        port = control.server_address[1]
        observed["control_ports"].add(port)
        url = f"http://127.0.0.1:{port}/active"
        params = start("single read", control={"url": url, "capability": capability})
        try:
            event = native_request(rpc("agent.custom_architect_start", params))
            events = resume(params, event, {"ok": True, "data": ["read-before-stop"]})
        finally:
            control.shutdown()
            thread.join(timeout=5)
    assert events[-1]["type"] == "error", events
    assert checks == [("/active", capability)] * 3
    assert [role for role, _ in observed["calls"]] == ["root", "child"]
    visible = json.dumps(events) + "\n".join(str(message.content)
        for messages in observed["child_messages"] for message in messages)
    assert capability not in visible and url not in visible
    child_prompts = "\n".join(str(message.content) for message in observed["child_messages"][0])
    assert "Alpha API" in child_prompts and "Beta API" not in child_prompts


def test_delegation_fixture_subprocess_uses_real_nested_graph_interrupt():
    fixture = Path(__file__).resolve().parents[1] / "fixtures" / "issue_25_sidecar.py"
    params = start("issue25 parallel changes")
    request = {"id": "fixture-delegation", "method": "agent.custom_architect_start", "params": params}
    completed = subprocess.run([sys.executable, "-I", str(fixture)], input=json.dumps(request) + "\n",
                               text=True, capture_output=True, timeout=30)
    assert completed.returncode == 0, completed.stderr
    events = [json.loads(line) for line in completed.stdout.splitlines()]
    own_events = [event for event in events if event.get("id") == request["id"]]
    event = native_request(own_events)
    assert event["thread_id"] == params["thread_id"]
    assert event["integration_id"] in {"alpha", "beta"}
    assert event["type"] == "custom_integration_change_request"
    assert event["arguments"]["body"]["name"].startswith("CHANGE issue25 parallel changes child-")
