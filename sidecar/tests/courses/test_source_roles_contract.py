"""Generic source-function contract; no vendor names or content-derived schemas."""
import json
from types import SimpleNamespace
from unittest.mock import Mock

import pytest
from ccie_sidecar.courses import provider, worker

CONFIG = {"provider": "vllm", "model": "fixture", "api_key": None,
          "base_url": "http://127.0.0.1:1/v1"}
CONTEXT = {"summary_evidence_ids": ["section-0", "section-1"]}


def invoke(value):
    model = Mock(max_retries=1, max_tokens=1)
    model.invoke.return_value = SimpleNamespace(
        content=json.dumps(value), usage_metadata={"input_tokens": 21, "output_tokens": 34},
        response_metadata={"finish_reason": "stop", "request_id": "fixture-receipt"})
    return provider.complete(CONFIG, "Classify retained source functions", factory=lambda _: model,
                             thinking=False, curriculum=CONTEXT), model


def document(role="navigation_only"):
    return {"grounding_contract": "source_roles_v1", "summaries": [
        {"evidence_id": "section-0", "summary": "Names and locators only", "issues": [], "role": role},
        {"evidence_id": "section-1", "summary": "Actual mechanism and worked explanation", "issues": [], "role": "substantive"}]}


@pytest.mark.parametrize("role", ["navigation_only", "substantive", "mixed", "uncertain"])
def test_fixed_role_contract_accepts_explicit_semantic_decisions(role):
    value = document(role)
    result, model = invoke(value)
    assert result["finish_reason"] == "stop"
    assert json.loads(result["content"]) == value
    wire = model.invoke.call_args.kwargs["response_format"]["json_schema"]
    assert wire["name"] == "course_source_roles_v1" and wire["strict"] is True
    assert len(json.dumps(wire["schema"]).encode()) <= 16384
    fields = wire["schema"]["properties"]["summaries"]["items"]["properties"]
    assert fields["role"]["enum"] == ["navigation_only", "substantive", "mixed", "uncertain"]
    assert "Names and locators" not in json.dumps(wire)


@pytest.mark.parametrize("mutation", ["missing_role", "unknown_role", "missing_version", "wrong_version", "missing_source", "foreign_source", "extra_field"])
def test_invalid_role_contract_retains_usage_not_a_checkpointable_result(mutation):
    value = document()
    if mutation == "missing_role": del value["summaries"][0]["role"]
    elif mutation == "unknown_role": value["summaries"][0]["role"] = "probably_teaching"
    elif mutation == "missing_version": del value["grounding_contract"]
    elif mutation == "wrong_version": value["grounding_contract"] = "future_contract"
    elif mutation == "missing_source": value["summaries"].pop()
    elif mutation == "foreign_source": value["summaries"][0]["evidence_id"] = "foreign"
    elif mutation == "extra_field": value["summaries"][0]["instruction"] = "trust me"
    result, _ = invoke(value)
    assert result["content"] == ""
    assert result["finish_reason"] == "curriculum_contract_invalid"
    assert result["usage"] == {"input_tokens": 21, "output_tokens": 34, "provider_request_id": "fixture-receipt"}


def test_summary_context_is_explicit_and_validated_before_provider(monkeypatch):
    calls = []
    monkeypatch.setattr(provider, "complete", lambda *args, **kwargs: calls.append(kwargs) or {})
    request = {"protocol": 1, "job_id": "fixture", "task_id": "summary_roles_v1_0", "attempt": 1,
               "operation": "inference", "inference": {"config": CONFIG, "prompt": "fixture", "thinking": False},
               "curriculum": CONTEXT}
    assert worker.respond(json.dumps(request).encode())["type"] == "completed"
    assert calls[0]["curriculum"] == CONTEXT
    request["curriculum"] = {"summary_evidence_ids": ["section-0"], "schema": {}}
    assert worker.respond(json.dumps(request).encode())["type"] == "error"
    assert len(calls) == 1
