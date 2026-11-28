"""Discovery only through the isolated FD-authorized worker wire protocol."""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys

SOURCE = Path(__file__).resolve().parents[2] / "src"
BOOTSTRAP = ("import sys,runpy;sys.path.insert(0,sys.argv[1]);"
             "runpy.run_module('ccie_sidecar.courses.worker',run_name='__main__');"
             "assert not any(k.split('.')[0] in {'docling','torch','transformers','pypdf'} for k in sys.modules)")
COMMAND = [sys.executable, "-I", "-B", "-u", "-c", BOOTSTRAP, str(SOURCE)]


def discover(tmp_path, data, change=None, *, caps=True, cap_output=None, encode=None, command=COMMAND):
    source, output = tmp_path / "input", tmp_path / "output"
    source.write_bytes(data)
    output.write_bytes(b"")
    request = dict(protocol=1, job_id="job", task_id="links", attempt=1,
                   operation="discover_links", source=dict(path=str(source), kind="html",
                   sha256=hashlib.sha256(data).hexdigest()), output_path=str(output))
    if change:
        change(request)
    env, descriptors = {"LC_ALL": "C"}, []
    try:
        if caps:
            descriptors.append(os.open(source, os.O_RDONLY | os.O_NONBLOCK))
            descriptors.append(os.open(cap_output or output, os.O_RDWR | os.O_NONBLOCK))
            env.update(CCIE_COURSE_INPUT_FD=str(descriptors[0]), CCIE_COURSE_OUTPUT_FD=str(descriptors[1]))
        payload = encode(request) if encode else json.dumps(request).encode() + b"\n"
        result = subprocess.run(command, input=payload, capture_output=True, env=env,
                                pass_fds=descriptors, cwd=tmp_path, timeout=10)
    finally:
        for descriptor in descriptors:
            os.close(descriptor)
    assert result.returncode == 0, result.stderr
    assert result.stderr == b""
    reply = json.loads(result.stdout)
    artifact = output.read_bytes()
    rows = [json.loads(line) for line in artifact.splitlines()]
    assert len(artifact) <= 2 * 1024 * 1024
    assert all(len(line) + 1 <= 16 * 1024 for line in artifact.splitlines())
    if reply["type"] == "completed":
        assert set(reply["result"]) == {"links", "truncated", "base_href"}
        assert reply["result"]["links"] == len(rows) <= 512
        assert type(reply["result"]["truncated"]) is bool
        assert all(set(row) == {"href"} and len(row["href"].encode()) <= 2048 for row in rows)
    else:
        assert artifact == b""
        assert str(tmp_path) not in str(reply)
    return reply, rows


def test_relative_entities_base_and_inert_links(tmp_path):
    data = b'''<head><base href="../docs/?a=1&amp;b=2"><base href="ignored"></head>
    <body><a href="chapter.html#part">Read</a><a href="?a=1&amp;b=2">Query</a>
    <a href="javascript:alert(1)">Inert</a><a href="">Self</a></body>'''
    reply, rows = discover(tmp_path, data)
    assert reply["type"] == "completed"
    assert reply["result"] == dict(links=4, truncated=False, base_href="../docs/?a=1&b=2")
    assert rows == [dict(href="chapter.html#part"), dict(href="?a=1&b=2"),
                    dict(href="javascript:alert(1)"), dict(href="")]


def test_discovery_limits_and_no_script_or_resource_execution(tmp_path):
    marker = tmp_path / "must-not-exist"
    bootstrap = ("import socket\n"
                 "def forbidden(*args,**kwargs):\n raise AssertionError('network attempted')\n"
                 "socket.socket=forbidden\n" + BOOTSTRAP + ";import resource;"
                 "assert resource.getrlimit(resource.RLIMIT_CPU)==(15,15);"
                 "assert resource.getrlimit(resource.RLIMIT_FSIZE)==(2097152,2097152)")
    command = [sys.executable, "-I", "-B", "-u", "-c", bootstrap, str(SOURCE)]
    data = (f"<script>open({str(marker)!r},'w').write('executed')</script>"
            '<img src="http://127.0.0.1/private"><a href="safe">safe</a>').encode()
    reply, rows = discover(tmp_path, data, command=command)
    assert reply["result"] == dict(links=1, truncated=False, base_href=None)
    assert rows == [dict(href="safe")]
    assert not marker.exists()


def test_hidden_nofollow_resources_and_duplicate_html_attributes(tmp_path):
    data = b'''<head><script><base href="bad"><a href="bad"></script>
    <base href="good"></head><body><base href="body-ignored">
    <style><a href="bad"></style><template><template><a href="bad"></template></template>
    <noscript><a href="bad"></noscript><script/><a href="bad"></script>
    <a href="bad" rel="external NOFOLLOW">skip</a>
    <img src="http://127.0.0.1/private"><link href="not-an-anchor"><a>missing</a>
    <a href="first" href="last">first attribute wins</a><a href>empty</a></body>'''
    reply, rows = discover(tmp_path, data)
    assert reply["result"] == dict(links=2, truncated=False, base_href="good")
    assert rows == [dict(href="first"), dict(href="")]
    # HTML permits omitting </head> before <body>; body bases are not head metadata.
    reply, rows = discover(tmp_path, b'<head><body><base href="ignored"><a href="ok">x</a>')
    assert reply["result"] == dict(links=1, truncated=False, base_href=None)
    assert rows == [dict(href="ok")]


