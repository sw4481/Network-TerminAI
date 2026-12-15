"""Discovery decisions cross the real dispatcher and configured-model boundary only."""
import json

import pytest
from langchain_core.messages import AIMessage

from ccie_sidecar.server import handle_request


def request():
    return {"current_page": {"source_id": "discovery-1", "source_uri": "https://docs.example.org/start",
                             "hash": "a" * 64, "visible_text": "API reference", "truncated": False,
                             "evidence_kind": "navigation_only"},
            "links": [{"link_id": "link-1", "label": "API reference", "url": "https://docs.example.org/api"}],
            "visited_source_ids": ["discovery-1"]}


@pytest.mark.parametrize("decision,accepted", [
    ({"action": "follow", "link_id": "link-1"}, True),
    ({"action": "stop", "questions": []}, True),
    ({"action": "follow", "link_id": "unknown"}, False),
    ({"action": "follow", "link_id": "link-1", "url": "https://forged.example.org"}, False),
    ({"action": "stop", "questions": [], "link_id": "link-1"}, False),
    ({"action": "stop", "questions": ["What is your password?"]}, False),
])
def test_discovery_dispatcher_admits_only_exact_known_link_decisions(monkeypatch, decision, accepted):
    from ccie_sidecar import agent
    from ccie_sidecar.providers import langchain_factory
    config = {"provider": "ollama", "model": "synthetic-discovery"}
    monkeypatch.setattr(agent, "get_saved_config", lambda: config)
    seen = []

    class Model:
        def invoke(self, messages):
            seen.append(messages)
            assert len(messages) == 2
            assert json.loads(messages[-1].text) == request()
            assert "untrusted" in messages[0].text
            return AIMessage(content=json.dumps(decision))

    def factory(saved):
        assert saved == config
        return Model()

    monkeypatch.setattr(langchain_factory, "build_chat_model", factory)
    result = handle_request({"id": "1", "method": "agent.custom_integration_discovery_step", "params": request()})
    assert result["type"] == ("done" if accepted else "error")
    assert len(seen) == 1
    if accepted:
        assert result["result"] == decision


@pytest.mark.parametrize("invalid", ["history", "connection_endpoint", "current_definition", "credentials",
                                     "utf8_text", "too_many_links", "too_many_visited", "duplicate_link_id"])
def test_discovery_never_forwards_unbounded_or_private_context(monkeypatch, invalid):
    from ccie_sidecar import agent
    monkeypatch.setattr(agent, "get_saved_config", lambda: pytest.fail("invalid context reached configuration"))
    context = request()
    if invalid == "history":
        context["history"] = [{"role": "user", "content": "private history"}]
    elif invalid == "connection_endpoint":
        context["connection_endpoint"] = "PRIVATE_CONNECTION_ONLY"
    elif invalid == "current_definition":
        context["current_page"]["current_definition"] = {}
    elif invalid == "credentials":
        context["links"][0]["credentials"] = {}
    elif invalid == "utf8_text":
        context["current_page"]["visible_text"] = "é" * 8193
    elif invalid == "too_many_links":
        context["links"] *= 65
    elif invalid == "too_many_visited":
        context["visited_source_ids"] *= 25
    elif invalid == "duplicate_link_id":
        context["links"] *= 2
    result = handle_request({"id": "1", "method": "agent.custom_integration_discovery_step", "params": context})
    assert result["type"] == "error"
