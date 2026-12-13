"""Builder RPC tracer: real server, deterministic configured-model boundary only."""
from __future__ import annotations

import argparse
import json
import os
import re
import sys
import time
from pathlib import Path
from tempfile import TemporaryDirectory

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "src"))

from langchain_core.language_models.chat_models import BaseChatModel
from langchain_core.messages import AIMessage
from langchain_core.outputs import ChatGeneration, ChatResult
from pydantic import Field


class BuilderModel(BaseChatModel):
    observation_file: str | None = Field(default=None, exclude=True)

    @property
    def _llm_type(self):
        return "issue-27-configured-builder-tracer"

    def bind_tools(self, tools, **kwargs):
        raise AssertionError("Builder metadata generation must not bind executable tools")

    def _generate(self, messages, stop=None, run_manager=None, **kwargs):
        text = "\n".join(message.text for message in messages)
        sys.stderr.write("ISSUE27_MODEL_CALLED\n")
        sys.stderr.flush()
        try:
            current_message = json.loads(messages[-1].text)["message"]
        except (ValueError, KeyError, TypeError):
            current_message = messages[-1].text
        source_only = current_message == (
            "Create an agent for all documented REST operations in the supplied specifications; ask for missing details."
        )
        if self.observation_file:
            match = re.search(r"__[a-z_]+builder__", current_message)
            mode = "__source_only_builder__" if source_only else match[0] if match else "happy"
            with open(self.observation_file, "a", encoding="utf-8") as receipt:
                receipt.write(json.dumps({"mode": mode, "pid": os.getpid()}) + "\n")
        if "__late_builder__" in current_message:
            time.sleep(1)  # External-provider latency for native snapshot/CAS tests.
        assert "native-authority-only.invalid" not in text
        assert "native-only-secret-reference" not in text
        assert "Never ask for service credentials in chat" in messages[0].text
        if "__slow_builder__" in current_message:
            sys.stderr.write("ISSUE27_SLOW_ENTERED\n")
            sys.stderr.flush()
            time.sleep(30)  # External-provider latency; native cancellation must kill the private process.
        if "__fail_builder__" in current_message:
            raise RuntimeError("synthetic-provider-secret-detail")
        if not current_message.startswith("__") and not source_only:
            for expected in (
                "Focus on tenant-scoped inventory", "Earlier context: use blue-team tenant",
                "Canonical source Inventory", "Current draft label", "query:tenant", "query:include_inactive",
                "admin_reset", "enum", "default",
            ):
                assert expected in text, f"Builder model did not receive expected context: {expected}"
            assert re.search(r"\b[0-9a-f]{64}\b", text), "native catalog digest missing"
        metadata = {
            "name": "Tenant Inventory",
            "description": "Inventory for an explicitly selected tenant.",
            "instructions": "Discover from the complete native catalog. Read tenant inventory; keep administrative operations behind native approval.",
            "fields": [
                {"source_id": "query:tenant", "label": "Tenant", "type": "string", "required": True, "secret": False},
                {"source_id": "query:include_inactive", "label": "Include inactive", "type": "boolean", "required": False, "secret": False},
            ],
            "questions": ["Which tenant should be selected?"],
        }
        if "__questions_builder__" in current_message or source_only:
            metadata.update({
                "name": "Integration Draft", "description": "Clarification needed before configuring a service.",
                "instructions": "No execution is available until a structured catalog is supplied and native review completes.",
                "fields": [], "questions": [
                    "Which service and documented destination should this integration use?",
                    "Please supply the structured API specification.",
                ],
            })
        if "__clear_questions_builder__" in current_message:
            previous = json.loads(messages[-1].text)["current_metadata"]
            assert previous["questions"] == [
                "Which service and documented destination should this integration use?",
                "Please supply the structured API specification.",
            ]
            metadata.update({key: previous[key] for key in ("name", "description", "instructions")})
            metadata.update({"fields": [], "questions": []})
        if "__followup_builder__" in current_message:
            assert "Focus on tenant-scoped inventory" in text and "Tenant Inventory" in text
            metadata["description"] = "Follow-up tenant inventory metadata."
            metadata["questions"] = []
        if "__invalid_builder__" in current_message:
            metadata["fields"][0]["source_id"] = "not-a-canonical-source"
        boundary = re.search(r"__bounds_builder__:(name|description|instructions|label|question):(ascii|utf8|spaces):(\d+)", current_message)
        if boundary:
            field, encoding, count = boundary.groups()
            schema = json.loads(messages[0].text.split("JSON schema:\n", 1)[1])
            if field == "label":
                reference = schema["properties"]["fields"]["items"]["$ref"].rsplit("/", 1)[1]
                advertised = schema["$defs"][reference]["properties"]["label"]
            elif field == "question":
                advertised = schema["properties"]["questions"]["items"]
            else:
                advertised = schema["properties"][field]
            assert advertised["maxLength"] == {"name": 120, "description": 16384, "instructions": 16384,
                                                "label": 256, "question": 2048}[field]
            assert "UTF-8" in advertised["description"]
            value = {"ascii": "N", "utf8": "é", "spaces": " "}[encoding] * int(count)
            if field == "label":
                metadata["fields"][0]["label"] = value
            elif field == "question":
                metadata["questions"] = [value]
            else:
                metadata[field] = value
        match = re.search(r"__forge_builder__:(\w+)", current_message)
        if match:
            kind = match[1]
            if kind in {"auth", "operations", "origins", "read_only", "approved", "values", "defaults"}:
                metadata[kind] = {"forged": True}
            elif kind in {"default", "value", "binding"}:
                metadata["fields"][0][kind] = "must-not-be-applied"
            elif kind == "duplicate":
                metadata["fields"].append(dict(metadata["fields"][0]))
            elif kind == "type":
                metadata["fields"][0]["type"] = "boolean"
            elif kind in {"required", "secret"}:
                metadata["fields"][0][kind] = not metadata["fields"][0][kind]
            elif kind == "oversized":
                metadata["description"] = "x" * 70000
            elif kind == "unicode_oversized":
                metadata["description"] = "é" * 8192
                metadata["instructions"] = "é" * 8192
            elif kind == "malformed":
                return ChatResult(generations=[ChatGeneration(message=AIMessage(content="not JSON"))])
            elif kind == "tool_call":
                return ChatResult(generations=[ChatGeneration(message=AIMessage(content="", tool_calls=[{
                    "id": "forged", "name": "execute_python_code", "args": {},
                }]))])
            else:
                raise AssertionError("unknown fixture forgery mode")
        return ChatResult(generations=[ChatGeneration(message=AIMessage(content=json.dumps(metadata, ensure_ascii=False)))])


