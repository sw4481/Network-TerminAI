"""Structured Architect graph/NDJSON tests; builtin transport is a separate seam."""
from __future__ import annotations

import copy
import io
import json
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from contextlib import contextmanager
import socket
import subprocess
import sys
from pathlib import Path
import types
from uuid import uuid4

import pytest
from langchain.tools import tool
from langchain_core.language_models.chat_models import BaseChatModel
from langchain_core.messages import AIMessage, ToolMessage
from langchain_core.outputs import ChatGeneration, ChatResult
from pydantic import Field

from ccie_sidecar import server


CUSTOM_TOOLS = {"search_custom_api_catalog", "read_custom_api", "propose_custom_api_change"}
ORIGIN = "https://never-prompt.synthetic.invalid:8443"
DIAGNOSTIC = "Synthetic restriction: SSH helpers are unavailable in this structured lane."
INTEGRATIONS = [
    {"id": "alpha", "revision": 1, "name": "Alpha API", "instructions": "Inspect Alpha widgets.",
     "operations": [{"id": "operation", "method": "GET", "path": "/widgets", "summary": "List widgets",
                     "read_only": True, "executable": True}]},
    {"id": "beta", "revision": 2, "name": "Beta API", "instructions": "Propose Beta widgets.",
     "operations": [{"id": "operation", "method": "POST", "path": "/widgets", "summary": "Create widgets",
                     "read_only": False, "executable": False, "can_change": True}]},
]


class RootModel(BaseChatModel):
    script: list[AIMessage] = Field(default_factory=list)
    observed: list = Field(default_factory=list)
    bound: list = Field(default_factory=list)
    factory_origins: list = Field(default_factory=list)
    factory_checks: list = Field(default_factory=list)
    control_ports: set[int] = Field(default_factory=set)

    @property
    def _llm_type(self):
        return "issue-24-deterministic"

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

    model = RootModel()
    monkeypatch.setenv("HOME", str(tmp_path))
    monkeypatch.setenv("APPDATA", str(tmp_path))
    monkeypatch.setattr(agent, "get_saved_config", lambda: {})
    monkeypatch.setattr(langchain_factory, "build_chat_model", lambda config: model)
    monkeypatch.setattr(server, "_start_heartbeat", lambda stdout: None)

    @tool
    def safe_builtin_inventory() -> dict:
        """Return synthetic inventory without external I/O."""
        return {"inventory": ["synthetic-device"]}

    # Inject only the builtin factory boundary, not runtime/graph/HTTP. The real
    # constrained transport and mixed-mode safety have their own worker tests.
    module = types.ModuleType("ccie_sidecar.agents.structured_architect_builtins")
    origins = []

    def build_structured_builtin_tools(blocked_origins, *, cancel_check=None):
        origins.append(list(blocked_origins))
        model.factory_checks.append(cancel_check)
        return [safe_builtin_inventory], [DIAGNOSTIC]

    module.build_structured_builtin_tools = build_structured_builtin_tools
    monkeypatch.setitem(sys.modules, module.__name__, module)
    model.factory_origins = origins

    connect = socket.socket.connect

    def forbidden(*args, **kwargs):
        raise AssertionError("root runtime attempted network I/O")

    def control_only(sock, address):
        if address[0] == "127.0.0.1" and address[1] in model.control_ports:
            return connect(sock, address)
        return forbidden(sock, address)

    monkeypatch.setattr(socket.socket, "connect", control_only)
    monkeypatch.setattr(socket.socket, "connect_ex", forbidden)
    return model


def start(**extra):
    return {"thread_id": str(uuid4()), "integrations": copy.deepcopy(INTEGRATIONS),
            "blocked_origins": [ORIGIN], "message": "Inspect Alpha, propose Beta", "history": [],
            "max_steps": 3, **extra}


def rpc(method, params, request_id="current-rpc"):
    output = io.StringIO()
    server.run_loop(io.StringIO(json.dumps({"id": request_id, "method": method, "params": params}) + "\n"), output)
    return [json.loads(line) for line in output.getvalue().splitlines()]


