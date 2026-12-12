"""Test-only model replacement for native → NDJSON → real graph acceptance."""
from __future__ import annotations

import os
import sys
from pathlib import Path
from tempfile import TemporaryDirectory

# Python -I ignores PYTHONPATH and does not add this script's source tree.
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "src"))

from langchain_core.language_models.chat_models import BaseChatModel
from langchain_core.messages import AIMessage, ToolMessage
from langchain_core.outputs import ChatGeneration, ChatResult
from pydantic import Field


class NativeReadModel(BaseChatModel):
    bound_tool_names: list[str] = Field(default_factory=list)

    @property
    def _llm_type(self):
        return "issue-22-native-acceptance"

    def bind_tools(self, tools, **kwargs):
        self.bound_tool_names = [tool.name for tool in tools]
        assert set(self.bound_tool_names) == {"search_custom_api_catalog", "read_custom_api"}
        return self

    def _generate(self, messages, stop=None, run_manager=None, **kwargs):
        reads = [message for message in messages
                 if isinstance(message, ToolMessage) and message.name == "read_custom_api"]
        if reads:
            response = AIMessage(content=f"Native result: {reads[-1].content}")
        else:
            response = AIMessage(content="", tool_calls=[{
                "id": "issue-22-list", "name": "read_custom_api",
                "args": {"operation_id": "list", "arguments": {}},
            }])
        return ChatResult(generations=[ChatGeneration(message=response)])


def main() -> None:
    # Keep real startup hooks, but never open the operator's config/session DB.
    with TemporaryDirectory(prefix="issue-22-sidecar-") as home:
        for name in ("HOME", "APPDATA", "XDG_CONFIG_HOME"):
            os.environ[name] = home
        os.environ["LANGCHAIN_TRACING_V2"] = "false"
        os.environ["LANGSMITH_TRACING"] = "false"

        from ccie_sidecar import agent
        from ccie_sidecar.providers import langchain_factory

        agent.get_saved_config = lambda: {}
        langchain_factory.build_chat_model = lambda config: NativeReadModel()

        from ccie_sidecar.server import run_loop

        run_loop()


if __name__ == "__main__":
    main()
