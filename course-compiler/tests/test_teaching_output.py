"""Display-only examples are text; assessments and active markup stay blocked.

Run with the isolated compiler interpreter. All HTTP responses are synthetic.
"""
import asyncio
import json
import pathlib
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from test_worker import payload, worker


class TeachingOutput(unittest.TestCase):
    @unittest.skipUnless(worker.capabilities()["available"], "Pinned native compiler required")
    def test_actual_compiler_preserves_inert_examples_and_classifies_rejections(self):
        import httpx2
        from deeptutor.services.llm import provider_factory

        # DeepTutor strips response-edge whitespace before returning its block.
        # Check indentation itself here, and an interior indented block end to end.
        indented = "    ```python\n    print(1)"
        self.assertEqual(worker.prepare_teaching(indented), (indented, None))
        native = provider_factory._build_runtime_provider
        calls = []
        response = {"text": "", "finish": "stop"}

        async def reply(request):
            calls.append(1)
            body = json.loads(request.content)
            return httpx2.Response(200, json={
                "id": "offline", "object": "chat.completion", "created": 1,
                "model": body["model"], "choices": [{"index": 0,
                    "message": {"role": "assistant", "content": response["text"]},
                    "finish_reason": response["finish"]}],
                "usage": {"prompt_tokens": 21, "completion_tokens": 11, "total_tokens": 32}})

        def mocked(config, *, configure_env=False, **kwargs):
            self.assertFalse(configure_env)
            provider = native(config, configure_env=False, **kwargs)
            provider._client._client._transport = httpx2.MockTransport(reply)
            return provider

        cases = [
            ("```python\nprint(1)\n```", "stop", "```text\nprint(1)\n```"),
            ("```bash\nprintf example\n```", "stop", "```text\nprintf example\n```"),
            ("```cisco-ios\nshow ip route\n```", "stop", "```text\nshow ip route\n```"),
            ("```\nA --- B\n```", "stop", "```text\nA --- B\n```"),
            ("~~~python\nprint(1)\n~~~", "stop", "~~~text\nprint(1)\n~~~"),
            ("````markdown\n```python\nprint(1)\n```\n````", "stop", "````text\n```python\nprint(1)\n```\n````"),
            ("A resolved demonstration.\n```text\nA --- B\n```", "stop", "A resolved demonstration.\n```text\nA --- B\n```"),
            ("## Quiz\nChoose the correct answer.", "prohibited_assessment", ""),
            ("Your answer: ____", "prohibited_assessment", ""),
            (":::assessment\nQuestion 1: solve this", "prohibited_assessment", ""),
            ("<script>alert(1)</script>", "prohibited_markup", ""),
            ("[link](javascript:alert(1))", "prohibited_markup", ""),
            ("```html\n<script>alert(1)</script>\n```", "prohibited_markup", ""),
            ("```python\nprint(1)", "invalid_fence", ""),
            ("~~~text\nA\n```", "invalid_fence", ""),
            ("- ```python\n  print(1)\n  ```", "stop", "- ```text\n  print(1)\n  ```"),
            ("An inert indented example:\n\n    ```python\n    print(1)", "stop", "An inert indented example:\n\n    ```python\n    print(1)"),
            ("> ```bash\n> printf example\n> ```", "stop", "> ```text\n> printf example\n> ```"),
            ("- Quiz:\n  - Choose the correct answer.", "prohibited_assessment", ""),
            ("1. Question 1: Which route wins?", "prohibited_assessment", ""),
            ("<svg onload=alert(1)></svg>", "prohibited_markup", ""),
            ("<img src=x onerror=alert(1)>", "prohibited_markup", ""),
            ("```text\n    ```", "invalid_fence", ""),
            ("A B\n```python\nprint(1)\n```", "stop", "A B\n```text\nprint(1)\n```"),
            ("```python\r\nprint(1)\r\n```", "stop", "```text\r\nprint(1)\r\n```"),
            ("## **Quiz:**\nWhat is the prefix?", "prohibited_assessment", ""),
            ("1. **Question 1:** Which route wins?", "prohibited_assessment", ""),
            ('<img src="https://example.invalid/pixel">', "prohibited_markup", ""),
            ('<form action="https://example.invalid">Choose</form>', "prohibited_markup", ""),
        ]
        provider_factory._build_runtime_provider = mocked
        try:
            for index, (text, expected, markdown) in enumerate(cases):
                with self.subTest(case=index, expected=expected):
                    response["text"] = text
                    before = len(calls)
                    result = asyncio.run(worker.compile_block(payload()))
                    self.assertEqual(result["finish_reason"], expected)
                    self.assertEqual(result["markdown"], markdown)
                    self.assertEqual(len(calls), before + 1, "No implicit retry or fallback")
                    self.assertEqual(result["usage"]["input_tokens"], 21)
                    self.assertEqual(result["usage"]["output_tokens"], 11)
            response.update(text="An incomplete source explanation.", finish="length")
            before = len(calls)
            result = asyncio.run(worker.compile_block(payload()))
            self.assertEqual(result["finish_reason"], "incomplete")
            self.assertEqual(result["markdown"], "")
            self.assertEqual(result["usage"]["output_tokens"], 11)
            self.assertEqual(len(calls), before + 1)
        finally:
            provider_factory._build_runtime_provider = native


if __name__ == "__main__":
    unittest.main()
