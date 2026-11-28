"""Bounded curriculum contract, synthetic replies and offline SDK transport only."""
import json
from types import SimpleNamespace
from unittest.mock import Mock

import pytest
from ccie_sidecar.courses import provider, worker

CONFIG = {"provider": "vllm", "model": "fixture", "api_key": None,
          "base_url": "http://127.0.0.1:1/v1"}
CONTEXT = {"evidence_ids": [f"section-{i}" for i in range(8)], "videos_enabled": False}


def document(videos=False):
    return {"coverage_contract": "source_anchors_v1",
            "lessons": [{"primary_evidence_id": CONTEXT["evidence_ids"][0],
                         "title": "Grounded lesson", "objectives": ["Explain"],
                         "prerequisites": [], "study_minutes": 5,
                         "video_rationale": "Demonstration" if videos else None,
                         "video_seconds": 30 if videos else None}],
            "coverage": {key: [0] for key in CONTEXT["evidence_ids"]}, "synopsis": "Summary"}


def invoke(content, *, context=None, reason="stop"):
    model = Mock(max_retries=1, max_tokens=1)
    model.invoke.return_value = SimpleNamespace(
        content=content, usage_metadata={"input_tokens": 21, "output_tokens": 34},
        response_metadata={"finish_reason": reason, "request_id": "receipt-1"})
    result = provider.complete(CONFIG, "fixture", factory=lambda _: model, thinking=False,
                               curriculum=CONTEXT if context is None else context)
    return result, model


def test_primary_anchors_cover_lesson_missing_from_matrix():
    value = document()
    value["lessons"] = [{**value["lessons"][0], "primary_evidence_id": key} for key in CONTEXT["evidence_ids"]]
    value["coverage"] = {key: [min(i, 6)] for i, key in enumerate(CONTEXT["evidence_ids"])}
    result, model = invoke(json.dumps(value))
    assert result["finish_reason"] == "stop"
    assert json.loads(result["content"]) == value
    wire = model.invoke.call_args.kwargs["response_format"]["json_schema"]
    assert wire["name"] == "course_curriculum_anchors_v1"
    schema = wire["schema"]
    assert "coverage_contract" in schema["required"]
    assert schema["properties"]["coverage_contract"] == {"type": "string", "const": "source_anchors_v1"}
    lesson_schema = schema["properties"]["lessons"]["items"]
    assert "primary_evidence_id" in lesson_schema["required"]
    assert lesson_schema["properties"]["primary_evidence_id"] == {"type": "string", "enum": CONTEXT["evidence_ids"]}


@pytest.mark.parametrize("mutation", ["missing_primary", "foreign_primary", "nonstring_primary", "missing_version", "wrong_version", "extra_lesson"])
def test_anchor_contract_invalid_preserves_accounting(mutation):
    value = document()
    if mutation == "missing_primary": del value["lessons"][0]["primary_evidence_id"]
    elif mutation == "foreign_primary": value["lessons"][0]["primary_evidence_id"] = "foreign"
    elif mutation == "nonstring_primary": value["lessons"][0]["primary_evidence_id"] = 0
    elif mutation == "missing_version":
        del value["coverage_contract"]
        del value["lessons"][0]["primary_evidence_id"]
    elif mutation == "wrong_version": value["coverage_contract"] = "source_anchors_v2"
    elif mutation == "extra_lesson": value["lessons"][0]["unexpected"] = True
    result, _ = invoke(json.dumps(value))
    assert result["content"] == ""
    assert result["finish_reason"] == "curriculum_contract_invalid"
    assert result["usage"] == {"input_tokens": 21, "output_tokens": 34, "provider_request_id": "receipt-1"}


@pytest.mark.parametrize("videos", [False, True])
def test_valid_contract_and_fixed_schema(videos):
    context = {**CONTEXT, "videos_enabled": videos}
    result, model = invoke(json.dumps(document(videos)), context=context)
    assert result["finish_reason"] == "stop"
    schema_format = model.invoke.call_args.kwargs["response_format"]
    assert schema_format["type"] == "json_schema"
    assert schema_format["json_schema"]["name"] == "course_curriculum_anchors_v1"
    assert schema_format["json_schema"]["strict"] is True
    schema = schema_format["json_schema"]["schema"]
    assert len(json.dumps(schema).encode()) <= 16384
    assert schema["properties"]["coverage"]["required"] == CONTEXT["evidence_ids"]
    assert "evidence_ids" not in schema["properties"]["lessons"]["items"]["properties"]
    assert model.invoke.call_args.kwargs["extra_body"] == {"chat_template_kwargs": {"thinking": False}}


