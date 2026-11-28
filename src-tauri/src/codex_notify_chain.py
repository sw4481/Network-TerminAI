"""Generated asset prepends CALLBACK (source) and CALLBACK_ARGV (fixed argv).

Invoke with Python -I <asset> -- <original notify argv...> <Codex JSON>.
The original program is exec'd, without a shell or timeout, after the bounded
best-effort callback. Do not run this source template without its fixed header.
"""
import json
import os
import subprocess
import sys

original = sys.argv[2:]
payload = sys.argv[-1:]
try:
    # A socket timeout is not a total deadline (a peer can drip response bytes).
    # Keep callback source, credentials and payload off the child command line.
    subprocess.run(
        [sys.executable, "-I", "-c", 'import json,sys; source,args=json.load(sys.stdin); sys.argv=args; exec(source, {"__name__": "__main__"})'],
        input=json.dumps([CALLBACK, CALLBACK_ARGV + payload]).encode("utf-8"),
        timeout=3,
        check=False,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
except BaseException:
    pass
os.execvp(original[0], original)
