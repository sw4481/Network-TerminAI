"""Parent-authorized local media; paths/config come only from inherited capabilities."""
import json
import os
from pathlib import Path
import resource
import stat
import sys

from .media import MAX_BYTES, render_selected
from .worker import MAX_REQUEST, envelope, unique_object, reject_constant


def render(request):
    fd = int(os.environ["CCIE_COURSE_MEDIA_DIR_FD"])
    meta = os.fstat(fd)
    if fd <= 2 or not stat.S_ISDIR(meta.st_mode) or meta.st_mode & 0o077:
        raise ValueError("Private directory capability required")
    os.fchdir(fd)
    os.close(fd)
    config = json.loads(os.environ.pop("CCIE_COURSE_MEDIA_CONFIG"),
                        object_pairs_hook=unique_object, parse_constant=reject_constant)
    for kind, maximum in ((resource.RLIMIT_CPU, 900), (resource.RLIMIT_FSIZE, MAX_BYTES),
                          (resource.RLIMIT_CORE, 0), (resource.RLIMIT_NOFILE, 64)):
        _, hard = resource.getrlimit(kind)
        maximum = maximum if hard == resource.RLIM_INFINITY else min(maximum, hard)
        resource.setrlimit(kind, (maximum, maximum))
    sequence = 0

    def authorize():
        nonlocal sequence
        sequence += 1
        message = dict(envelope(request), type="authorize", sequence=sequence)
        sys.stdout.write(json.dumps(message, separators=(",", ":")) + "\n")
        sys.stdout.flush()
        line = sys.stdin.buffer.readline(MAX_REQUEST + 1)
        if len(line) > MAX_REQUEST or not line.endswith(b"\n"):
            raise ValueError("Parent authorization closed")
        reply = json.loads(line, object_pairs_hook=unique_object, parse_constant=reject_constant)
        expected = dict(envelope(request), type="authorized", sequence=sequence)
        if reply != expected:
            raise ValueError("Parent authorization rejected")
        return True

    # This callback always exchanges with Rust, including cache hits and publication.
    return render_selected(True, True, request["scenes"], config, Path("."), authorize)
