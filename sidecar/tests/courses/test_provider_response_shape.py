"""Public provider boundary regressions; all replies are synthetic."""
from types import SimpleNamespace
import json
import pytest
from ccie_sidecar.courses import provider

CONFIG = {"provider": "vllm", "model": "fixture", "api_key": None,
          "base_url": "http://127.0.0.1:1/v1"}


def complete(content):
    class Model:
        max_retries = 0
        max_tokens = 1

        def invoke(self, messages, **kwargs):
            return SimpleNamespace(content=content, usage_metadata={"output_tokens": 19},
                                   response_metadata={"finish_reason": "stop"})
    return provider.complete(CONFIG, "fixture", factory=lambda _: Model(), thinking=False)


@pytest.mark.parametrize("content,fenced", [
    ('```json\n{"explanation_markdown":"synthetic-canary"}\n```', True),
    ('Introduction synthetic-canary\n{"x":1}', False),
    ('```json\n{"x":1}\n```\nExplanation synthetic-canary', False),
    ('{"x":}', False),
    ('[]', False),
])
def test_rejected_output_reports_only_safe_shape(content, fenced):
    result = complete(content)
    assert result["finish_reason"] == "non_json_output"
    assert result["content"] == ""
    assert result["thinking_control"]["response_shape"] == {
        "empty": False, "whole_fenced_json_object": fenced,
    }
    assert "synthetic-canary" not in json.dumps(result)
    assert result["usage"]["output_tokens"] == 19


def test_opt_in_requires_json_object_at_the_provider_api_not_only_the_prompt():
    calls = []

    class Model:
        max_retries = 0
        max_tokens = 1

        def invoke(self, messages, **kwargs):
            calls.append(kwargs)
            return SimpleNamespace(content='{"supported":true,"issues":[]}',
                                   usage_metadata={}, response_metadata={"finish_reason": "stop"})

    result = provider.complete(CONFIG, "fixture", factory=lambda _: Model(), thinking=False)
    assert calls[0]["response_format"] == {"type": "json_object"}
    assert result["content"] == '{"supported":true,"issues":[]}'
    assert result["finish_reason"] == "stop"


@pytest.mark.parametrize("status", [200, 400])
def test_actual_openai_sdk_wire_contract_and_no_rejected_format_fallback(status):
    import httpx
    from langchain_openai import ChatOpenAI
    from openai import BadRequestError

    requests = []

    def transport(request):
        body = json.loads(request.content)
        requests.append(body)
        assert body["response_format"] == {"type": "json_object"}
        assert body["chat_template_kwargs"] == {"thinking": False}
        assert body.get("max_completion_tokens", body.get("max_tokens")) == 16384
        if status == 400:
            return httpx.Response(400, json={"error": {"message": "synthetic rejected format", "type": "invalid_request_error"}})
        return httpx.Response(200, json={"id": "synthetic", "object": "chat.completion", "created": 1,
            "model": "fixture", "choices": [{"index": 0, "message": {"role": "assistant", "content": "{}"}, "finish_reason": "stop"}],
            "usage": {"prompt_tokens": 12, "completion_tokens": 3, "total_tokens": 15}})

    with httpx.Client(transport=httpx.MockTransport(transport)) as client:
        model = ChatOpenAI(model="fixture", api_key="synthetic-not-real", base_url=CONFIG["base_url"], http_client=client)
        if status == 400:
            with pytest.raises(BadRequestError):
                provider.complete(CONFIG, "fixture JSON", factory=lambda _: model, thinking=False)
        else:
            result = provider.complete(CONFIG, "fixture JSON", factory=lambda _: model, thinking=False)
            assert result["content"] == "{}"
            assert result["usage"]["input_tokens"] == 12
            assert result["usage"]["output_tokens"] == 3
    assert len(requests) == 1