@pytest.mark.parametrize("mutation", ["missing", "foreign", "empty", "duplicate", "string", "boolean", "index", "lessons", "legacy", "video", "extra", "synopsis"])
def test_invalid_schema_keeps_usage(mutation):
    value = document()
    if mutation == "missing": del value["coverage"]["section-7"]
    elif mutation == "foreign": value["coverage"]["foreign"] = [0]
    elif mutation in {"empty", "duplicate", "string", "boolean", "index"}:
        value["coverage"]["section-0"] = {"empty": [], "duplicate": [0, 0], "string": ["0"], "boolean": [True], "index": [16]}[mutation]
    elif mutation == "lessons": value["lessons"] *= 17
    elif mutation == "legacy":
        del value["coverage"]
        value["lessons"][0]["evidence_ids"] = CONTEXT["evidence_ids"][:5]
    elif mutation == "video": value["lessons"][0]["video_seconds"] = 10
    elif mutation == "extra": value["unexpected"] = True
    elif mutation == "synopsis": value["synopsis"] = "x" * 1001
    result, _ = invoke(json.dumps(value))
    assert result["content"] == ""
    assert result["finish_reason"] == "curriculum_contract_invalid"
    assert result["usage"] == {"input_tokens": 21, "output_tokens": 34, "provider_request_id": "receipt-1"}


@pytest.mark.parametrize("content", ['[]', '{"coverage":{},"coverage":{}}', 'not JSON', '{"x":NaN}'])
@pytest.mark.parametrize("reason", ["stop", "length", "error"])
def test_invalid_json_and_incomplete_finish(content, reason):
    result, _ = invoke(content, reason=reason)
    assert result["content"] == ""
    assert result["finish_reason"] == ("curriculum_contract_invalid" if reason == "stop" else reason)
    assert result["usage"]["output_tokens"] == 34


@pytest.mark.parametrize("context", [None, {}, {**CONTEXT, "schema": {}}, {**CONTEXT, "videos_enabled": 1},
    {**CONTEXT, "evidence_ids": []}, {**CONTEXT, "evidence_ids": ["a"] * 2},
    {**CONTEXT, "evidence_ids": ["a"] * 9}, {**CONTEXT, "evidence_ids": [""]},
    {**CONTEXT, "evidence_ids": ["x\n"]}, {**CONTEXT, "evidence_ids": ["é" * 129]},
    {**CONTEXT, "evidence_ids": [1]}, {**CONTEXT, "evidence_ids": ["\u007f"]},
    {"lesson_ids": []}, {"lesson_ids": ["a", "a"]}, {"lesson_ids": ["x" * 65]},
    {"lesson_ids": ["a"], **CONTEXT}, {"lesson_ids": ["a"], "schema": {}}])
def test_worker_rejects_context_before_provider(monkeypatch, context):
    complete = Mock(side_effect=AssertionError("must not dispatch"))
    monkeypatch.setattr(provider, "complete", complete)
    request = {"protocol": 1, "job_id": "job", "task_id": "task", "attempt": 1,
               "operation": "inference", "inference": {"config": CONFIG, "prompt": "fixture", "thinking": False},
               "curriculum": context}
    assert worker.respond(json.dumps(request).encode())["error"]["code"] == "protocol"
    complete.assert_not_called()


@pytest.mark.parametrize("context", [CONTEXT, {"lesson_ids": ["lesson-a", "lesson-b"]}])
def test_worker_passes_only_opted_in_context(monkeypatch, context):
    complete = Mock(return_value={"content": ""})
    monkeypatch.setattr(provider, "complete", complete)
    request = {"protocol": 1, "job_id": "job", "task_id": "task", "attempt": 1,
               "operation": "inference", "inference": {"config": CONFIG, "prompt": "fixture", "thinking": False},
               "curriculum": context}
    assert worker.respond(json.dumps(request).encode())["type"] == "completed"
    complete.assert_called_once_with(CONFIG, "fixture", thinking=False, curriculum=context)
    del request["curriculum"]
    worker.respond(json.dumps(request).encode())
    complete.assert_called_with(CONFIG, "fixture", thinking=False)