def deny_network(event, args):
    if event == "socket.connect":
        raise AssertionError("Builder tracer attempted product/provider HTTP outside the deterministic model")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--builder-observation-file")
    args, _ = parser.parse_known_args()
    with TemporaryDirectory(prefix="issue-27-sidecar-") as home:
        for name in ("HOME", "APPDATA", "XDG_CONFIG_HOME"):
            os.environ[name] = home
        prefixes = ("ACI_", "CML_", "ISE_", "FMC_", "CATALYST_CENTER_", "SPLUNK_", "STEALTHWATCH_",
                    "THOUSANDEYES_", "MERAKI_", "MIST_", "GRAFANA_", "PROMETHEUS_", "NETBOX_",
                    "SECURE_ENDPOINT_", "CISCO_XDR_", "CISCO_SSE_", "ZABBIX_", "SKETCHFAB_")
        for name in list(os.environ):
            if name.startswith(prefixes):
                del os.environ[name]
        os.environ["LANGCHAIN_TRACING_V2"] = "false"
        os.environ["LANGSMITH_TRACING"] = "false"
        sys.addaudithook(deny_network)

        from ccie_sidecar import agent
        from ccie_sidecar.providers import langchain_factory

        configured = {"provider": "ollama", "model": "issue27-configured-fixture"}
        if "--fixture-config-error" in sys.argv[1:]:
            import sqlite3

            directory = (Path(home) / "ccie-terminal" if os.name == "nt" else
                         Path(home) / "Library" / "Application Support" / "ccie-terminal" if sys.platform == "darwin" else
                         Path(home) / ".config" / "ccie-terminal")
            directory.mkdir(parents=True, exist_ok=True)
            sqlite3.connect(directory / "sessions.db").close()  # Synthetic missing ai_config table.
        else:
            agent.get_saved_config = lambda: dict(configured)

        def configured_model(config):
            assert config == configured, "Builder must reuse saved provider/model configuration"
            sys.stderr.write("ISSUE27_PROVIDER_FACTORY_CALLED\n")
            sys.stderr.flush()
            return BuilderModel(observation_file=args.builder_observation_file)

        langchain_factory.build_chat_model = configured_model

        from ccie_sidecar.server import run_loop

        run_loop()
        if "--custom-integration-builder-job" in sys.argv[1:]:
            dirty = any(Path(home).rglob("vendor_keyword_defaults.json"))
            sys.stderr.write("ISSUE27_JOB_STARTUP_DIRTY\n" if dirty else "ISSUE27_JOB_STARTUP_CLEAN\n")
            sys.stderr.flush()


if __name__ == "__main__":
    main()
