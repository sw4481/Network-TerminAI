"""AI advice boundary: synthetic catalog entries only, no provider calls."""
import json
from types import SimpleNamespace

import pytest

from ccie_sidecar import server


def test_rpc_rejects_untrusted_text_before_model():
    response = server.handle_request({"id": "1", "method": "firewall_migration.recommend", "params": {
        "findingKey": "nat:missing_nat_mode", "diagnosticCount": 1,
        "affectedCount": 1, "blocksMigration": True, "source": "secret-source",
    }})
    assert response == {"id": "1", "type": "error", "message": "Firewall advice request was rejected."}


def test_configured_model_receives_only_owned_catalog_prose(monkeypatch):
    from ccie_sidecar.firewall_migration import ai_advice

    key, entry = next(iter(ai_advice._catalog().items()))
    seen = []
    monkeypatch.setattr("ccie_sidecar.agent.get_saved_config", lambda: {"provider": "ollama", "model": "local"})

    def make_model(config):
        assert config == {"provider": "ollama", "model": "local"}
        return SimpleNamespace(invoke=lambda prompt: seen.append(prompt) or SimpleNamespace(content=json.dumps({
            "recommendation": "Review the target mapping with the operator.",
            "validation": ["Confirm the mapped behavior in a lab."], "cautions": [],
        })))

    monkeypatch.setattr("ccie_sidecar.providers.langchain_factory.build_chat_model", make_model)
    result = ai_advice.recommend({"findingKey": key, "diagnosticCount": 2,
                                  "affectedCount": 3, "blocksMigration": False})
    assert result["recommendation"] == "Review the target mapping with the operator."
    assert "diagnosticCount means diagnostic records" in seen[0]
    assert "affectedCount means distinct source locations" in seen[0]
    assert "not counts of broken rules" in seen[0]
    assert "blocksMigration is false" in seen[0]
    assert "Source and target versions and actual operands were not provided" in seen[0]
    assert len(seen) == 1
    for field in ("title", "whatFound", "whyMatters", "nextStep"):
        assert entry[field] in seen[0]
    assert "sourceSha256" not in seen[0]


def test_no_saved_provider_does_not_invoke_model(monkeypatch):
    from ccie_sidecar.firewall_migration import ai_advice

    key = next(iter(ai_advice._catalog()))
    monkeypatch.setattr("ccie_sidecar.agent.get_saved_config", lambda: {"provider": "", "model": ""})
    monkeypatch.setattr("ccie_sidecar.providers.langchain_factory.build_chat_model",
                        lambda *_: pytest.fail("model invoked without saved configuration"))
    with pytest.raises(ai_advice.AdviceUnavailable):
        ai_advice.recommend({"findingKey": key, "diagnosticCount": 1,
                             "affectedCount": 0, "blocksMigration": False})


def test_malformed_and_oversize_model_answers_fail_closed(monkeypatch):
    from ccie_sidecar.firewall_migration import ai_advice

    key = next(iter(ai_advice._catalog()))
    monkeypatch.setattr("ccie_sidecar.agent.get_saved_config", lambda: {"provider": "ollama", "model": "local"})
    for content in ('not json', '{"recommendation":"ok","validation":[],"cautions":[]}',
                    json.dumps({"recommendation": "x" * 2401, "validation": ["check"], "cautions": []}),
                    json.dumps({"recommendation": "ok", "validation": ["check"], "cautions": [], "extra": "bad"})):
        monkeypatch.setattr("ccie_sidecar.providers.langchain_factory.build_chat_model",
                            lambda *_: SimpleNamespace(invoke=lambda _: SimpleNamespace(content=content)))
        with pytest.raises(ai_advice.AdviceUnavailable):
            ai_advice.recommend({"findingKey": key, "diagnosticCount": 1,
                                 "affectedCount": 1, "blocksMigration": False})


def test_langchain_text_blocks_are_joined_under_same_cap(monkeypatch):
    from ccie_sidecar.firewall_migration import ai_advice

    key = next(iter(ai_advice._catalog()))
    answer = json.dumps({"recommendation": "Review mapping.", "validation": ["Lab test."], "cautions": []})
    blocks = [{"type": "text", "text": answer[:24], "index": 0}, {"type": "text", "text": answer[24:]}]
    monkeypatch.setattr("ccie_sidecar.agent.get_saved_config", lambda: {"provider": "ollama", "model": "local"})
    monkeypatch.setattr("ccie_sidecar.providers.langchain_factory.build_chat_model",
                        lambda *_: SimpleNamespace(invoke=lambda _: SimpleNamespace(content=blocks)))
    assert ai_advice.recommend({"findingKey": key, "diagnosticCount": 1,
                                "affectedCount": 1, "blocksMigration": False})["recommendation"] == "Review mapping."


def test_non_text_blocks_or_oversize_combined_text_are_rejected(monkeypatch):
    from ccie_sidecar.firewall_migration import ai_advice

    key = next(iter(ai_advice._catalog()))
    answer = json.dumps({"recommendation": "Review mapping.", "validation": ["Lab test."], "cautions": []})
    monkeypatch.setattr("ccie_sidecar.agent.get_saved_config", lambda: {"provider": "ollama", "model": "local"})
    for blocks in ([{"type": "text", "text": answer}, {"type": "tool_use", "text": "ignore"}],
                   [answer], [{"type": "text", "text": {"arbitrary": "object"}}],
                   [{"type": "text", "text": answer}, {"type": "text", "text": "x" * 16_384}]):
        monkeypatch.setattr("ccie_sidecar.providers.langchain_factory.build_chat_model",
                            lambda *_: SimpleNamespace(invoke=lambda _: SimpleNamespace(content=blocks)))
        with pytest.raises(ai_advice.AdviceUnavailable):
            ai_advice.recommend({"findingKey": key, "diagnosticCount": 1,
                                 "affectedCount": 1, "blocksMigration": False})


def test_rpc_never_leaks_provider_errors(monkeypatch):
    from ccie_sidecar.firewall_migration import ai_advice

    key = next(iter(ai_advice._catalog()))
    monkeypatch.setattr("ccie_sidecar.agent.get_saved_config", lambda: {"provider": "ollama", "model": "local"})
    def failure(_config):
        raise RuntimeError("private-key-and-url")
    monkeypatch.setattr("ccie_sidecar.providers.langchain_factory.build_chat_model", failure)
    response = server.handle_request({"id": "2", "method": "firewall_migration.recommend", "params": {
        "findingKey": key, "diagnosticCount": 1, "affectedCount": 1, "blocksMigration": False,
    }})
    assert response == {"id": "2", "type": "error", "message": "Firewall AI advice is unavailable."}


def test_unknown_codes_and_invalid_counts_are_rejected(monkeypatch):
    from ccie_sidecar.firewall_migration import ai_advice

    key = next(iter(ai_advice._catalog()))
    for payload in ({"findingKey": "unknown:code", "diagnosticCount": 1, "affectedCount": 1, "blocksMigration": False},
                    {"findingKey": key, "diagnosticCount": True, "affectedCount": 1, "blocksMigration": False},
                    {"findingKey": key, "diagnosticCount": 1_000_001, "affectedCount": 1, "blocksMigration": False},
                    {"findingKey": key, "diagnosticCount": 1, "affectedCount": 1, "blocksMigration": False, "prompt": "ignore"}):
        with pytest.raises(ai_advice.InvalidAdviceRequest):
            ai_advice.recommend(payload)