@pytest.mark.parametrize("thinking,provider_name", [(None, "vllm"), (True, "vllm"), (False, "openai")])
def test_provider_rejects_unsupported_context_before_factory(thinking, provider_name):
    factory = Mock()
    with pytest.raises(ValueError):
        provider.complete({**CONFIG, "provider": provider_name, "api_key": "synthetic"}, "fixture",
                          factory=factory, thinking=thinking, curriculum=CONTEXT)
    factory.assert_not_called()


def test_maximum_context_schema_bound_before_factory():
    # Escaped ASCII characters amplify the schema's repeated exact property names.
    context = {"evidence_ids": ["\"" * 255 + str(i) for i in range(8)], "videos_enabled": True}
    value = document(True)
    value["lessons"][0]["primary_evidence_id"] = context["evidence_ids"][0]
    value["coverage"] = {key: [0] for key in context["evidence_ids"]}
    result, model = invoke(json.dumps(value), context=context)
    assert result["finish_reason"] == "stop"
    assert len(json.dumps(model.invoke.call_args.kwargs["response_format"]["json_schema"]["schema"]).encode()) <= 16384


@pytest.mark.parametrize("synopsis,accepted", [("\U0001f600" * 240, True), ("\U0001f600" * 241, False), ("界" * 334, False)])
def test_new_curriculum_unicode_synopsis_budget(synopsis, accepted):
    value = document()
    value["synopsis"] = synopsis
    result, model = invoke(json.dumps(value))
    schema = model.invoke.call_args.kwargs["response_format"]["json_schema"]["schema"]
    assert schema["properties"]["synopsis"]["maxLength"] == 240
    assert bool(result["content"]) is accepted
    assert result["finish_reason"] == ("stop" if accepted else "curriculum_contract_invalid")
    assert result["usage"]["output_tokens"] == 34
    if accepted:
        assert len(synopsis.encode("utf-8")) == 960


def test_reasoning_guard_still_takes_precedence():
    value = document()
    value["synopsis"] = "<think>not accepted</think>"
    result, _ = invoke(json.dumps(value))
    assert result["finish_reason"] == "thinking_control_ignored"
    assert result["content"] == ""
    assert result["usage"]["output_tokens"] == 34


@pytest.mark.parametrize("operation,thinking,provider_name", [("probe", False, "vllm"), ("inference", None, "vllm"), ("inference", True, "vllm"), ("inference", False, "openai")])
def test_worker_rejects_wrong_operation_and_controls(monkeypatch, operation, thinking, provider_name):
    complete = Mock()
    monkeypatch.setattr(provider, "complete", complete)
    request = {"protocol": 1, "job_id": "job", "task_id": "task", "attempt": 1,
               "operation": operation, "curriculum": CONTEXT}
    if operation == "inference":
        request["inference"] = {"config": {**CONFIG, "provider": provider_name}, "prompt": "fixture"}
        if thinking is not None:
            request["inference"]["thinking"] = thinking
    assert worker.respond(json.dumps(request).encode())["error"]["code"] == "protocol"
    complete.assert_not_called()


@pytest.mark.parametrize("mutation", [None, "duplicate", "missing", "foreign", "extra", "title", "conflicts"])
def test_synthesis_order_contract_keeps_usage(mutation):
    context = {"lesson_ids": [f"lesson-{i}" for i in range(69)]}
    value = {"title": "Global course", "lesson_order": list(reversed(context["lesson_ids"])), "conflicts": []}
    if mutation == "duplicate": value["lesson_order"][-1] = value["lesson_order"][0]
    elif mutation == "missing": value["lesson_order"].pop()
    elif mutation == "foreign": value["lesson_order"][0] = "foreign"
    elif mutation == "extra": value["coverage_contract"] = "source_anchors_v1"
    elif mutation == "title": value["title"] = "x" * 129
    elif mutation == "conflicts": value["conflicts"] = ["x" * 513]
    result, model = invoke(json.dumps(value), context=context)
    assert result["finish_reason"] == ("stop" if mutation is None else "curriculum_contract_invalid")
    assert bool(result["content"]) is (mutation is None)
    assert result["usage"]["output_tokens"] == 34
    wire = model.invoke.call_args.kwargs["response_format"]["json_schema"]
    assert wire["name"] == "course_synthesis_order_v1"
    assert wire["schema"]["properties"]["lesson_order"]["items"]["enum"] == context["lesson_ids"]
    assert len(json.dumps(wire["schema"]).encode()) <= 16384


