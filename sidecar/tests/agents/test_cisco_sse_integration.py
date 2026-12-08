"""SSE-only chat and both Architect paths share grounded vendor calls."""
from __future__ import annotations

import json
import sys
import types

import pytest

from ccie_sidecar.agents import architect_subagents as architect
from ccie_sidecar.agents import code_exec
from ccie_sidecar.agents.deepagents_tools import (
    create_catalog_search_tool,
    create_execute_python_code_tool,
)

PATH = "/deployments/v2/networktunnelgroups"
CATALOG = {"id": "cisco_sse", "entries": [{
    "name": "listNetworkTunnelGroups",
    "description": "List Cisco Secure Access network tunnel groups",
    "endpoint": {"method": "GET", "path": PATH},
}]}


@pytest.fixture
def bound_sse(monkeypatch):
    calls = []
    module = types.ModuleType("ccie_sidecar.cisco_sse")

    def install(globals_dict, emit=None):
        def call(method, path, body=None, query_params=None):
            calls.append((method, path, query_params))
            return json.dumps({"status_code": 200, "data": [{"id": "synthetic-tunnel"}],
                               "error": None, "blast_radius": "low"})
        globals_dict["cisco_sse_api_call"] = call

    module.install_cisco_sse = install
    module.test_connection = lambda config: {"ok": True, "message": config["deployment"]}
    monkeypatch.setitem(sys.modules, "ccie_sidecar.cisco_sse", module)
    config = types.ModuleType("ccie_sidecar.cisco_sse_config")
    config.get_cisco_sse_config = lambda: {"api_key": "synthetic", "api_secret": "synthetic"}
    monkeypatch.setitem(sys.modules, "ccie_sidecar.cisco_sse_config", config)
    monkeypatch.setattr("ccie_sidecar.feature_flags.context_graph_enabled", lambda: False)
    monkeypatch.setattr("ccie_sidecar.agents.graph_helper.memory_first_preamble", lambda: "")
    monkeypatch.setattr(code_exec, "_build_env_overrides", lambda _secrets: {})
    monkeypatch.setattr("ccie_sidecar.proxmox_api.helper.install_proxmox",
                        lambda g, **kw: g.update(proxmox=object()))
    monkeypatch.setattr("ccie_sidecar.agent_computer_helper.install_computer",
                        lambda g, **kw: g.update(computer=object()))
    return calls, config


def _only_sse(monkeypatch):
    specs = [s for s in architect.VENDOR_SPECS if s["id"] == "cisco_sse"]
    assert len(specs) == 1, "SSE must be registered with Architect"
    monkeypatch.setattr(architect, "VENDOR_SPECS", specs)


def _discover_and_call(tool):
    search = create_catalog_search_tool(tool)
    assert search is not None
    matches = search.invoke({"query": "list network tunnel groups", "catalog_id": "cisco_sse"})
    assert any(m.get("path") == PATH for m in matches["matches"])
    output = tool.invoke({"code": f"print(json.loads(cisco_sse_api_call('GET', {PATH!r}, query_params={{'limit': 1}}))['data'])"})
    assert "synthetic-tunnel" in output


def test_standalone_sse_has_only_sse_vendor_bindings_and_catalog(bound_sse):
    tool = create_execute_python_code_tool("cisco_sse", {}, lambda _e: None, catalogs=[CATALOG])
    _discover_and_call(tool)
    assert bound_sse[0] == [("GET", PATH, {"limit": 1})]
    sandbox = code_exec._build_sandbox_globals("cisco_sse", {}, catalogs=[CATALOG])
    assert "cisco_sse_api_call" in sandbox
    for name in ("ise_api_call", "secure_endpoint_api_call", "meraki_api_call", "proxmox", "computer"):
        assert name not in sandbox
    assert sandbox["api_catalog"].catalog_ids == ["cisco_sse"]
    assert "cisco_sse_api_call" in tool.description
    assert "- computer:" not in tool.description


def test_standalone_filters_other_vendor_catalogs(bound_sse):
    other = {"id": "ise", "entries": [{"name": "notSse", "endpoint": {"method": "GET", "path": "/ers/config/networkdevice"}}]}
    sandbox = code_exec._build_sandbox_globals("cisco_sse", {}, catalogs=[CATALOG, other])
    assert sandbox["api_catalog"].catalog_ids == ["cisco_sse"]


