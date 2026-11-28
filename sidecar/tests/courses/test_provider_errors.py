"""Synthetic failures and offline SDK configuration: no saved config reads or network."""
import json
from unittest.mock import patch

from ccie_sidecar.courses import provider, worker


CANARY = "secret-canary-do-not-forward"


def test_worker_inference_errors_are_static_and_classified():
    request = {"protocol": 1, "job_id": "job", "task_id": "task", "attempt": 1,
               "operation": "inference", "inference": {"config": {}, "prompt": "fixture"}}
    cases = [
        (TimeoutError(CANARY), "provider_timeout"),
        (type("APITimeoutError", (Exception,), {})(CANARY), "provider_timeout"),
        (type("AuthenticationError", (Exception,), {})(CANARY), "provider_authentication"),
        (type("HTTPError", (Exception,), {"status_code": 401})(CANARY), "provider_authentication"),
        (type("HTTPError", (Exception,), {"status_code": 503})(CANARY), "provider_unavailable"),
        (type("HTTPError", (Exception,), {"status_code": 429})(CANARY), "provider_rate_limited"),
        (type("HTTPError", (Exception,), {"status_code": 400})(CANARY), "provider_rejected"),
        (RuntimeError("timeout authentication " + CANARY), "provider_error"),
    ]
    for failure, code in cases:
        with patch.object(provider, "complete", side_effect=failure) as complete:
            reply = worker.respond(json.dumps(request).encode())
        assert complete.call_count == 1
        assert reply["type"] == "error"
        assert reply["error"]["code"] == code
        assert reply["error"]["message"] == worker.MESSAGES[code]
        assert CANARY not in json.dumps(reply)


def test_constructed_openai_sdk_and_http_clients_receive_timeout():
    from langchain_openai import ChatOpenAI
    from types import SimpleNamespace

    # Construct SDK clients only. Never invoke their network transport.
    model = ChatOpenAI(model="fixture", api_key="synthetic-not-real",
                       base_url="http://127.0.0.1:1/v1", timeout=120)

    def intercepted_invoke(self, *args, **kwargs):
        assert self.request_timeout == 300
        for sdk in (self.root_client, self.root_async_client,
                    self.client._client, self.async_client._client):
            assert sdk.max_retries == 0
            assert sdk.timeout == 300
            timeout = sdk._client.timeout
            assert (timeout.connect, timeout.read, timeout.write, timeout.pool) == (300,) * 4
        return SimpleNamespace(content="{}", usage_metadata={}, response_metadata={})

    config = {"provider": "vllm", "model": "fixture", "api_key": None,
              "base_url": "http://127.0.0.1:1/v1"}
    with patch.object(ChatOpenAI, "invoke", intercepted_invoke):
        result = provider.complete(config, "fixture", factory=lambda _: model)
    assert result["content"] == "{}"


def test_failure_remains_one_bounded_invocation():
    class Model:
        max_retries = 9
        max_tokens = 99_999
        request_timeout = 999
        calls = 0

        def invoke(self, *args, **kwargs):
            self.calls += 1
            assert self.max_retries == 0
            assert self.request_timeout == 300
            raise TimeoutError(CANARY)

    model = Model()
    config = {"provider": "vllm", "model": "fixture", "api_key": None,
              "base_url": "http://localhost:8000/v1"}
    try:
        provider.complete(config, "fixture", factory=lambda _: model)
    except TimeoutError:
        pass
    else:
        raise AssertionError("provider timeout unexpectedly swallowed")
    assert model.calls == 1
