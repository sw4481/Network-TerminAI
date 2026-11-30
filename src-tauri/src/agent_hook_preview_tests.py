"""Synthetic-only opt-in excerpt checks: python -I this-file."""
import importlib.util
import pathlib
import sys
import unittest
import io
import json
from unittest.mock import MagicMock, patch

sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("helper", pathlib.Path(__file__).with_name("agent_hook_helper.py"))
helper = importlib.util.module_from_spec(spec)
spec.loader.exec_module(helper)


class PreviewTests(unittest.TestCase):
    def test_static_flag_is_before_codex_payload_and_after_claude_event(self):
        env = {"CCIE_PANE_ID": "p", "CCIE_PTY_GENERATION": "g"}
        for agent, event, raw in (
            ("codex", "notify", {"type": "agent-turn-complete", "thread-id": "s", "last-assistant-message": "answer"}),
            ("claude-code", "Stop", {"hook_event_name": "Stop", "session_id": "s", "last_assistant_message": "answer"}),
        ):
            for enabled in (False, True):
                argv = ["helper", "1", "token", "epoch", agent, event]
                if enabled:
                    argv.append("--response-previews")
                if agent == "codex":
                    argv.append(json.dumps(raw))
                opener = MagicMock()
                with patch.object(helper.sys, "argv", argv), patch.object(helper.sys, "stdin") as stdin, patch.dict(helper.os.environ, env, clear=True), patch.object(helper.urllib.request, "build_opener", return_value=opener):
                    stdin.buffer = io.BytesIO(json.dumps(raw).encode())
                    helper.main()
                body = json.loads(opener.open.call_args.args[0].data)
                self.assertEqual(body["companion"].get("response_preview"), "answer" if enabled else None)

    def test_only_direct_completion_fields_with_explicit_opt_in(self):
        env = {"CCIE_PANE_ID": "p", "CCIE_PTY_GENERATION": "g"}
        for agent, event, raw, field in (
            ("claude-code", "Stop", {"session_id": "s", "hook_event_name": "Stop"}, "last_assistant_message"),
            ("codex", "notify", {"thread-id": "s", "type": "agent-turn-complete"}, "last-assistant-message"),
        ):
            raw.update({field: "answer🙂" * 5000, "transcript_path": "/never/read", "tool_input": "private", "message": "private"})
            self.assertNotIn("response_preview", helper.payload(agent, event, "e", raw, env)["companion"])
            body = helper.payload(agent, event, "e", raw, env, True)
            excerpt = body["companion"]["response_preview"]
            self.assertLessEqual(len(excerpt.encode("utf-8")), 16000)
            self.assertTrue(raw[field].startswith(excerpt))
            self.assertNotIn("private", str(body))
            self.assertNotIn("/never/read", str(body))
            for value in (None, {}, [], 42, "\ud800", ""):
                raw[field] = value
                self.assertNotIn("response_preview", helper.payload(agent, event, "e", raw, env, True)["companion"])
            del raw[field]
            self.assertNotIn("response_preview", helper.payload(agent, event, "e", raw, env, True)["companion"])
        raw = {"session_id": "s", "hook_event_name": "PreToolUse", "last_assistant_message": "private"}
        self.assertNotIn("response_preview", helper.payload("claude-code", "PreToolUse", "e", raw, env, True)["companion"])
        self.assertIsNone(helper.payload("unknown", "Stop", "e", {}, env, True))
        self.assertIsNone(helper.payload("claude-code", "Stop", "e", [], env, True))


if __name__ == "__main__":
    unittest.main()