def test_undiscovered_standalone_call_does_not_execute(bound_sse):
    tool = create_execute_python_code_tool("cisco_sse", {}, lambda _e: None, catalogs=[CATALOG])
    tool.invoke({"code": f"cisco_sse_api_call('GET', {PATH!r})"})
    assert bound_sse[0] == []


def test_architect_direct_calls_sse_without_delegation(bound_sse, monkeypatch):
    _only_sse(monkeypatch)
    tool, ids = architect.build_architect_direct_tool(catalogs=[CATALOG])
    assert ids == ["cisco_sse"]
    assert "cisco_sse_api_call" in tool.description
    _discover_and_call(tool)
    assert len(bound_sse[0]) == 1


def test_architect_specialist_calls_sse(bound_sse, monkeypatch):
    _only_sse(monkeypatch)
    specialists = architect.build_vendor_subagents(catalogs=[CATALOG])
    assert [s["name"] for s in specialists] == ["cisco_sse-specialist"]
    tool = next(t for t in specialists[0]["tools"] if t.name == "execute_python_code")
    _discover_and_call(tool)
    assert len(bound_sse[0]) == 1


def test_architect_config_detection_routing_and_defaults(bound_sse, monkeypatch):
    _only_sse(monkeypatch)
    monkeypatch.setattr(architect, "load_keyword_overrides", lambda: {})
    assert architect.configured_vendor_ids() == ["cisco_sse"]
    assert architect.detect_vendor_ids("show Cisco SSE tunnel groups", ["cisco_sse"]) == ["cisco_sse"]
    assert architect.detect_vendor_ids("Cisco Secure Access policies", ["cisco_sse"]) == ["cisco_sse"]
    assert architect.detect_vendor_ids("show security policy", ["cisco_sse"]) == []
    assert architect.detect_vendor_ids("Cisco SSE tunnels", ["ise"]) == []
    assert "cisco_sse" in architect.architect_routing_hint("Cisco SSE tunnels", ["cisco_sse"])
    bound_sse[1].get_cisco_sse_config = lambda: None
    assert architect.configured_vendor_ids() == []


@pytest.mark.parametrize("mode", ["standalone", "direct", "specialist"])
def test_shipped_catalog_drives_each_execution_path(bound_sse, monkeypatch, mode):
    from pathlib import Path
    entries = json.loads((Path(__file__).resolve().parents[3] / "bundled-agents/cisco-sse/tools.json").read_text())
    catalogs = [{"id": "cisco_sse", "entries": entries}]
    if mode == "standalone":
        tool = create_execute_python_code_tool("cisco_sse", {}, lambda _e: None, catalogs=catalogs)
    else:
        _only_sse(monkeypatch)
        if mode == "direct":
            tool, _ = architect.build_architect_direct_tool(catalogs=catalogs)
        else:
            specialist = architect.build_vendor_subagents(catalogs=catalogs)[0]
            tool = next(t for t in specialist["tools"] if t.name == "execute_python_code")
    _discover_and_call(tool)
    assert len(bound_sse[0]) == 1


def test_sse_keyword_defaults_and_override_replacement(bound_sse, monkeypatch):
    _only_sse(monkeypatch)
    defaults = architect.keyword_defaults_payload()["vendors"]
    assert defaults[0]["id"] == "cisco_sse"
    assert "cisco sse" in defaults[0]["keywords"]
    monkeypatch.setattr(architect, "load_keyword_overrides", lambda: {"cisco_sse": ["private-cloud-access"]})
    assert architect.detect_vendor_ids("private-cloud-access", ["cisco_sse"]) == ["cisco_sse"]
    assert architect.detect_vendor_ids("cisco sse", ["cisco_sse"]) == []


def test_settings_rpc_uses_current_unsaved_config(bound_sse):
    from ccie_sidecar.server import handle_request
    result = handle_request({"id": "sse-test", "method": "cisco_sse.test_connection",
                             "params": {"config": {"deployment": "australia"}}})
    assert result == {"id": "sse-test", "type": "done", "result": {"ok": True, "message": "australia"}}
