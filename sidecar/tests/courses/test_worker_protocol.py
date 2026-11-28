"""Exercise the courses worker only through its public stdin/stdout protocol."""
import json
from pathlib import Path
import select
import subprocess
import sys


SOURCE = Path(__file__).resolve().parents[2] / "src"
COMMAND = [sys.executable, "-I", "-B", "-u", "-c", (
    "import runpy,sys; sys.path.insert(0,sys.argv[1]); "
    "runpy.run_module('ccie_sidecar.courses.worker',run_name='__main__')"
), str(SOURCE)]
REQUEST = dict(protocol=1, job_id="job-1", task_id="task_1", attempt=1, operation="probe")


def frame(request):
    return json.dumps(request).encode() + b"\n"


def run(data):
    result = subprocess.run(COMMAND, input=data, capture_output=True, timeout=5)
    assert result.returncode == 0, result.stderr.decode(errors="replace")
    assert result.stderr == b""
    assert all(len(line) + 1 <= 65536 for line in result.stdout.splitlines())
    return [json.loads(line) for line in result.stdout.splitlines()]


def assert_error(reply, code):
    assert set(reply) == {"protocol", "job_id", "task_id", "attempt", "type", "error"}
    assert reply["protocol"] == 1
    assert reply["type"] == "error"
    assert reply["error"] == {"code": code, "message": {
        "protocol": "Invalid worker request.",
        "operation": "Unsupported worker operation.",
        "limit": "Worker frame exceeds limit.",
    }[code]}


def test_rejects_invalid_requests_and_continues():
    invalid = [b"not-json\n", b"[]\n", b"\xff\n",
               b'{"protocol":1,"protocol":1}\n', b'{"x":NaN}\n',
               b"[" * 2000 + b"]" * 2000 + b"\n",
               b"{\"attempt\":" + b"9" * 5000 + b"}\n"]
    for key, value in [("unknown", "secret"), ("protocol", True), ("protocol", 1.0),
                       ("attempt", True), ("attempt", 0), ("attempt", 2147483648),
                       ("attempt", 1.0), ("job_id", "é"), ("task_id", "a" * 129),
                       ("job_id", ""), ("task_id", ["secret"])]:
        invalid.append(frame({**REQUEST, key: value}))
    invalid.append(frame({k: v for k, v in REQUEST.items() if k != "operation"}))
    replies = run(b"".join(invalid) + frame({**REQUEST, "operation": "generate"}) + frame(REQUEST))
    for reply in replies[:-2]:
        assert_error(reply, "protocol")
    assert_error(replies[-2], "operation")
    assert replies[-1]["type"] == "completed"
    assert replies[10]["attempt"] is None
    assert replies[14]["job_id"] is None
    assert replies[17]["task_id"] is None
    assert len(replies) == len(invalid) + 2
    for key in REQUEST:
        assert_error(run(frame({k: v for k, v in REQUEST.items() if k != key}))[0], "protocol")
    duplicate = frame(REQUEST)[:-2] + b',"job_id":"other"}\n'
    assert_error(run(duplicate)[0], "protocol")
    assert run(duplicate)[0]["job_id"] is None


def test_frame_limits_truncation_and_byte_counting():
    base = frame(REQUEST)
    exact = base[:-1] + b" " * (65536 - len(base)) + b"\n"
    assert run(exact)[0]["type"] == "completed"
    for data, code in [(exact[:-1] + b" \n" + base, "limit"),
                       (b"x" * 65537 + b"\n" + base, "limit"),
                       (base[:-1], "protocol"), (b"x" * 65536, "protocol"),
                       (b'"' + "é".encode() * 33000 + b'"\n' + base, "limit")]:
        replies = run(data)
        assert len(replies) == 1
        assert_error(replies[0], code)
    # An over-limit unterminated frame must not wait for the sender's EOF.
    with subprocess.Popen(COMMAND, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          stderr=subprocess.PIPE) as process:
        try:
            process.stdin.write(b"x" * 65537)
            process.stdin.flush()
            process.wait(timeout=5)
            assert_error(json.loads(process.stdout.readline()), "limit")
        finally:
            if process.poll() is None:
                process.kill()


def test_sequential_requests_reply_without_waiting_for_eof():
    with subprocess.Popen(COMMAND, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          stderr=subprocess.PIPE) as process:
        try:
            assert not select.select([process.stdout], [], [], 0.05)[0]
            for attempt in (1, 2):
                process.stdin.write(frame({**REQUEST, "attempt": attempt}))
                process.stdin.flush()
                assert select.select([process.stdout], [], [], 5)[0], "Worker did not flush a reply"
                reply = json.loads(process.stdout.readline(65537))
                assert reply["type"] == "completed"
                assert reply["attempt"] == attempt
            process.stdin.close()
            process.wait(timeout=5)
            assert process.returncode == 0
            assert process.stdout.read() == b""
            assert process.stderr.read() == b""
        finally:
            if process.poll() is None:
                process.kill()


def test_probe_and_clean_eof():
    assert run(b"") == []
    boundary = {**REQUEST, "job_id": "A" * 128, "task_id": "_-0", "attempt": 2147483647}
    assert run(frame(boundary))[0]["attempt"] == 2147483647
    assert len(run(frame(REQUEST) + frame(REQUEST))) == 2
    package_command = [part.replace("ccie_sidecar.courses.worker", "ccie_sidecar.courses") for part in COMMAND]
    package = subprocess.run(package_command, input=frame(REQUEST), capture_output=True, timeout=5)
    assert package.returncode == 0
    assert package.stderr == b""
    assert json.loads(package.stdout)["type"] == "completed"
    assert run(frame(REQUEST)) == [dict(
        protocol=1, job_id="job-1", task_id="task_1", attempt=1,
        type="completed", result=dict(worker="courses", operations=["probe"]),
    )]
