"""Real native-broker graph fixture; only provider/config are replaced, never transport."""
from __future__ import annotations

import json
import os
import sys
from pathlib import Path
from tempfile import TemporaryDirectory

# Deliberately import this worktree's source, not an editable install in the shared venv.
SOURCE_ROOT = Path(__file__).resolve().parents[2] / "src"
sys.path.insert(0, str(SOURCE_ROOT))
from ccie_sidecar.agents import custom_integrations_runtime as native_catalog_runtime
assert Path(native_catalog_runtime.__file__).resolve() == SOURCE_ROOT / "ccie_sidecar/agents/custom_integrations_runtime.py", "Fixture imported a different checkout's runtime"

from langchain_core.language_models.chat_models import BaseChatModel
from langchain_core.messages import AIMessage, HumanMessage, ToolMessage
from langchain_core.outputs import ChatGeneration, ChatResult
from pydantic import Field


class PayloadModel(BaseChatModel):
    root: bool = False
    names: list[str] = Field(default_factory=list)

    @property
    def _llm_type(self):
        return "issue-32-native-payload-acceptance"

    def bind_tools(self, tools, **kwargs):
        schemas = {item.name: item.tool_call_schema.model_json_schema() for item in tools}
        self.names = list(schemas)
        self.root = "integration_id" in schemas["read_custom_api"]["properties"]
        assert not {"execute_python_code", "read_file", "shell", "mcp_call"} & set(self.names)
        return self

    def _generate(self, messages, stop=None, run_manager=None, **kwargs):
        original = next(m.content for m in reversed(messages) if isinstance(m, HumanMessage))
        results = [m for m in messages if isinstance(m, ToolMessage)]
        completed = [m for m in results if m.name in {"propose_custom_api_change", "delegate_custom_api"}]
        catalogs = [m for m in results if m.name == "search_custom_api_catalog"]
        if completed:
            response = AIMessage(content="NATIVE_RESULT:" + str(completed[-1].content))
        elif not catalogs:
            response = AIMessage(content="", tool_calls=[{"id": "catalog", "name": "search_custom_api_catalog", "args": {}}])
        else:
            page = json.loads(catalogs[-1].content)
            operations = [op for op in page["operations"] if op["id"] == "upload"]
            assert len(operations) == 1 and operations[0]["can_change"] and not operations[0]["executable"]
            if self.root and "delegated" in original:
                response = AIMessage(content="", tool_calls=[{"id": "delegate", "name": "delegate_custom_api", "args": {
                    "integration_id": operations[0]["integration_id"], "message": "upload selected native attachment"}}])
            else:
                files = page["files"]
                assert len(files) == 1 and set(files[0]) <= {"id", "filename", "sha256", "size", "expires_at_ms", "integration_id"}
                arguments = {"content_type": "multipart/form-data", "body": {"attachment": {"file_handle": files[0]["id"]}, "note": "review this"}}
                args = {"operation_id": "upload", "arguments": arguments}
                if self.root:
                    args["integration_id"] = operations[0]["integration_id"]
                response = AIMessage(content="", tool_calls=[{"id": "upload", "name": "propose_custom_api_change", "args": args}])
        return ChatResult(generations=[ChatGeneration(message=response)])


def main():
    with TemporaryDirectory(prefix="issue-32-sidecar-") as home:
        for name in ("HOME", "APPDATA", "XDG_CONFIG_HOME"):
            os.environ[name] = home
        for name in list(os.environ):
            if any(part in name for part in ("API_KEY", "TOKEN", "PASSWORD", "SECRET")):
                del os.environ[name]
        os.environ["LANGCHAIN_TRACING_V2"] = "false"
        os.environ["LANGSMITH_TRACING"] = "false"
        from ccie_sidecar import agent
        from ccie_sidecar.providers import langchain_factory
        agent.get_saved_config = lambda: {}
        langchain_factory.build_chat_model = lambda config: PayloadModel()
        from ccie_sidecar.server import run_loop
        run_loop()


if __name__ == "__main__":
    main()
