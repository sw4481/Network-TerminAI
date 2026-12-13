"""Native Builder auth-metadata tracer; replaces only the configured model boundary."""
from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import sys
from tempfile import TemporaryDirectory

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "src"))
from langchain_core.language_models.chat_models import BaseChatModel
from langchain_core.messages import AIMessage
from langchain_core.outputs import ChatGeneration, ChatResult
from pydantic import Field


class Model(BaseChatModel):
    observation: str = Field(exclude=True)

    @property
    def _llm_type(self):
        return "issue28-native-auth-tracer"

    def bind_tools(self, *_args, **_kwargs):
        raise AssertionError("Builder metadata generation cannot bind execution tools")

    def _generate(self, messages, **_kwargs):
        payload = json.loads(messages[-1].text)
        text = json.dumps(payload)
        assert "doc-owned-auth-default" not in text
        assert "native-owned-key" not in text
        assert "native-owned-password" not in text
        with open(self.observation, "a", encoding="utf-8") as output:
            output.write(json.dumps({"mode": "auth-metadata", "pid": os.getpid(),
                                     "catalog_metadata": payload["catalog_metadata"],
                                     "current_metadata": payload["current_metadata"]}) + "\n")
        metadata = payload["catalog_metadata"]
        return ChatResult(generations=[ChatGeneration(message=AIMessage(content=json.dumps({
            "name": metadata["name"], "description": metadata.get("description") or "Native auth metadata fixture",
            "instructions": "Use the complete native catalog and exact user approvals.",
            "fields": [], "questions": [],
        })))])


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--observation", required=True)
    args, _ = parser.parse_known_args()
    with TemporaryDirectory(prefix="issue28-auth-") as home:
        for key in ("HOME", "APPDATA", "XDG_CONFIG_HOME"):
            os.environ[key] = home
        prefixes = ("ACI_", "CML_", "ISE_", "FMC_", "CATALYST_CENTER_", "SPLUNK_", "STEALTHWATCH_", "THOUSANDEYES_", "MERAKI_", "MIST_", "GRAFANA_", "PROMETHEUS_", "NETBOX_", "SECURE_ENDPOINT_", "CISCO_XDR_", "CISCO_SSE_", "ZABBIX_", "SKETCHFAB_")
        for key in list(os.environ):
            if key.startswith(prefixes):
                del os.environ[key]
        os.environ["LANGCHAIN_TRACING_V2"] = "false"
        os.environ["LANGSMITH_TRACING"] = "false"
        def no_network(event, _args):
            if event == "socket.connect":
                raise AssertionError("Auth Builder tracer cannot make HTTP connections")
        sys.addaudithook(no_network)
        from ccie_sidecar import agent
        from ccie_sidecar.providers import langchain_factory
        config = {"provider": "ollama", "model": "issue28-synthetic"}
        agent.get_saved_config = lambda: dict(config)
        def configured_model(actual):
            assert actual == config
            return Model(observation=args.observation)
        langchain_factory.build_chat_model = configured_model
        from ccie_sidecar.server import run_loop
        run_loop()


if __name__ == "__main__":
    main()