def request_event(events):
    assert not any(e["type"] in {"error", "final", "iac_approval_request"} for e in events), events
    native = [e for e in events if e["type"] in {"custom_integration_read_request", "custom_integration_change_request"}]
    assert len(native) == 1, events
    assert events[-1]["type"] == "done"
    return native[0]


def test_root_routes_two_custom_ids_and_safe_builtin_through_real_parallel_graph(model):
    model.script[:] = [
        AIMessage(content="", tool_calls=[{"id": "catalog", "name": "search_custom_api_catalog", "args": {"query": "widgets"}}]),
        AIMessage(content="", tool_calls=[
            {"id": "alpha-read", "name": "read_custom_api", "args": {"integration_id": "alpha", "operation_id": "operation"}},
            {"id": "beta-change", "name": "propose_custom_api_change", "args": {
                "integration_id": "beta", "operation_id": "operation", "arguments": {"body": {"name": "widget"}},
            }},
            {"id": "builtin", "name": "safe_builtin_inventory", "args": {}},
        ]),
        AIMessage(content="Both native results handled"),
    ]
    params = start()
    first = request_event(rpc("agent.custom_architect_start", params, "root-start"))
    assert first["thread_id"] == params["thread_id"]
    assert {tool.name for tool in model.bound} == CUSTOM_TOOLS | {"safe_builtin_inventory", "delegate_custom_api"}
    schemas = {tool.name: tool.tool_call_schema.model_json_schema() for tool in model.bound}
    for name in ("read_custom_api", "propose_custom_api_change"):
        assert set(schemas[name]["properties"]) == {"integration_id", "operation_id", "arguments"}
        assert set(schemas[name]["required"]) == {"integration_id", "operation_id"}
    assert set(schemas["search_custom_api_catalog"]["properties"]) == {"query", "integration_id", "offset", "limit"}
    catalog = next(m for m in model.observed if isinstance(m, ToolMessage) and m.name == "search_custom_api_catalog")
    operations = json.loads(catalog.content)["operations"]
    assert {(op["integration_id"], op["integration_name"]) for op in operations} == {("alpha", "Alpha API"), ("beta", "Beta API")}
    assert not any(m.name in {"read_custom_api", "propose_custom_api_change"} for m in model.observed if isinstance(m, ToolMessage))
    assert model.factory_origins == [[ORIGIN]]
    prompts = "\n".join(str(m.content) for m in model.observed)
    assert "Alpha API" in prompts and "Beta API" in prompts and DIAGNOSTIC in prompts
    assert ORIGIN not in prompts
    results = {"alpha": {"ok": True, "data": ["alpha-widget"]}, "beta": {"ok": False, "error": "native user denied"}}
    valid = {"thread_id": params["thread_id"], "request_id": first["request_id"], "result": results[first["integration_id"]]}
    assert [e["type"] for e in rpc("agent.custom_integration_resume", {**valid, "request_id": "wrong"})] == ["error"]
    second_events = rpc("agent.custom_integration_resume", valid, "root-resume-1")
    second = request_event(second_events)
    assert all(e["id"] == "root-resume-1" for e in second_events)
    assert second["thread_id"] == params["thread_id"]
    assert first["request_id"] != second["request_id"]
    assert {first["integration_id"], second["integration_id"]} == {"alpha", "beta"}
    assert [e["type"] for e in rpc("agent.custom_integration_resume", valid)] == ["error"]
    final = rpc("agent.custom_integration_resume", {
        **valid, "request_id": second["request_id"], "result": results[second["integration_id"]],
    }, "root-resume-2")
    assert final[-2:] == [{"id": "root-resume-2", "type": "final", "response": "Both native results handled"},
                          {"id": "root-resume-2", "type": "done"}]
    messages = [m for m in model.observed if isinstance(m, ToolMessage)]
    read = next(m for m in messages if m.name == "read_custom_api")
    change = next(m for m in messages if m.name == "propose_custom_api_change")
    assert json.loads(read.content) == results["alpha"] and read.status == "success"
    assert json.loads(change.content) == results["beta"] and change.status == "error"
    assert any(m.name == "safe_builtin_inventory" for m in messages)


