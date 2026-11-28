"""Synthetic-only hook whitelist checks. Run with python -I this-file."""
import importlib.util
import pathlib
import unittest
import http.server
import json
import subprocess
import sys
import threading
import io
from unittest.mock import patch

sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("helper", pathlib.Path(__file__).with_name("agent_hook_helper.py"))
helper = importlib.util.module_from_spec(spec)
spec.loader.exec_module(helper)


class WhitelistTests(unittest.TestCase):
    def test_permission_not_idle_and_no_private_fields(self):
        raw = {"session_id": "s", "hook_event_name": "Notification", "notification_type": "permission_prompt", "message": "secret", "tool_input": {"password": "secret"}}
        body = helper.payload("claude-code", "Notification", "epoch", raw, {"CCIE_PANE_ID": "p", "CCIE_PTY_GENERATION": "g"})
        self.assertEqual(body["companion"]["event"], "permission_prompt")
        self.assertNotIn("secret", str(body))
        self.assertEqual(set(body["companion"]), {"epoch", "pty_generation", "session_id", "event"})
        for subtype in ("idle_prompt", "auth_success", "unknown", None):
            raw["notification_type"] = subtype
            self.assertIsNone(helper.payload("claude-code", "Notification", "epoch", raw, {"CCIE_PANE_ID": "p", "CCIE_PTY_GENERATION": "g"}))

    def test_rejects_spoofed_event_and_large_identity(self):
        env = {"CCIE_PANE_ID": "p", "CCIE_PTY_GENERATION": "g"}
        self.assertIsNone(helper.payload("claude-code", "Stop", "e", {"session_id": "s", "hook_event_name": "PermissionRequest"}, env))
        self.assertNotIn("companion", helper.payload("claude-code", "Stop", "e", {"session_id": "x" * 129, "hook_event_name": "Stop"}, env))

    def test_real_helper_posts_only_whitelist_to_loopback_and_bounds_input(self):
        received = []

        class Handler(http.server.BaseHTTPRequestHandler):
            def do_POST(self):
                received.append((self.headers.get("Authorization"), json.loads(self.rfile.read(int(self.headers["Content-Length"])))))
                self.send_response(200)
                self.end_headers()
                self.wfile.write(b"{}")

            def log_message(self, *_args):
                pass

        server = http.server.HTTPServer(("127.0.0.1", 0), Handler)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            command = [sys.executable, "-I", str(pathlib.Path(__file__).with_name("agent_hook_helper.py")), str(server.server_port), "synthetic-token", "captured-epoch", "claude-code", "PermissionRequest"]
            env = {"CCIE_PANE_ID": "p", "CCIE_PTY_GENERATION": "g"}
            result = subprocess.run(command, input=json.dumps({"session_id": "s", "hook_event_name": "PermissionRequest", "tool_input": {"private": "never forward"}}).encode(), env=env, capture_output=True, timeout=5)
            self.assertEqual(result.returncode, 0)
            self.assertEqual(received[0][0], "Bearer synthetic-token")
            self.assertEqual(received[0][1]["companion"]["epoch"], "captured-epoch")
            self.assertNotIn("never forward", str(received))
            subprocess.run(command, input=b" " * (helper.MAX_INPUT + 1), env=env, capture_output=True, timeout=5, check=True)
            self.assertEqual(len(received), 1)
        finally:
            server.shutdown()
            server.server_close()
            thread.join()

    def test_redirect_cannot_forward_authorization_to_second_server(self):
        received = []

        class Target(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                received.append(self.headers.get("Authorization"))
                self.send_response(200)
                self.end_headers()

            do_POST = do_GET

            def log_message(self, *_args):
                pass

        target = http.server.HTTPServer(("127.0.0.1", 0), Target)

        class Redirect(http.server.BaseHTTPRequestHandler):
            def do_POST(self):
                self.send_response(302)
                self.send_header("Location", "http://127.0.0.1:" + str(target.server_port) + "/target")
                self.end_headers()

            def log_message(self, *_args):
                pass

        redirect = http.server.HTTPServer(("127.0.0.1", 0), Redirect)
        threads = [threading.Thread(target=server.serve_forever, daemon=True) for server in (target, redirect)]
        for thread in threads:
            thread.start()
        try:
            command = [sys.executable, "-I", str(pathlib.Path(__file__).with_name("agent_hook_helper.py")), str(redirect.server_port), "synthetic-token", "epoch", "claude-code", "Stop"]
            result = subprocess.run(command, input=b'{"session_id":"s","hook_event_name":"Stop"}', env={"CCIE_PANE_ID": "p", "CCIE_PTY_GENERATION": "g"}, capture_output=True, timeout=5)
            self.assertEqual(result.returncode, 0)
            self.assertEqual(result.stderr, b"")
            self.assertEqual(received, [])
        finally:
            for server in (target, redirect):
                server.shutdown()
                server.server_close()
            for thread in threads:
                thread.join()

    def test_deep_json_fails_quietly_below_byte_limit(self):
        text = b"[" * 50000 + b"0" + b"]" * 50000
        self.assertLess(len(text), helper.MAX_INPUT)
        command = [sys.executable, "-I", str(pathlib.Path(__file__).with_name("agent_hook_helper.py")), "1", "synthetic-token", "epoch", "claude-code", "Stop"]
        result = subprocess.run(command, input=text, env={"CCIE_PANE_ID": "p", "CCIE_PTY_GENERATION": "g"}, capture_output=True, timeout=5)
        self.assertEqual(result.returncode, 0)
        self.assertEqual(result.stderr, b"")
        self.assertEqual(result.stdout, b"")
        # Python versions differ: some parsers reject depth with ValueError,
        # others raise RecursionError. Both must remain quiet hook failures.
        with patch.object(helper.sys, "argv", command[2:]), patch.object(helper.sys, "stdin") as stdin, patch.object(helper.json, "loads", side_effect=RecursionError("synthetic parser depth")):
            stdin.buffer = io.BytesIO(text)
            helper.main()

    def test_post_tool_success_and_failure_are_only_working_resume_metadata(self):
        for event, mapped in (("PostToolUse", "post_tool_use"), ("PostToolUseFailure", "post_tool_use_failure")):
            raw = {"session_id": "s", "hook_event_name": event, "tool_response": "private", "error": "private", "tool_input": {"secret": "private"}}
            body = helper.payload("claude-code", event, "epoch", raw, {"CCIE_PANE_ID": "p", "CCIE_PTY_GENERATION": "g"})
            self.assertEqual(body["state"], "working")
            self.assertEqual(body["companion"]["event"], mapped)
            self.assertNotIn("private", str(body))

    def test_codex_only_completion_and_ignores_response(self):
        env = {"CCIE_PANE_ID": "p", "CCIE_PTY_GENERATION": "g"}
        raw = {"type": "agent-turn-complete", "thread-id": "thread", "last-assistant-message": "secret"}
        body = helper.payload("codex", "notify", "e", raw, env)
        self.assertEqual(body["companion"]["event"], "codex_turn_complete")
        self.assertEqual(body["state"], "waiting")
        self.assertNotIn("secret", str(body))
        raw["type"] = "approval-request"
        self.assertIsNone(helper.payload("codex", "notify", "e", raw, env))


if __name__ == "__main__":
    unittest.main()
