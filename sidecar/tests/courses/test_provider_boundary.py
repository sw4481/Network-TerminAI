"""Mocked provider construction/invocation only; never network or real inference."""
from types import SimpleNamespace
import os
from ccie_sidecar.courses.provider import complete, validate_config


def config():
    return {"provider": "vllm", "model": "fixture", "api_key": None, "base_url": "http://localhost:8000/v1"}


def test_no_environment_credentials_or_destination_fallback():
    for value in ({**config(), "provider": "openai"}, {**config(), "base_url": None}, {**config(), "base_url": "http://user:password@host/v1"}):
        try:
            validate_config(value)
        except ValueError:
            pass
        else:
            raise AssertionError("unsafe explicit config accepted")


def test_one_bounded_call_retains_cutoff_and_nullable_usage():
    calls = []
    class Model:
        max_retries = 9
        max_tokens = 99_999
        request_timeout = 999
        root_client = SimpleNamespace(max_retries=9)
        def invoke(self, messages, config):
            assert self.max_retries == self.root_client.max_retries == 0
            assert self.max_tokens == 16384
            assert self.request_timeout == 300
            calls.append(messages)
            return SimpleNamespace(content='{"unfinished":', usage_metadata={"input_tokens": 12}, response_metadata={"finish_reason": "length", "request_id": "fixture-id"})
    os.environ["OPENAI_API_KEY"] = "test-canary-not-a-real-key"
    result = complete(config(), "fixture prompt", factory=lambda value: Model())
    assert len(calls) == 1
    assert "OPENAI_API_KEY" not in os.environ
    assert result == {"content": '{"unfinished":', "usage": {"input_tokens": 12, "output_tokens": None, "provider_request_id": "fixture-id"}, "finish_reason": "length"}


def test_ollama_finish_reason_uses_its_actual_metadata_key():
    class Model:
        num_predict = None
        def invoke(self, messages, config):
            assert self.num_predict == 16384
            return SimpleNamespace(content='{}', usage_metadata=None, response_metadata={"done_reason": "stop"})
    result = complete({**config(), "provider": "ollama"}, "fixture prompt", factory=lambda _: Model())
    assert result["finish_reason"] == "stop"
    assert result["usage"]["input_tokens"] is None


def test_oversized_escaped_output_retains_actual_usage_in_a_bounded_receipt():
    class Model:
        max_retries = 0
        max_tokens = 4096
        def invoke(self, messages, config):
            return SimpleNamespace(content='\x00' * 20_000, usage_metadata={"input_tokens": 1, "output_tokens": 2}, response_metadata={"finish_reason": "stop"})
    result = complete(config(), "fixture prompt", factory=lambda _: Model())
    assert result["content"] == ""
    assert result["finish_reason"] == "output_limit"
    assert result["usage"]["input_tokens"] == 1
    assert result["usage"]["output_tokens"] == 2


def test_factory_is_not_called_for_invalid_config_or_oversized_prompt():
    def forbidden(_):
        raise AssertionError("invalid request reached factory")
    for value, prompt in (({**config(), "base_url": None}, "text"), (config(), "x" * 40_001)):
        try:
            complete(value, prompt, factory=forbidden)
        except ValueError:
            pass
        else:
            raise AssertionError("invalid request accepted")