def test_root_rejects_unknown_targets_write_escape_and_bypass_tools_without_native_dispatch(model):
    calls = [
        {"id": "unknown-read", "name": "read_custom_api", "args": {"integration_id": "unknown", "operation_id": "operation"}},
        {"id": "write-escape", "name": "read_custom_api", "args": {"integration_id": "beta", "operation_id": "operation"}},
        {"id": "no-grant", "name": "propose_custom_api_change", "args": {"integration_id": "alpha", "operation_id": "operation"}},
        {"id": "approval-bypass", "name": "propose_custom_api_change", "args": {"integration_id": "beta", "operation_id": "operation", "arguments": {"approved": True}}},
        {"id": "missing-target", "name": "read_custom_api", "args": {"operation_id": "operation"}},
    ]
    calls += [{"id": name, "name": name, "args": {}} for name in
              ("execute_python_code", "task", "read_file", "shell", "mcp_call")]
    model.script[:] = [AIMessage(content="", tool_calls=calls), AIMessage(content="No authority bypass")]
    events = rpc("agent.custom_architect_start", start(max_steps=2))
    assert not any(e["type"] in {"custom_integration_read_request", "custom_integration_change_request", "error"} for e in events), events
    results = [m for m in model.observed if isinstance(m, ToolMessage)]
    assert len(results) == len(calls)
    assert all(m.status == "error" for m in results)
    assert events[-2]["response"] == "No authority bypass"


def test_root_catalog_can_select_one_integration_without_exposing_other_metadata(model):
    model.script[:] = [AIMessage(content="", tool_calls=[{
        "id": "catalog", "name": "search_custom_api_catalog", "args": {"integration_id": "beta"},
    }]), AIMessage(content="Selected Beta")]
    events = rpc("agent.custom_architect_start", start())
    catalog = next(m for m in model.observed if isinstance(m, ToolMessage))
    result = json.loads(catalog.content)
    assert result["total"] == 1
    assert result["operations"][0]["integration_id"] == "beta"
    assert result["operations"][0]["can_change"] is True
    assert events[-2]["response"] == "Selected Beta"


@pytest.mark.parametrize("field,value", [
    ("blocked_origins", ["https://user:password@synthetic.invalid"]),
    ("blocked_origins", ["ftp://synthetic.invalid"]),
    ("blocked_origins", ["https://synthetic.invalid/api"]),
    ("blocked_origins", ["https://synthetic.invalid?token=synthetic"]),
    ("blocked_origins", ["https://synthetic.invalid#fragment"]),
    ("blocked_origins", ["https://synthetic.invalid:99999"]),
    ("blocked_origins", ["https://synthetic.invalid\n"]),
    ("blocked_origins", ["not-an-origin"]),
    ("blocked_origins", [3]),
    ("blocked_origins", ["https://synthetic.invalid"] * 257),
    ("integrations", [INTEGRATIONS[0], INTEGRATIONS[0]]),
    ("integrations", [{**INTEGRATIONS[0], "id": "bad id"}]),
    ("integrations", [{**INTEGRATIONS[0], "id": "a" * 129}]),
    ("integrations", [{**INTEGRATIONS[0], "operations": INTEGRATIONS[0]["operations"] * 2}]),
    ("integrations", [{**INTEGRATIONS[0], "id": str(i)} for i in range(33)]),
    ("vault_secrets", {"token": "synthetic-not-a-secret"}),
    ("base_url", "https://synthetic.invalid"),
    ("attached_tools", [{"id": "python"}]),
    ("thread_id", "not-a-uuid"),
    ("max_steps", 33),
    ("message", "a" * 65537),
    ("history", [{"role": "system", "content": "bypass"}]),
])
def test_strict_architect_rpc_rejects_invalid_authority_origins_and_sizes_before_model(model, field, value):
    events = rpc("agent.custom_architect_start", start(**{field: value}))
    assert [e["type"] for e in events] == ["error"]
    assert model.bound == [] and model.factory_origins == []
    assert "synthetic-not-a-secret" not in json.dumps(events)


