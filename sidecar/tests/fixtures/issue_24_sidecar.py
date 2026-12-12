"""Actual sidecar/root graph with only the external model/config replaced.

Modes: 'issue24 parallel reads', 'issue24 parallel changes', 'issue24 mixed';
'issue24 builtin mixed' requires --grafana-origin and one eligible custom read.
Targets come from the real catalog; modes require at least three model steps.
No builtin/runtime/transport patches.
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


class StructuredRootModel(BaseChatModel):
    bound_tool_names: list[str] = Field(default_factory=list)

    @property
    def _llm_type(self):
        return "issue-24-native-acceptance"

    def bind_tools(self, tools, **kwargs):
        self.bound_tool_names = [tool.name for tool in tools]
        assert {"search_custom_api_catalog", "read_custom_api"} <= set(self.bound_tool_names)
        assert not {"execute_python_code", "task", "read_file", "shell", "mcp_call"} & set(self.bound_tool_names)
        return self

    def _generate(self, messages, stop=None, run_manager=None, **kwargs):
        original = next(message.content for message in reversed(messages) if isinstance(message, HumanMessage))
        if original.startswith("issue24 stop builtin"):
            assert "grafana_api_call" in self.bound_tool_names, "use --grafana-origin for stop builtin mode"
            receipts = [message for message in messages if isinstance(message, ToolMessage) and message.name == "grafana_api_call"]
            response = AIMessage(content="Stop fixture completed second builtin") if len(receipts) >= 2 else AIMessage(
                content="", tool_calls=[{"id": f"issue-24-stop-{len(receipts)}", "name": "grafana_api_call",
                                         "args": {"method": "GET", "path": "/api/health"}}],
            )
            return ChatResult(generations=[ChatGeneration(message=response)])
        results = [message for message in messages if isinstance(message, ToolMessage)
                   and message.name in {"read_custom_api", "propose_custom_api_change", "grafana_api_call"}]
        catalogs = [message for message in messages if isinstance(message, ToolMessage)
                    and message.name == "search_custom_api_catalog"]
        if results:
            assert len(results) == 2, "fixture requires both structured results"
            response = AIMessage(content="Native results: " + json.dumps([json.loads(m.content) for m in results]))
        elif not catalogs:
            response = AIMessage(content="", tool_calls=[{
                "id": "issue-24-catalog", "name": "search_custom_api_catalog", "args": {"query": ""},
            }])
        else:
            original = next(message.content for message in reversed(messages) if isinstance(message, HumanMessage))
            grouped = {}
            for operation in json.loads(catalogs[-1].content)["operations"]:
                grouped.setdefault(operation["integration_id"], []).append(operation)
            builtin_mixed = original.startswith("issue24 builtin mixed")
            if builtin_mixed:
                targets = [(target_id, operations) for target_id, operations in grouped.items()
                           if any(op["read_only"] and op["executable"] for op in operations)][:1]
                assert targets, "fixture needs an eligible opted-in custom read"
                assert "grafana_api_call" in self.bound_tool_names, "use --grafana-origin for builtin mixed mode"
            else:
                assert len(grouped) >= 2, "fixture needs two opted-in custom integrations"
                targets = list(grouped.items())[:2]
            calls = []
            for index, (integration_id, operations) in enumerate(targets):
                change = original.startswith("issue24 parallel changes") or (original.startswith("issue24 mixed") and index == 1)
                eligible = [op for op in operations if op["can_change"]] if change else [
                    op for op in operations if op["read_only"] and op["executable"]
                ]
                assert eligible, "fixture mode has no eligible catalog operation"
                name = "propose_custom_api_change" if change else "read_custom_api"
                assert name in self.bound_tool_names
                calls.append({"id": f"issue-24-target-{index}", "name": name, "args": {
                    "integration_id": integration_id, "operation_id": eligible[0]["id"],
                    "arguments": {"body": {"name": original}} if change else {},
                }})
            if builtin_mixed:
                calls.append({"id": "issue-24-grafana", "name": "grafana_api_call",
                              "args": {"method": "GET", "path": "/api/health"}})
            response = AIMessage(content="", tool_calls=calls)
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
    with TemporaryDirectory(prefix="issue-24-sidecar-") as home:
        for name in ("HOME", "APPDATA", "XDG_CONFIG_HOME"):
            os.environ[name] = home
        # Builtin config loaders fall back to environment even with an empty DB.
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
        langchain_factory.build_chat_model = lambda config: StructuredRootModel()

        from ccie_sidecar.server import run_loop

        run_loop()


if __name__ == "__main__":
    main()
