"""Test-only model replacement for native change approval acceptance."""
from __future__ import annotations

import os
import sys
from pathlib import Path
from tempfile import TemporaryDirectory

# Python -I ignores PYTHONPATH; resolve only this repository's sidecar sources.
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "src"))

from langchain_core.language_models.chat_models import BaseChatModel
from langchain_core.messages import AIMessage, HumanMessage, ToolMessage
from langchain_core.outputs import ChatGeneration, ChatResult
from pydantic import Field


class NativeChangeModel(BaseChatModel):
    bound_tool_names: list[str] = Field(default_factory=list)

    @property
    def _llm_type(self):
        return "issue-23-native-acceptance"

    def bind_tools(self, tools, **kwargs):
        self.bound_tool_names = [tool.name for tool in tools]
        assert set(self.bound_tool_names) == {
            "search_custom_api_catalog", "read_custom_api", "propose_custom_api_change",
        }
        return self

    def _generate(self, messages, stop=None, run_manager=None, **kwargs):
        results = [message for message in messages if isinstance(message, ToolMessage)
                   and message.name == "propose_custom_api_change"]
        if results:
            response = AIMessage(content=f"Native result: {results[-1].content}")
        else:
            original = next(message.content for message in reversed(messages) if isinstance(message, HumanMessage))
            response = AIMessage(content="", tool_calls=[{
                "id": "issue-23-create", "name": "propose_custom_api_change",
                "args": {"operation_id": "create", "arguments": {"body": {"name": original}}},
            }])
        return ChatResult(generations=[ChatGeneration(message=response)])


def main() -> None:
    # Keep real startup hooks without reading the operator's credentials/session.
    with TemporaryDirectory(prefix="issue-23-sidecar-") as home:
        for name in ("HOME", "APPDATA", "XDG_CONFIG_HOME"):
            os.environ[name] = home
        os.environ["LANGCHAIN_TRACING_V2"] = "false"
        os.environ["LANGSMITH_TRACING"] = "false"

        from ccie_sidecar import agent
        from ccie_sidecar.providers import langchain_factory

        agent.get_saved_config = lambda: {}
        langchain_factory.build_chat_model = lambda config: NativeChangeModel()

        from ccie_sidecar.server import run_loop

        run_loop()


if __name__ == "__main__":
    main()
