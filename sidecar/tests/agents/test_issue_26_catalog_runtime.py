"""Catalog pagination at public standalone/root/delegated real graph seams."""
from __future__ import annotations

import copy
import io
import json
import os
import socket
from typing import Any
from uuid import uuid4

import pytest
from langchain_core.language_models.chat_models import BaseChatModel
from langchain_core.messages import AIMessage, ToolMessage
from langchain_core.outputs import ChatGeneration, ChatResult
from pydantic import Field

from ccie_sidecar import server


def operations():
    result = [{
        "id": f"operation-{index:03d}", "method": "GET", "path": f"/inventory/{index}",
        "summary": "Widget inventory" if index % 2 == 0 else "Service inventory",
        "read_only": True, "executable": True, "can_change": False,
        "parameters": [{"name": "scope", "in": "query", "required": False, "schema": {"type": "string"}}],
        "request_body": None,
    } for index in range(130)]
    result[121] = {
        "id": "admin-reset", "method": "POST", "path": "/admin/reset", "summary": "Unrelated admin reset",
        "read_only": False, "executable": False, "can_change": True,
        "parameters": [{"name": "X-Tenant", "in": "header", "required": True, "schema": {"type": "string"}}],
        "request_body": {"required": True, "content": {"application/json": {"schema": {
            "type": "object", "properties": {"reason": {"type": "string"}}, "required": ["reason"],
        }}}},
    }
    return result


class CatalogModel(BaseChatModel):
    observed: Any = Field(exclude=True)
    root: bool = False

    @property
    def _llm_type(self):
        return "issue-26-catalog-paging"

    def bind_tools(self, tools, **kwargs):
        schemas = {tool.name: tool.tool_call_schema.model_json_schema() for tool in tools}
        self.root = "integration_id" in schemas["read_custom_api"]["properties"]
        self.observed["schemas"].append(("root" if self.root else "scoped", schemas))
        return self

    def _generate(self, messages, stop=None, run_manager=None, **kwargs):
        results = [message for message in messages if isinstance(message, ToolMessage)]
        pages = [message for message in results if message.name == "search_custom_api_catalog"]
        if pages:
            self.observed["pages"].extend(pages)
            response = AIMessage(content="Catalog inspected")
        elif results:
            response = AIMessage(content="Delegated catalog inspected")
        elif self.root and self.observed["mode"] == "child":
            response = AIMessage(content="", tool_calls=[{
                "id": "delegate", "name": "delegate_custom_api",
                "args": {"integration_id": "catalog", "message": "Inspect the later catalog page"},
            }])
        else:
            response = AIMessage(content="", tool_calls=[{
                "id": f"page-{index}", "name": "search_custom_api_catalog", "args": args,
            } for index, args in enumerate(self.observed["arguments"])])
        return ChatResult(generations=[ChatGeneration(message=response)])


@pytest.fixture
def observed(monkeypatch, tmp_path):
    from ccie_sidecar import agent
    from ccie_sidecar.providers import langchain_factory

    state = {"mode": "standalone", "arguments": [], "pages": [], "schemas": []}
    monkeypatch.setenv("HOME", str(tmp_path))
    monkeypatch.setenv("APPDATA", str(tmp_path))
    monkeypatch.setenv("XDG_CONFIG_HOME", str(tmp_path))
    prefixes = ("ACI_", "CML_", "ISE_", "FMC_", "CATALYST_CENTER_", "SPLUNK_", "STEALTHWATCH_",
                "THOUSANDEYES_", "MERAKI_", "MIST_", "GRAFANA_", "PROMETHEUS_", "NETBOX_",
                "SECURE_ENDPOINT_", "CISCO_XDR_", "CISCO_SSE_", "ZABBIX_", "SKETCHFAB_")
    for name in list(os.environ):
        if name.startswith(prefixes):
            monkeypatch.delenv(name)
    monkeypatch.setattr(agent, "get_saved_config", lambda: {})
    monkeypatch.setattr(langchain_factory, "build_chat_model", lambda config: CatalogModel(observed=state))

    def forbidden(*args, **kwargs):
        raise AssertionError("catalog inspection attempted network I/O")

    monkeypatch.setattr(socket.socket, "connect", forbidden)
    monkeypatch.setattr(socket.socket, "connect_ex", forbidden)
    return state


def run(observed, *, mode="standalone", arguments=None, inventory=None):
    observed["mode"] = mode
    observed["arguments"] = [{}] if arguments is None else arguments
    integration = {"id": "catalog", "revision": 1, "name": "Complete catalog", "instructions": "Discover documented operations.",
                   "operations": copy.deepcopy(operations() if inventory is None else inventory)}
    params = {"thread_id": str(uuid4()), "message": "Inspect catalog", "history": [], "max_steps": 8}
    if mode == "standalone":
        method = "agent.custom_integration_start"
        params["integration"] = integration
    else:
        method = "agent.custom_architect_start"
        params.update({"integrations": [integration], "blocked_origins": []})
    output = io.StringIO()
    server.run_loop(io.StringIO(json.dumps({"id": "catalog-rpc", "method": method, "params": params}) + "\n"), output)
    events = [json.loads(line) for line in output.getvalue().splitlines()]
    own_events = [event for event in events if event.get("id") == "catalog-rpc"]
    assert not any(event["type"] in {"error", "custom_integration_read_request", "custom_integration_change_request"}
                   for event in own_events), own_events
    assert own_events[-1]["type"] == "done"
    return own_events