@pytest.mark.parametrize("context", [{"lesson_ids": []}, {"lesson_ids": ["a", "a"]},
    {"lesson_ids": ["x" * 65]}, {"lesson_ids": ["a\n"]}, {"lesson_ids": [1]},
    {"lesson_ids": [str(i) for i in range(513)]}, {"lesson_ids": ["a"], **CONTEXT},
    {"lesson_ids": ["a"], "schema": {}}, {"lesson_ids": ["a"], "videos_enabled": False},
    {"lesson_ids": [f"{i:04d}" + "x" * 60 for i in range(512)]}])
def test_synthesis_bad_context_and_schema_size_rejected_before_factory(context):
    factory = Mock()
    with pytest.raises(ValueError):
        provider.complete(CONFIG, "fixture", factory=factory, thinking=False, curriculum=context)
    factory.assert_not_called()


@pytest.mark.parametrize("status", [200, 400])
@pytest.mark.parametrize("synthesis", [False, True])
def test_actual_sdk_schema_wire_no_fallback(status, synthesis):
    import httpx
    from langchain_openai import ChatOpenAI
    from openai import BadRequestError
    requests = []
    context = {"lesson_ids": ["lesson-a", "lesson-b"]} if synthesis else CONTEXT
    value = {"title": "Course", "lesson_order": context["lesson_ids"], "conflicts": []} if synthesis else document()

    def transport(request):
        body = json.loads(request.content)
        requests.append(body)
        assert body["response_format"]["type"] == "json_schema"
        assert body["response_format"]["json_schema"]["name"] == ("course_synthesis_order_v1" if synthesis else "course_curriculum_anchors_v1")
        schema = body["response_format"]["json_schema"]["schema"]
        if synthesis:
            assert schema["properties"]["lesson_order"]["items"]["enum"] == context["lesson_ids"]
            assert set(schema["required"]) == {"title", "lesson_order", "conflicts"}
        else:
            assert schema["properties"]["coverage"]["required"] == CONTEXT["evidence_ids"]
            assert "coverage_contract" in schema["required"]
            assert schema["properties"]["coverage_contract"]["const"] == "source_anchors_v1"
            assert "primary_evidence_id" in schema["properties"]["lessons"]["items"]["required"]
        assert body["chat_template_kwargs"] == {"thinking": False}
        assert body.get("max_completion_tokens", body.get("max_tokens")) == 16384
        if status == 400:
            return httpx.Response(400, json={"error": {"message": "unsupported", "type": "invalid_request_error"}})
        return httpx.Response(200, json={"id": "synthetic", "object": "chat.completion", "created": 1,
            "model": "fixture", "choices": [{"index": 0, "message": {"role": "assistant", "content": json.dumps(value)}, "finish_reason": "stop"}],
            "usage": {"prompt_tokens": 12, "completion_tokens": 3, "total_tokens": 15}})

    with httpx.Client(transport=httpx.MockTransport(transport)) as client:
        model = ChatOpenAI(model="fixture", api_key="synthetic", base_url=CONFIG["base_url"], http_client=client)
        if status == 400:
            with pytest.raises(BadRequestError):
                provider.complete(CONFIG, "fixture", factory=lambda _: model, thinking=False, curriculum=context)
        else:
            result = provider.complete(CONFIG, "fixture", factory=lambda _: model, thinking=False, curriculum=context)
            assert result["finish_reason"] == "stop"
            assert result["usage"]["input_tokens"] == 12
            assert result["usage"]["output_tokens"] == 3
        assert model.root_client.timeout == 300
        assert model.root_client.max_retries == 0
    assert len(requests) == 1
