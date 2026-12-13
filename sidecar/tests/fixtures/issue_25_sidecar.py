"""Real delegated-root sidecar; only external model/config are deterministic.

Modes: issue25 parallel reads, issue25 parallel changes, issue25 same integration
(append 'changes' for writes), issue25 builtin mixed (--grafana-origin required).
Parallel modes need nine model steps; builtin mixed needs six. Child proposal
body.name equals its delegated message: 'CHANGE <original> child-<index>'.
"""
from __future__ import annotations

import argparse
import ipaddress
import json
import os
import sys
from pathlib import Path
from tempfile import TemporaryDirectory
from urllib.parse import urlsplit

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "src"))

from langchain_core.language_models.chat_models import BaseChatModel
from langchain_core.messages import AIMessage, HumanMessage, ToolMessage
from langchain_core.outputs import ChatGeneration, ChatResult
from pydantic import Field


class DelegatedRootModel(BaseChatModel):
    names: list[str] = Field(default_factory=list)
    root: bool = False

    @property
    def _llm_type(self):
        return "issue-25-native-acceptance"

    def bind_tools(self, tools, **kwargs):
        schemas = {item.name: item.tool_call_schema.model_json_schema() for item in tools}
        self.names = list(schemas)
        self.root = "integration_id" in schemas["read_custom_api"]["properties"]
        if self.root:
            assert "delegate_custom_api" in self.names
            assert not {"execute_python_code", "task", "read_file", "shell", "mcp_call"} & set(self.names)
        else:
            assert set(self.names) <= {"search_custom_api_catalog", "read_custom_api", "propose_custom_api_change"}
        return self

    def _generate(self, messages, stop=None, run_manager=None, **kwargs):
        original = next(m.content for m in reversed(messages) if isinstance(m, HumanMessage))
        results = [m for m in messages if isinstance(m, ToolMessage)]
        catalogs = [m for m in results if m.name == "search_custom_api_catalog"]
        if self.root:
            completed = [m for m in results if m.name in {"delegate_custom_api", "grafana_api_call"}]
            if completed:
                assert len(completed) == 2
                data = []
                for message in completed:
                    text = message.content
                    if message.name == "delegate_custom_api":
                        assert text.startswith("CHILD_ONLY:")
                        text = text.removeprefix("CHILD_ONLY:")
                    data.append(json.loads(text))
                response = AIMessage(id="root-final", content="Native results: " + json.dumps(data))
            elif not catalogs:
                response = AIMessage(id="root-catalog", content="", tool_calls=[{
                    "id": "root-catalog-call", "name": "search_custom_api_catalog", "args": {"query": ""},
                }])
            else:
                ids = list(dict.fromkeys(op["integration_id"] for op in json.loads(catalogs[-1].content)["operations"]))
                assert ids
                builtin = original.startswith("issue25 builtin mixed")
                same = original.startswith("issue25 same integration")
                assert builtin or same or len(ids) >= 2
                targets = ids[:1] if builtin else [ids[0], ids[0] if same else ids[1]]
                change = "changes" in original
                calls = [{"id": f"delegate-{index}", "name": "delegate_custom_api", "args": {
                    "integration_id": target,
                    "message": ("CHANGE " if change else "READ ") + original + f" child-{index}",
                }} for index, target in enumerate(targets)]
                if builtin:
                    assert "grafana_api_call" in self.names
                    calls.append({"id": "root-grafana", "name": "grafana_api_call",
                                  "args": {"method": "GET", "path": "/api/health"}})
                response = AIMessage(id="root-delegate-plan", content="", tool_calls=calls)
        else:
            native = [m for m in results if m.name in {"read_custom_api", "propose_custom_api_change"}]
            if native:
                response = AIMessage(id="shared-child-final", content="CHILD_ONLY:" + native[-1].content)
            elif not catalogs:
                response = AIMessage(id="shared-child-catalog", content="", tool_calls=[{
                    "id": "shared-child-catalog-call", "name": "search_custom_api_catalog", "args": {"query": ""},
                }])
            else:
                operations = json.loads(catalogs[-1].content)["operations"]
                change = original.startswith("CHANGE")
                eligible = [op for op in operations if op["can_change"]] if change else [
                    op for op in operations if op["read_only"] and op["executable"]
                ]
                assert eligible
                response = AIMessage(id="shared-child-ai", content="", tool_calls=[{
                    "id": "shared-child-call", "name": "propose_custom_api_change" if change else "read_custom_api",
                    "args": {"operation_id": eligible[0]["id"],
                             "arguments": {"body": {"name": original}} if change else {}},
                }])
        return ChatResult(generations=[ChatGeneration(message=response)])


def loopback_origin(value: str) -> str:
    try:
        origin = urlsplit(value)
        if (origin.scheme != "http" or not ipaddress.ip_address(origin.hostname).is_loopback
                or origin.port is None or not 1 <= origin.port <= 65535
                or origin.username is not None or origin.password is not None
                or origin.path not in {"", "/"} or "?" in value or "#" in value
                or any(char.isspace() or ord(char) < 32 for char in value)):
            raise ValueError
    except (ValueError, TypeError):
        raise argparse.ArgumentTypeError("Expected a credential-free HTTP loopback IP origin with an explicit test port") from None
    return f"http://{origin.netloc}"


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--grafana-origin", type=loopback_origin)
    args = parser.parse_args()
    with TemporaryDirectory(prefix="issue-25-sidecar-") as home:
        for name in ("HOME", "APPDATA", "XDG_CONFIG_HOME"):
            os.environ[name] = home
        prefixes = ("ACI_", "CML_", "ISE_", "FMC_", "CATALYST_CENTER_", "SPLUNK_", "STEALTHWATCH_",
                    "THOUSANDEYES_", "MERAKI_", "MIST_", "GRAFANA_", "PROMETHEUS_", "NETBOX_",
                    "SECURE_ENDPOINT_", "CISCO_XDR_", "CISCO_SSE_", "ZABBIX_", "SKETCHFAB_")
        for name in list(os.environ):
            if name.startswith(prefixes):
                del os.environ[name]
        if args.grafana_origin:
            os.environ["GRAFANA_URL"] = args.grafana_origin
            os.environ["GRAFANA_TOKEN"] = "synthetic-only"
            os.environ["GRAFANA_VERIFY_SSL"] = "1"
        os.environ["LANGCHAIN_TRACING_V2"] = "false"
        os.environ["LANGSMITH_TRACING"] = "false"

        from ccie_sidecar import agent
        from ccie_sidecar.providers import langchain_factory

        agent.get_saved_config = lambda: {}
        langchain_factory.build_chat_model = lambda config: DelegatedRootModel()

        from ccie_sidecar.server import run_loop

        run_loop()


if __name__ == "__main__":
    main()