def test_utf8_href_and_base_limits_skip_without_silent_truncation(tmp_path):
    exact, oversized = "é" * 1024, "é" * 1025
    data = (f'<head><base href="{oversized}"><base href="{exact}"><base href="ignored"></head>'
            f'<a href="{exact}">keep</a><a href="{oversized}">skip</a><a href="last">last</a>').encode()
    reply, rows = discover(tmp_path, data)
    assert reply["result"] == dict(links=2, truncated=True, base_href=exact)
    assert rows == [dict(href=exact), dict(href="last")]


def test_link_count_limit_reports_partial_discovery_explicitly(tmp_path):
    for count, truncated in [(512, False), (513, True)]:
        data = "".join(f'<a href="{i}">x</a>' for i in range(count)).encode()
        reply, rows = discover(tmp_path, data)
        assert reply["result"] == dict(links=512, truncated=truncated, base_href=None)
        assert rows[0] == dict(href="0")
        assert rows[-1] == dict(href="511")


def test_output_byte_budget_accounts_for_json_escaping(tmp_path):
    # Each raw href is only 2048 bytes, but JSON escapes inflate each row.
    reply, rows = discover(tmp_path, ('<a href="' + '\x01' * 2048 + '">x</a>').encode() * 512)
    assert reply["result"]["truncated"] is True
    assert 0 < len(rows) < 512
    assert all(row["href"] == "\x01" * 2048 for row in rows)


def test_invalid_utf8_nul_input_limit_and_empty_html(tmp_path):
    for data, code in [(b"\xff", "text"), (b"a\x00b", "text"),
                       (b" " * (8 * 1024 * 1024 + 1), "limit")]:
        reply, rows = discover(tmp_path, data)
        assert reply["type"] == "error"
        assert reply["error"]["code"] == code
        assert rows == []
    reply, rows = discover(tmp_path, b"")
    assert reply["result"] == dict(links=0, truncated=False, base_href=None)
    assert rows == []


def test_strict_wire_fields_duplicates_and_kind(tmp_path):
    for change, code in [
        (lambda r: r.update(attempt=True), "protocol"),
        (lambda r: r["source"].update(extra=True), "protocol"),
        (lambda r: r.update(output_path=[]), "protocol"),
        (lambda r: r["source"].update(sha256="not-a-hash"), "protocol"),
        (lambda r: r["source"].update(kind="pdf"), "operation"),
        (lambda r: r["source"].update(path="relative"), "protocol"),
    ]:
        reply, _ = discover(tmp_path, b'<a href="ok">x</a>', change)
        assert reply["error"]["code"] == code
    for encode in [
        lambda r: (json.dumps(r)[:-1] + ',"attempt":1}\n').encode(),
        lambda r: (json.dumps(r).replace('"kind": "html"', '"kind":"html","kind":"html"') + '\n').encode(),
    ]:
        reply, _ = discover(tmp_path, b'<a href="ok">x</a>', encode=encode)
        assert reply["error"]["code"] == "protocol"


def test_fd_authority_hash_before_writes_and_adjacent_json(tmp_path):
    (tmp_path / "json.py").write_text("raise RuntimeError('untrusted module imported')")
    protected = tmp_path / "protected"
    protected.write_bytes(b"preserve")
    data = b'<a href="authorized">x</a>'
    reply, _ = discover(tmp_path, data, lambda r: r.update(output_path=str(protected)), caps=False)
    assert reply["error"]["code"] == "file"
    assert protected.read_bytes() == b"preserve"
    reply, _ = discover(tmp_path, data, lambda r: (
        r.update(output_path=str(protected)), r["source"].update(sha256="0" * 64)))
    assert reply["error"]["code"] == "hash"
    assert protected.read_bytes() == b"preserve"
    reply, rows = discover(tmp_path, data, lambda r: (
        r.update(output_path=str(protected)), r["source"].update(path=str(protected))))
    assert reply["result"] == dict(links=1, truncated=False, base_href=None)
    assert rows == [dict(href="authorized")]
    assert protected.read_bytes() == b"preserve"
    reply, _ = discover(tmp_path, data, cap_output=protected)
    assert reply["error"]["code"] == "file"
    assert protected.read_bytes() == b"preserve"
    reply, _ = discover(tmp_path, data, cap_output=tmp_path / "input")
    assert reply["error"]["code"] == "file"
    assert (tmp_path / "input").read_bytes() == data