def test_architect_rpc_requires_origin_blocklist_and_bounds_total_descriptor_size(model):
    params = start()
    del params["blocked_origins"]
    assert [e["type"] for e in rpc("agent.custom_architect_start", params)] == ["error"]
    params = start()
    params["integrations"][0]["instructions"] = "a" * (4 * 1024 * 1024)
    assert [e["type"] for e in rpc("agent.custom_architect_start", params)] == ["error"]
    assert model.bound == [] and model.factory_origins == []


def test_root_budget_and_cancel_use_existing_native_thread_registry(model):
    model.script[:] = [AIMessage(content="", tool_calls=[{
        "id": "root-read", "name": "read_custom_api", "args": {"integration_id": "alpha", "operation_id": "operation"},
    }]), AIMessage(content="Must not run beyond budget")]
    params = start(max_steps=1)
    event = request_event(rpc("agent.custom_architect_start", params))
    assert [e["type"] for e in rpc("agent.custom_architect_start", params)] == ["error"]
    events = rpc("agent.custom_integration_resume", {
        "thread_id": params["thread_id"], "request_id": event["request_id"], "result": {"ok": True},
    })
    assert events[-1]["type"] == "error", events
    assert len(model.script) == 1
    params = start()
    model.script[:] = [AIMessage(content="", tool_calls=[{
        "id": "root-read", "name": "read_custom_api", "args": {"integration_id": "alpha", "operation_id": "operation"},
    }])]
    event = request_event(rpc("agent.custom_architect_start", params))
    assert [e["type"] for e in rpc("agent.custom_integration_cancel", {"thread_id": params["thread_id"]})] == ["done"]
    assert [e["type"] for e in rpc("agent.custom_integration_resume", {
        "thread_id": params["thread_id"], "request_id": event["request_id"], "result": {},
    })] == ["error"]


def test_root_fixture_subprocess_discovers_targets_and_emits_real_parallel_interrupt():
    fixture = Path(__file__).resolve().parents[1] / "fixtures" / "issue_24_sidecar.py"
    params = start(message="issue24 mixed synthetic widget")
    request = {"id": "fixture-root", "method": "agent.custom_architect_start", "params": params}
    completed = subprocess.run(
        [sys.executable, "-I", str(fixture)], input=json.dumps(request) + "\n",
        text=True, capture_output=True, timeout=30,
    )
    assert completed.returncode == 0, completed.stderr
    events = [json.loads(line) for line in completed.stdout.splitlines()]
    own_events = [event for event in events if event.get("id") == request["id"]]
    event = request_event(own_events)
    assert event["thread_id"] == params["thread_id"]
    assert event["operation_id"] == "operation"
    assert event["integration_id"] in {"alpha", "beta"}
    assert event["type"] == ("custom_integration_read_request" if event["integration_id"] == "alpha" else "custom_integration_change_request")
    calls = [event for event in own_events if event["type"] == "tool_call"]
    assert {event["name"] for event in calls} == CUSTOM_TOOLS
    targets = {event["args"]["integration_id"] for event in calls if "integration_id" in event["args"]}
    assert targets == {"alpha", "beta"}


@pytest.mark.parametrize("origin", [
    "http://synthetic.invalid:80", "http://user:password@127.0.0.1:80",
    "http://127.0.0.1:80/api", "http://127.0.0.1:80?token=x", "http://127.0.0.1:0",
])
def test_root_fixture_grafana_argument_accepts_only_loopback_test_origins(origin):
    fixture = Path(__file__).resolve().parents[1] / "fixtures" / "issue_24_sidecar.py"
    completed = subprocess.run([sys.executable, "-I", str(fixture), "--grafana-origin", origin],
                               input="", text=True, capture_output=True, timeout=30)
    assert completed.returncode == 2
    assert "loopback" in completed.stderr.lower()


