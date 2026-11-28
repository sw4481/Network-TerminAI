"""Offline public worker/SDK checks; run with the isolated compiler interpreter."""
import asyncio
import hashlib
import json
import pathlib
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1] / "src"))
from terminai_course_compiler import worker


def payload():
    evidence = {"source-1:35": "Early retained evidence. " + "a" * 4500 + " LATE-EVIDENCE-SENTINEL", "source-1:36": "Known prefixes are registered with the control plane."}
    return {"config": {"provider": "vllm", "model": "offline-native", "api_key": "synthetic-test-only", "base_url": "http://127.0.0.1:19999/v1"}, "course_id": "course-1", "revision": 1, "approval_id": "approval-1", "plan": {"id": "lesson-1", "title": "Source concepts", "objectives": ["Understand the retained concept"], "prerequisites": [], "evidence_ids": list(evidence)}, "evidence": evidence, "source_hashes": {key: worker.digest(text) for key, text in evidence.items()}, "source_content_sha256": "a" * 64, "assignment_sha256": "b" * 64, "block_index": 0, "max_output_tokens": 1400}


class WorkerContract(unittest.TestCase):
    def test_invalid_assignment_fails_before_native_import_or_call(self):
        item = payload()
        item["evidence"]["source-1:35"] += " changed"
        with self.assertRaisesRegex(ValueError, "differs"):
            worker.validate(item)
        item = payload()
        item["plan"]["evidence_ids"].append("foreign:1")
        with self.assertRaisesRegex(ValueError, "foreign"):
            worker.validate(item)
        item = payload()
        item["block_index"] = 3
        with self.assertRaisesRegex(ValueError, "teaching block"):
            worker.validate(item)

    def test_protocol_rejects_unknown_fields_and_operations(self):
        envelope = {"protocol": 1, "job_id": "job", "task_id": "task", "attempt": 1, "operation": "compiler_capabilities"}
        result = worker.respond(json.dumps(envelope))
        self.assertEqual(result["type"], "completed")
        envelope["source_path"] = "/not-authority"
        with self.assertRaises(ValueError):
            worker.respond(json.dumps(envelope))
        with self.assertRaises(ValueError):
            worker.respond('{"protocol":1,"protocol":1}')

    def test_detectable_assessments_remain_blocked_and_examples_are_inert(self):
        for value in ('## Quiz\nChoose the correct answer.', 'Your answer: ____', ':::assessment\nQuestion 1: solve this', '### Question 1: Explain the concept.', '<quiz>answer</quiz>'):
            self.assertEqual(worker.prepare_teaching(value), ('', 'prohibited_assessment'))
        for value in ('Worked example: compare the stated prefixes.\nResult: the retained route is selected.', '## Exercise benefits\nThis source discusses physical activity.', '```text\nNode A --- Node B\n```'):
            self.assertEqual(worker.prepare_teaching(value), (value, None))
        self.assertEqual(worker.prepare_teaching('```python\nprint(1)\n```'), ('```text\nprint(1)\n```', None))

    def test_response_privacy_and_usage_contract(self):
        from terminai_course_compiler.transport import inspect, Stop
        good = {"choices": [{"message": {"content": "Teaching prose"}, "finish_reason": "length"}], "usage": {"prompt_tokens": 7, "completion_tokens": 3}}
        text, reasons, usage = inspect(json.dumps(good).encode(), False)
        self.assertEqual((text, reasons, usage["input_tokens"]), ("Teaching prose", ["length"], 7))
        for field in ("reasoning_content", "reasoning_details", "analysis_metadata"):
            bad = {**good, field: "private reasoning"}
            with self.assertRaises(Stop):
                inspect(json.dumps(bad).encode(), False)
        bad = {"choices": [{"message": {"content": '{"text":"' + chr(92) + 'u003cthink>hidden"}'}, "finish_reason": "stop"}]}
        with self.assertRaises(Stop):
            inspect(json.dumps(bad).encode(), False)

    @unittest.skipUnless(worker.capabilities()["available"], "Pinned optional native runtime not installed")
    def test_z_actual_native_compiler_sdk_wire_and_single_call_cap(self):
        import httpx2
        from deeptutor.services.llm import provider_factory
        from terminai_course_compiler import transport
        native = provider_factory._build_runtime_provider
        calls = []
        behavior = ["ok"]
        class Partial(httpx2.AsyncByteStream):
            async def __aiter__(self):
                yield b'data: {"usage":{"prompt_tokens":29,"completion_tokens":13}}\n\n'
                if behavior[0] == "partial_cancel":
                    raise asyncio.CancelledError()
                raise httpx2.ReadTimeout("private partial response must not be forwarded")
        async def reply(request):
            body = json.loads(request.content)
            calls.append(body)
            self.assertEqual(body["model"], "offline-native")
            self.assertLessEqual(body.get("max_tokens", body.get("max_completion_tokens")), 1400)
            messages = "\n".join(m.get("content", "") for m in body["messages"] if isinstance(m.get("content"), str))
            for text in payload()["evidence"].values():
                self.assertIn(text, messages)
            self.assertIn("LATE-EVIDENCE-SENTINEL", messages)
            self.assertFalse(body.get("tools"))
            self.assertFalse(body.get("functions"))
            if behavior[0] == "rejected":
                return httpx2.Response(400, json={"error": "must never be forwarded", "usage": {"prompt_tokens": 5, "completion_tokens": 2}})
            if behavior[0] == "timeout":
                raise httpx2.ReadTimeout("must never be forwarded")
            if behavior[0] in ("partial_timeout", "partial_cancel"):
                return httpx2.Response(200, headers={"content-type": "text/event-stream"}, stream=Partial())
            if behavior[0] == "reasoning":
                return httpx2.Response(200, json={"reasoning_details": "must never reach native storage", "choices": [{"message": {"content": "not accepted"}, "finish_reason": "stop"}], "usage": {"prompt_tokens": 23, "completion_tokens": 17}})
            text = {"code": '```python\nprint(1)\n```', "quiz": '## Quiz\nChoose the correct answer.', "answer_prompt": 'Your answer: ____'}.get(behavior[0], "Source-supported teaching text, not a learner question.")
            return httpx2.Response(200, json={"id": "offline", "object": "chat.completion", "created": 1, "model": body["model"], "choices": [{"index": 0, "message": {"role": "assistant", "content": text}, "finish_reason": "stop"}], "usage": {"prompt_tokens": 21, "completion_tokens": 11, "total_tokens": 32}})
        def mocked(config, *, configure_env=False, **kwargs):
            self.assertFalse(configure_env)
            provider = native(config, configure_env=False, **kwargs)
            self.assertIsInstance(provider._client._client, httpx2.AsyncClient)
            provider._client._client._transport = httpx2.MockTransport(reply)
            return provider
        provider_factory._build_runtime_provider = mocked
        try:
            for index in range(3):
                item = payload()
                item["block_index"] = index
                result = asyncio.run(worker.compile_block(item))
                self.assertEqual(result["finish_reason"], "stop", result)
                self.assertIn("Source-supported teaching", result["markdown"])
                self.assertEqual(result["usage"]["input_tokens"], 21)
                self.assertEqual(result["assignment_sha256"], item["assignment_sha256"])
            self.assertEqual(len(calls), 3)
            gate = transport._CURRENT
            client = httpx2.AsyncClient()
            request = client.build_request("POST", "http://127.0.0.1:19999/v1/chat/completions", json={})
            with self.assertRaises(transport.Stop):
                asyncio.run(gate.send(client, request))
            self.assertEqual(len(calls), 3)
            for name, expected in (("rejected", "provider_rejected"), ("timeout", "transport_unknown"), ("reasoning", "unsafe_response"), ("partial_timeout", "transport_unknown"), ("partial_cancel", "transport_unknown"), ("code", "stop"), ("quiz", "prohibited_assessment"), ("answer_prompt", "prohibited_assessment")):
                behavior[0] = name
                before = len(calls)
                rejected = asyncio.run(worker.compile_block(payload()))
                self.assertEqual(len(calls), before + 1, "SDK/native retries or format fallback must not make another request")
                self.assertEqual(rejected["markdown"], "```text\nprint(1)\n```" if name == "code" else "")
                self.assertEqual(rejected["finish_reason"], expected)
                if name == "reasoning":
                    self.assertEqual(rejected["usage"]["input_tokens"], 23)
                    self.assertEqual(rejected["usage"]["output_tokens"], 17)
                if name == "timeout":
                    self.assertIsNone(rejected["usage"]["input_tokens"])
                if name == "rejected":
                    self.assertEqual(rejected["usage"]["input_tokens"], 5)
                    self.assertEqual(rejected["usage"]["output_tokens"], 2)
                if name.startswith("partial_"):
                    self.assertEqual(rejected["usage"]["input_tokens"], 29)
                    self.assertEqual(rejected["usage"]["output_tokens"], 13)
                if name in ("code", "quiz", "answer_prompt"):
                    self.assertEqual(rejected["usage"]["input_tokens"], 21)
                    self.assertEqual(rejected["usage"]["output_tokens"], 11)
        finally:
            provider_factory._build_runtime_provider = native

    @unittest.skipUnless(worker.capabilities()["available"], "Pinned optional native runtime not installed")
    def test_zz_accounted_sse_on_both_supported_http_transports(self):
        import httpx
        import httpx2
        from openai import AsyncOpenAI
        from terminai_course_compiler.transport import Gate
        for module in (httpx, httpx2):
            item = payload()
            bundle = worker.validate(item)
            count = []
            async def handler(request):
                count.append(1)
                data = json.loads(request.content)
                self.assertIn(bundle, data["messages"][0]["content"])
                frames = [
                    {"id": "fixture", "object": "chat.completion.chunk", "created": 1, "model": "offline-native", "choices": [{"index": 0, "delta": {"content": "A retained-source explanation."}, "finish_reason": None}]},
                    {"id": "fixture", "object": "chat.completion.chunk", "created": 1, "model": "offline-native", "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}], "usage": {"prompt_tokens": 19, "completion_tokens": 7, "total_tokens": 26}},
                ]
                raw = b"".join(b"data: " + json.dumps(frame).encode() + b"\n\n" for frame in frames) + b"data: [DONE]\n\n"
                return module.Response(200, headers={"content-type": "text/event-stream"}, content=raw)
            gate = Gate(item["config"], bundle, 1400)
            gate.install()
            async def request():
                async with AsyncOpenAI(api_key="synthetic-test-only", base_url=gate.base, max_retries=0,
                    http_client=module.AsyncClient(transport=module.MockTransport(handler))) as sdk:
                    stream = await sdk.chat.completions.create(model="offline-native", messages=[{"role": "user", "content": bundle}], max_tokens=1400, stream=True)
                    return "".join([chunk.choices[0].delta.content or "" async for chunk in stream if chunk.choices])
            self.assertIn("retained-source", asyncio.run(request()))
            self.assertEqual(count, [1])
            self.assertEqual(gate.usage["input_tokens"], 19)
            self.assertEqual(gate.finish_reason, "stop")


if __name__ == "__main__":
    unittest.main()