@pytest.mark.parametrize("mode", ["standalone", "root", "child"])
def test_later_page_preserves_complete_admin_operation_metadata(observed, mode):
    args = {"offset": 120, "limit": 6}
    if mode == "root":
        args["integration_id"] = "catalog"
    run(observed, mode=mode, arguments=[args])
    assert len(observed["pages"]) == 1
    message = observed["pages"][0]
    assert message.status == "success"
    page = json.loads(message.content)
    assert [item["id"] for item in page["operations"]] == [item["id"] for item in operations()[120:126]]
    assert page["total"] == 130
    assert page["next_offset"] == 126
    admin = next(item for item in page["operations"] if item["id"] == "admin-reset")
    if mode == "root":
        assert admin.pop("integration_id") == "catalog"
        assert admin.pop("integration_name") == "Complete catalog"
    assert admin == operations()[121]


@pytest.mark.parametrize("mode", ["standalone", "root", "child"])
def test_defaults_filter_before_offset_and_terminal_pages_preserve_inventory(observed, mode):
    run(observed, mode=mode, arguments=[
        {}, {"query": "widget", "offset": 50, "limit": 4},
        {"query": "widget", "offset": 64, "limit": 100},
        {"query": "widget", "offset": 65, "limit": 5},
        {"offset": 129, "limit": 100}, {"offset": 1_000_000, "limit": 1},
    ])
    pages = {message.tool_call_id: json.loads(message.content) for message in observed["pages"]}
    assert [item["id"] for item in pages["page-0"]["operations"]] == [item["id"] for item in operations()[:20]]
    assert pages["page-0"]["total"] == 130 and pages["page-0"]["next_offset"] == 20
    assert [item["id"] for item in pages["page-1"]["operations"]] == [f"operation-{index:03d}" for index in (100, 102, 104, 106)]
    assert pages["page-1"]["total"] == 65 and pages["page-1"]["next_offset"] == 54
    assert [item["id"] for item in pages["page-2"]["operations"]] == ["operation-128"]
    assert pages["page-2"]["total"] == 65 and pages["page-2"]["next_offset"] is None
    assert pages["page-3"] == {"operations": [], "total": 65, "next_offset": None}
    assert [item["id"] for item in pages["page-4"]["operations"]] == ["operation-129"]
    assert pages["page-4"]["total"] == 130 and pages["page-4"]["next_offset"] is None
    assert pages["page-5"] == {"operations": [], "total": 130, "next_offset": None}
    role, schemas = observed["schemas"][-1]
    schema = schemas["search_custom_api_catalog"]["properties"]
    assert set(schema) == ({"query", "integration_id", "offset", "limit"} if role == "root" else {"query", "offset", "limit"})
    assert schema["offset"]["default"] == 0 and schema["offset"]["minimum"] == 0 and schema["offset"]["maximum"] == 1_000_000
    assert schema["limit"]["default"] == 20 and schema["limit"]["minimum"] == 1 and schema["limit"]["maximum"] == 100


def test_unknown_root_target_cannot_page_into_another_catalog(observed):
    run(observed, mode="root", arguments=[{"integration_id": "unknown", "offset": 100, "limit": 100}])
    assert json.loads(observed["pages"][0].content) == {"operations": [], "total": 0, "next_offset": None}


@pytest.mark.parametrize("mode", ["standalone", "root", "child"])
@pytest.mark.parametrize("arguments", [
    {"offset": -1}, {"offset": 1_000_001}, {"offset": True}, {"offset": "0"}, {"offset": 1.5},
    {"limit": 0}, {"limit": 101}, {"limit": False}, {"limit": "2"}, {"limit": 1.5},
])
def test_invalid_page_bounds_are_visible_tool_errors_without_transport_fallback(observed, mode, arguments):
    events = run(observed, mode=mode, arguments=[arguments])
    assert len(observed["pages"]) == 1
    assert observed["pages"][0].status == "error"
    if mode != "child":
        assert any(event["type"] == "tool_result" and event["success"] is False for event in events)


@pytest.mark.parametrize("mode", ["standalone", "root", "child"])
def test_large_page_fails_explicitly_and_smaller_pages_retain_full_metadata(observed, mode):
    inventory = operations()[:2]
    description = "Complete field metadata. " * 7000
    for operation in inventory:
        operation["parameters"][0]["schema"]["description"] = description
    run(observed, mode=mode, inventory=inventory, arguments=[{"limit": 2}, {"limit": 1}, {"offset": 1, "limit": 1}])
    messages = {message.tool_call_id: message for message in observed["pages"]}
    assert messages["page-0"].status == "error"
    assert "256" in messages["page-0"].content and "limit" in messages["page-0"].content.lower()
    for call_id, operation in (("page-1", inventory[0]), ("page-2", inventory[1])):
        assert messages[call_id].status == "success"
        page = json.loads(messages[call_id].content)
        assert page["total"] == 2 and len(page["operations"]) == 1
        value = page["operations"][0]
        if mode == "root":
            value.pop("integration_id")
            value.pop("integration_name")
        assert value == operation