@pytest.mark.parametrize("mode", ["builtin mixed", "stop builtin"])
def test_root_fixture_combines_real_grafana_http_with_native_custom_interrupt(mode):
    received = []

    class HealthHandler(BaseHTTPRequestHandler):
        def do_GET(self):
            received.append((self.path, self.headers.get("Authorization")))
            body = json.dumps({"database": "ok", "service": "synthetic-grafana"}).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def log_message(self, *args):
            pass

    fixture = Path(__file__).resolve().parents[1] / "fixtures" / "issue_24_sidecar.py"
    with ThreadingHTTPServer(("127.0.0.1", 0), HealthHandler) as recording:
        thread = threading.Thread(target=recording.serve_forever, daemon=True)
        thread.start()
        origin = f"http://127.0.0.1:{recording.server_address[1]}"
        params = start(message=f"issue24 {mode} synthetic widget", blocked_origins=["http://127.0.0.1:1"])
        request = {"id": "fixture-builtin-root", "method": "agent.custom_architect_start", "params": params}
        try:
            completed = subprocess.run(
                [sys.executable, "-I", str(fixture), "--grafana-origin", origin],
                input=json.dumps(request) + "\n", text=True, capture_output=True, timeout=30,
            )
        finally:
            recording.shutdown()
            thread.join(timeout=5)
    assert completed.returncode == 0, completed.stderr
    events = [json.loads(line) for line in completed.stdout.splitlines()]
    own_events = [event for event in events if event.get("id") == request["id"]]
    if mode == "stop builtin":
        assert own_events[-2]["type"] == "final", own_events
        assert received == [("/api/health", "Bearer synthetic-only")] * 2
        assert {event["name"] for event in own_events if event["type"] == "tool_call"} == {"grafana_api_call"}
        return
    native = request_event(own_events)
    assert native["type"] == "custom_integration_read_request"
    assert native["integration_id"] == "alpha"
    assert received == [("/api/health", "Bearer synthetic-only")]
    assert {event["name"] for event in own_events if event["type"] == "tool_call"} == {
        "search_custom_api_catalog", "read_custom_api", "grafana_api_call",
    }
    assert "synthetic-only" not in completed.stdout


@contextmanager
def native_control_http(statuses):
    received = []

    class ControlHandler(BaseHTTPRequestHandler):
        def do_GET(self):
            received.append((self.path, dict(self.headers)))
            status = statuses[min(len(received) - 1, len(statuses) - 1)]
            self.send_response(status)
            self.send_header("Set-Cookie", "must-not-reuse=synthetic")
            if status == 302:
                self.send_header("Location", "/must-not-follow")
            self.send_header("Content-Length", "0")
            self.end_headers()

        def log_message(self, *args):
            pass

    with ThreadingHTTPServer(("127.0.0.1", 0), ControlHandler) as recording:
        thread = threading.Thread(target=recording.serve_forever, daemon=True)
        thread.start()
        port = recording.server_address[1]
        try:
            yield f"http://127.0.0.1:{port}/active", received, port
        finally:
            recording.shutdown()
            thread.join(timeout=5)


def test_native_control_is_checked_before_every_root_model_and_never_exposed(model):
    model.script[:] = [AIMessage(content="", tool_calls=[{
        "id": "builtin", "name": "safe_builtin_inventory", "args": {},
    }]), AIMessage(content="Must not generate after native Stop")]
    capability = str(uuid4())
    with native_control_http([204, 410]) as (url, received, port):
        model.control_ports.add(port)
        events = rpc("agent.custom_architect_start", start(control={"url": url, "capability": capability}))
        assert events[-1]["type"] == "error", events
        assert len(model.script) == 1
        assert [path for path, headers in received] == ["/active", "/active"]
        assert all(headers.get("X-Run-Capability") == capability for path, headers in received)
        assert all("Cookie" not in headers for path, headers in received)
        assert callable(model.factory_checks[0])
    material = json.dumps(events) + "\n".join(str(message.content) for message in model.observed)
    assert capability not in material and url not in material
    assert not any(e["type"] == "final" for e in events)


