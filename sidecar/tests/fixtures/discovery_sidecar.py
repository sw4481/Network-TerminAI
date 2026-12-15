"""Real private RPC loop; replaces only the configured external model."""
from __future__ import annotations

import argparse
import json
import os
import sys
import time
from pathlib import Path
from tempfile import TemporaryDirectory

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "src"))

from langchain_core.language_models.chat_models import BaseChatModel
from langchain_core.messages import AIMessage
from langchain_core.outputs import ChatGeneration, ChatResult
from pydantic import Field


class DiscoveryModel(BaseChatModel):
    observation_file: str = Field(exclude=True)

    @property
    def _llm_type(self):
        return "configured-discovery-fixture"

    def bind_tools(self, tools, **kwargs):
        raise AssertionError("Discovery must remain tool-free")

    def _generate(self, messages, stop=None, run_manager=None, **kwargs):
        context = json.loads(messages[-1].text)
        if "catalog_metadata" in context:
            with open(self.observation_file, "a", encoding="utf-8") as receipt:
                receipt.write(json.dumps({"pid": os.getpid(), "method": "agent.custom_integration_builder_turn",
                                          "context": context}) + "\n")
            if "__late_metadata__" in context["message"]:
                time.sleep(1)
            return ChatResult(generations=[ChatGeneration(message=AIMessage(content=json.dumps({
                "name": context["catalog_metadata"]["name"], "description": "Complete discovered fixture catalog",
                "instructions": "Keep the full catalog; require explicit native review and approval for changes.",
                "fields": [], "questions": [],
            })))])
        assert set(context) == {"current_page", "links", "visited_source_ids"}
        page = context["current_page"]
        assert page["evidence_kind"] == "navigation_only"
        assert len(page["visible_text"].encode()) <= 16384
        assert len(context["links"]) <= 64
        assert len(messages) == 2
        assert "untrusted" in messages[0].text
        uri = page["source_uri"]
        links = [link for link in context["links"] if link["url"].rstrip("/") != uri.rstrip("/")]
        selected = next((link for link in links if "reference" in link["label"].casefold()
                         and any(word in link["label"].casefold() for word in ("api", "endpoint"))), None)
        selected = selected or next((link for link in links if "download" in link["label"].casefold()
                                     and "openapi" in link["label"].casefold()), None)
        decision = ({"action": "follow", "link_id": selected["link_id"]} if selected else
                    {"action": "stop", "questions": ["Please supply the complete public OpenAPI specification."]})
        if "/invalid-id" in uri:
            decision = {"action": "follow", "link_id": "not-native-issued"}
        if "/extra-field" in uri:
            decision["url"] = "https://other.public.example.org/forged"
        with open(self.observation_file, "a", encoding="utf-8") as receipt:
            receipt.write(json.dumps({"context": context, "decision": decision, "pid": os.getpid(),
                                      "method": "agent.custom_integration_discovery_step"}) + "\n")
        if "/slow" in uri:
            time.sleep(30)
        if "/late" in uri:
            time.sleep(1)
        return ChatResult(generations=[ChatGeneration(message=AIMessage(content=json.dumps(decision)))])


def deny_network(event, args):
    if event == "socket.connect":
        raise AssertionError("Private discovery process attempted network access")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--builder-observation-file", required=True)
    args, _ = parser.parse_known_args()
    with TemporaryDirectory(prefix="discovery-sidecar-") as home:
        for name in ("HOME", "APPDATA", "XDG_CONFIG_HOME"):
            os.environ[name] = home
        for name in list(os.environ):
            if any(word in name for word in ("TOKEN", "API_KEY", "PASSWORD", "SECRET")):
                del os.environ[name]
        os.environ["LANGCHAIN_TRACING_V2"] = "false"
        os.environ["LANGSMITH_TRACING"] = "false"
        sys.addaudithook(deny_network)
        from ccie_sidecar import agent
        from ccie_sidecar.providers import langchain_factory
        configured = {"provider": "ollama", "model": "discovery-configured-fixture"}
        agent.get_saved_config = lambda: dict(configured)

        def configured_model(config):
            assert config == configured
            return DiscoveryModel(observation_file=args.builder_observation_file)

        langchain_factory.build_chat_model = configured_model
        from ccie_sidecar.server import run_loop
        run_loop()


if __name__ == "__main__":
    main()
