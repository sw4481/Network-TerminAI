"""Offline opt-in thinking-control boundary: no provider calls or secrets."""
import json
from types import SimpleNamespace
from unittest.mock import patch

import pytest

from ccie_sidecar.courses import provider, worker


CONFIG = {"provider": "vllm", "model": "fixture", "api_key": None,
          "base_url": "http://127.0.0.1:1/v1"}
CANARY = "private-reasoning-canary"


def test_explicit_false_passes_only_inference_invocation_and_never_exposes_reasoning():
    calls = []

    class Model:
        max_retries = 9
        max_tokens = 99999
        request_timeout = 999

        def invoke(self, messages, **kwargs):
            calls.append(kwargs)
            assert self.max_retries == 0
            assert self.max_tokens == 16384
            assert self.request_timeout == 300
            return SimpleNamespace(content='{"lesson": 1}',
                                   usage_metadata={"input_tokens": 3, "output_tokens": 7,
                                                   "output_token_details": {"reasoning": 2}},
                                   response_metadata={"finish_reason": "stop"},
                                   additional_kwargs={"reasoning_content": CANARY})

    result = provider.complete(CONFIG, "fixture", factory=lambda _: Model(), thinking=False)
    assert calls == [{"config": {"callbacks": [], "tags": []},
                      "extra_body": {"chat_template_kwargs": {"thinking": False}},
                      "response_format": {"type": "json_object"}}]
    assert result["thinking_control"] == {"requested": False, "status": "ignored", "reasoning_count": 2}
    assert result["finish_reason"] == "thinking_control_ignored"
    assert result["content"] == ''
    assert result["usage"]["output_tokens"] == 7
    assert CANARY not in json.dumps(result)


@pytest.mark.parametrize("content", [
    "<think>" + CANARY + "</think>{}",
    "internal analysis " + CANARY + "\n{}",
    json.dumps({"lesson": "<think>" + CANARY + "</think>"}),
    json.dumps({"lesson": "<think>" + CANARY + "</think>"}).replace("<", chr(92) + "u003c").replace(">", chr(92) + "u003e"),
])
def test_opt_in_discards_detectable_reasoning_and_non_json(content):
    class Model:
        max_retries = 9
        max_tokens = 99999
        def invoke(self, messages, **kwargs):
            return SimpleNamespace(content=content, usage_metadata={"output_tokens": 2},
                                   response_metadata={"finish_reason": "stop"})
    result = provider.complete(CONFIG, "fixture", factory=lambda _: Model(), thinking=False)
    assert result["content"] == ""
    assert CANARY not in json.dumps(result)
    assert result["finish_reason"] in {"thinking_control_ignored", "non_json_output"}
    assert result["usage"]["output_tokens"] == 2


def test_normal_call_is_unchanged_and_zero_reasoning_is_honored():
    calls = []

    class Model:
        max_retries = 9
        max_tokens = 99999

        def invoke(self, messages, **kwargs):
            calls.append(kwargs)
            return SimpleNamespace(content="{}", usage_metadata={},
                                   response_metadata={"finish_reason": "stop", "token_usage": {
                                       "completion_tokens_details": {"reasoning_tokens": 0}}})

    normal = provider.complete(CONFIG, "fixture", factory=lambda _: Model())
    opted = provider.complete(CONFIG, "fixture", factory=lambda _: Model(), thinking=False)
    assert calls == [{"config": {"callbacks": [], "tags": []}},
                     {"config": {"callbacks": [], "tags": []},
                      "extra_body": {"chat_template_kwargs": {"thinking": False}},
                      "response_format": {"type": "json_object"}}]
    assert "thinking_control" not in normal
    assert opted["thinking_control"] == {"requested": False, "status": "honored", "reasoning_count": 0}


def test_unconfirmed_when_no_reasoning_evidence():
    class Model:
        max_retries = 9
        max_tokens = 99999

        def invoke(self, messages, **kwargs):
            return SimpleNamespace(content="{}", usage_metadata={}, response_metadata={})

    result = provider.complete(CONFIG, "fixture", factory=lambda _: Model(), thinking=False)
    assert result["thinking_control"] == {"requested": False, "status": "unconfirmed"}


def test_invalid_true_rejected_before_factory_and_worker_rejects_malformed_option():
    with pytest.raises(ValueError):
        provider.complete(CONFIG, "fixture", thinking=True,
                          factory=lambda _: pytest.fail("factory called"))
    with pytest.raises(ValueError):
        provider.complete({**CONFIG, "provider": "openai", "api_key": "fixture"}, "fixture",
                          thinking=False, factory=lambda _: pytest.fail("factory called"))
    request = {"protocol": 1, "job_id": "job", "task_id": "task", "attempt": 1,
               "operation": "inference", "inference": {"config": CONFIG, "prompt": "fixture", "thinking": True}}
    with patch.object(provider, "complete") as complete:
        assert worker.respond(json.dumps(request).encode())["error"]["code"] == "protocol"
        complete.assert_not_called()
    request["inference"]["thinking"] = False
    with patch.object(provider, "complete", return_value={"content": "{}"}) as complete:
        assert worker.respond(json.dumps(request).encode())["type"] == "completed"
        complete.assert_called_once_with(CONFIG, "fixture", thinking=False)
