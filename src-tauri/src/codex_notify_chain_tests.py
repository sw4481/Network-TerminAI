"""Disk-light subprocess regression for the embedded generated chain body."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from http.server import BaseHTTPRequestHandler, HTTPServer

CHAIN = Path(__file__).with_name('codex_notify_chain.py').read_text()
HELPER = Path(__file__).with_name('agent_hook_helper.py').read_text()


class ChainTest(unittest.TestCase):
    def test_stalled_callback_has_total_deadline_before_original_exec(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            script = root / 'chain.py'
            script.write_text('CALLBACK = "import time; time.sleep(5)"\nCALLBACK_ARGV = ["helper"]\n' + CHAIN)
            original = root / 'original.py'
            original.write_text('import sys\nassert sys.argv[1:] == ["exact payload"]\nsys.exit(23)\n')
            start = time.monotonic()
            result = subprocess.run([sys.executable, '-I', str(script), '--', sys.executable, str(original), 'exact payload'], capture_output=True, timeout=8)
            self.assertEqual(result.returncode, 23)
            self.assertLess(time.monotonic() - start, 4.5)

    def test_original_argv_status_and_callback_failure(self):
        received = []

        class Handler(BaseHTTPRequestHandler):
            def do_POST(self):
                received.append(json.loads(self.rfile.read(int(self.headers['Content-Length']))))
                self.send_response(200)
                self.end_headers()

            def log_message(self, *args):
                pass

        server = HTTPServer(('127.0.0.1', 0), Handler)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            with tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                original = root / 'original.py'
                original.write_text('import json,sys\nfrom pathlib import Path\nPath(sys.argv[1]).write_text(json.dumps(sys.argv[2:]))\nsys.exit(23)\n')
                raw = '{"type":"agent-turn-complete","thread-id":"session","text":"quotes \\\" and unicode λ"}'
                fixed = ['', 'space arg', '$(not a shell)', 'λ']
                for callback, epoch in ((HELPER, 'first'), (HELPER, 'rotated'), ('raise RuntimeError("callback failure")', 'rotated')):
                    script = root / 'chain.py'
                    script.write_text('CALLBACK = ' + json.dumps(callback) + '\nCALLBACK_ARGV = ' + json.dumps(['helper', str(server.server_port), 'test-token', epoch, 'codex', 'notify']) + '\n' + CHAIN)
                    command = [sys.executable, '-I', str(script), '--']
                    output = root / 'argv.json'
                    result = subprocess.run(command + [sys.executable, str(original), str(output)] + fixed + [raw], env={**os.environ, 'CCIE_PANE_ID': 'pane', 'CCIE_PTY_GENERATION': 'generation'}, capture_output=True)
                    self.assertEqual(result.returncode, 23)
                    self.assertEqual(json.loads(output.read_text()), fixed + [raw])
                self.assertEqual([body['companion']['epoch'] for body in received], ['first', 'rotated'])
        finally:
            server.shutdown()
            server.server_close()
            thread.join()


if __name__ == '__main__':
    unittest.main()