@pytest.mark.parametrize("status", [403, 410, 500, 302])
def test_native_control_non_204_fails_closed_without_model_or_redirect(model, status):
    model.script[:] = [AIMessage(content="Must not generate")]
    with native_control_http([status]) as (url, received, port):
        model.control_ports.add(port)
        events = rpc("agent.custom_architect_start", start(control={"url": url, "capability": str(uuid4())}))
    assert [e["type"] for e in events] == ["error"]
    assert len(model.script) == 1
    assert [path for path, headers in received] == ["/active"]


def test_native_control_callback_uses_actual_http_without_proxy_or_reused_cookies(model, monkeypatch):
    model.script[:] = [AIMessage(content="Control active")]
    monkeypatch.setenv("HTTP_PROXY", "http://127.0.0.1:1")
    monkeypatch.setenv("ALL_PROXY", "http://127.0.0.1:1")
    monkeypatch.setenv("NO_PROXY", "")
    capability = str(uuid4())
    with native_control_http([204]) as (url, received, port):
        model.control_ports.add(port)
        events = rpc("agent.custom_architect_start", start(control={"url": url, "capability": capability}))
        assert events[-2]["response"] == "Control active", events
        assert model.factory_checks[0]() is True
        assert len(received) == 2
        assert all(headers.get("X-Run-Capability") == capability and "Cookie" not in headers for path, headers in received)


def test_native_control_connection_failure_prevents_any_model_work(model):
    model.script[:] = [AIMessage(content="Must not generate")]
    with socket.socket() as reserved:
        reserved.bind(("127.0.0.1", 0))
        port = reserved.getsockname()[1]
    model.control_ports.add(port)
    events = rpc("agent.custom_architect_start", start(control={
        "url": f"http://127.0.0.1:{port}/active", "capability": str(uuid4()),
    }))
    assert [e["type"] for e in events] == ["error"]
    assert len(model.script) == 1


def test_native_control_stop_after_interrupt_prevents_next_model_on_resume(model):
    model.script[:] = [AIMessage(content="", tool_calls=[{
        "id": "read", "name": "read_custom_api", "args": {"integration_id": "alpha", "operation_id": "operation"},
    }]), AIMessage(content="Must not generate")]
    with native_control_http([204, 410]) as (url, received, port):
        model.control_ports.add(port)
        params = start(control={"url": url, "capability": str(uuid4())})
        event = request_event(rpc("agent.custom_architect_start", params))
        events = rpc("agent.custom_integration_resume", {
            "thread_id": params["thread_id"], "request_id": event["request_id"], "result": {"ok": True},
        })
        assert events[-1]["type"] == "error", events
        assert len(model.script) == 1
        assert len(received) == 2


@pytest.mark.parametrize("control", [
    {"url": "http://localhost:8000/active", "capability": str(uuid4())},
    {"url": "http://[::1]:8000/active", "capability": str(uuid4())},
    {"url": "http://192.0.2.1:8000/active", "capability": str(uuid4())},
    {"url": "https://127.0.0.1:8000/active", "capability": str(uuid4())},
    {"url": "http://127.0.0.1/active", "capability": str(uuid4())},
    {"url": "http://127.0.0.1:0/active", "capability": str(uuid4())},
    {"url": "http://user:password@127.0.0.1:8000/active", "capability": str(uuid4())},
    {"url": "http://127.0.0.1:8000/other", "capability": str(uuid4())},
    {"url": "http://127.0.0.1:8000/active?approved=true", "capability": str(uuid4())},
    {"url": "http://127.0.0.1:8000/active#fragment", "capability": str(uuid4())},
    {"url": "http://127.0.0.1:8000/active", "capability": "not-a-uuid"},
    {"url": "http://127.0.0.1:8000/active", "capability": str(uuid4()), "headers": {}},
])
def test_native_control_accepts_no_product_http_or_authority_overrides(model, control):
    assert [e["type"] for e in rpc("agent.custom_architect_start", start(control=control))] == ["error"]
    assert model.bound == [] and model.factory_origins == []
