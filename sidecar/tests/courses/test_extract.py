"""Real isolated worker protocol and file-artifact seams (no provider calls)."""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys

SOURCE = Path(__file__).resolve().parents[2] / "src"
COMMAND = [sys.executable, "-I", "-B", "-u", "-c",
           "import sys,runpy;sys.path.insert(0,sys.argv[1]);"
           "runpy.run_module('ccie_sidecar.courses.worker',run_name='__main__')", str(SOURCE)]


def extract(tmp_path, data, kind="txt", change=None, *, caps=True, cap_input=None, cap_output=None,
            command=COMMAND):
    source = tmp_path / "input"
    output = tmp_path / "output"
    source.write_bytes(data)
    output.write_bytes(b"")
    request = dict(protocol=1, job_id="job", task_id="task", attempt=1, operation="extract",
                   source=dict(path=str(source), kind=kind, sha256=hashlib.sha256(data).hexdigest()),
                   output_path=str(output))
    if change:
        change(request)
    descriptors = []
    env = {"LC_ALL": "C"}
    try:
        if caps:
            descriptors = [os.open(cap_input or source, os.O_RDONLY | os.O_NONBLOCK),
                           os.open(cap_output or output, os.O_RDWR | os.O_NONBLOCK)]
            env.update(CCIE_COURSE_INPUT_FD=str(descriptors[0]), CCIE_COURSE_OUTPUT_FD=str(descriptors[1]))
        result = subprocess.run(command, input=json.dumps(request).encode() + b"\n",
                                capture_output=True, cwd=tmp_path, timeout=15,
                                env=env, pass_fds=descriptors)
    finally:
        for descriptor in descriptors:
            os.close(descriptor)
    assert result.returncode == 0, result.stderr
    assert result.stderr == b""
    reply = json.loads(result.stdout)
    rows = [json.loads(line) for line in output.read_bytes().splitlines()]
    if reply["type"] == "completed":
        assert [r["ordinal"] for r in rows] == list(range(len(rows)))
        assert reply["result"]["sections"] == len(rows)
        assert reply["result"]["text_bytes"] == sum(len(r["text"].encode()) for r in rows)
        assert all(len(r["text"].encode()) <= 32768 for r in rows)
    else:
        assert set(reply["error"]) == {"code", "message"}
        assert str(tmp_path) not in str(reply)
        assert rows == []
    return reply, rows


def test_text_lines_and_utf8_chunks_are_lossless(tmp_path):
    text = "first\n" + "é" * 40000 + "\nlast\n"
    reply, rows = extract(tmp_path, text.encode(), "md")
    assert reply["type"] == "completed"
    assert reply["result"]["units"] == 3
    assert "".join(row["text"] for row in rows) == text
    assert rows[0]["locator"] == dict(kind="lines", start=1, end=1)
    assert rows[-1]["locator"] == dict(kind="lines", start=2, end=3)
    assert all(row["status"] == "ready" for row in rows)


def pdf_bytes(encrypted=False, pages=2, digital_text=b"Digital first page"):
    from io import BytesIO
    from pypdf import PdfWriter
    from pypdf.generic import DecodedStreamObject, DictionaryObject, NameObject, NumberObject
    writer = PdfWriter()
    for number in range(pages):
        page = writer.add_blank_page(width=100, height=100)
        content = DecodedStreamObject()
        if number == 0:
            font = DictionaryObject({NameObject("/Type"): NameObject("/Font"),
                                     NameObject("/Subtype"): NameObject("/Type1"),
                                     NameObject("/BaseFont"): NameObject("/Helvetica")})
            page[NameObject("/Resources")] = DictionaryObject({NameObject("/Font"):
                DictionaryObject({NameObject("/F1"): writer._add_object(font)})})
            content.set_data(b"BT /F1 12 Tf 10 50 Td (" + digital_text + b") Tj ET")
        else:
            # Actual image-only page, not an OCR stub or synthetic text response.
            image = DecodedStreamObject()
            image.set_data(b"\xff\xff\xff")
            image.update({NameObject("/Type"): NameObject("/XObject"),
                          NameObject("/Subtype"): NameObject("/Image"),
                          NameObject("/Width"): NumberObject(1), NameObject("/Height"): NumberObject(1),
                          NameObject("/ColorSpace"): NameObject("/DeviceRGB"),
                          NameObject("/BitsPerComponent"): NumberObject(8)})
            page[NameObject("/Resources")] = DictionaryObject({NameObject("/XObject"):
                DictionaryObject({NameObject("/Im0"): writer._add_object(image)})})
            content.set_data(b"q 50 0 0 50 0 0 cm /Im0 Do Q")
        page[NameObject("/Contents")] = writer._add_object(content)
    if encrypted:
        writer.encrypt("private")
    output = BytesIO()
    writer.write(output)
    return output.getvalue()


def test_pdf_physical_pages_and_no_fake_ocr(tmp_path):
    reply, rows = extract(tmp_path, pdf_bytes(), "pdf")
    assert reply["type"] == "completed"
    assert reply["result"] == dict(sections=2, text_bytes=18, no_text=1, units=2)
    assert rows == [dict(ordinal=0, locator=dict(kind="pdf", page=1), status="ready", text="Digital first page"),
                    dict(ordinal=1, locator=dict(kind="pdf", page=2), status="no_text", text="")]


def test_html_heading_blocks_ignore_active_content_and_resources(tmp_path):
    data = b'''<html><head><title>omit</title><style>omit</style></head><body>
    <h1>Routing &amp; switching</h1><p>hello <b>world</b></p>
    <script>open('/bad','w');fetch('http://127.0.0.1/')</script>
    <style>omit</style><img src="http://127.0.0.1:1/not-fetched">
    <h2>Next</h2><p>Last</p></body></html>'''
    reply, rows = extract(tmp_path, data, "html")
    assert reply["type"] == "completed"
    assert [row["text"] for row in rows] == ["Routing & switching", "hello world", "Next", "Last"]
    assert [row["locator"] for row in rows] == [
        dict(kind="html", block=1, heading="Routing & switching"),
        dict(kind="html", block=2, heading="Routing & switching"),
        dict(kind="html", block=3, heading="Next"), dict(kind="html", block=4, heading="Next")]


def test_html_oversize_heading_omits_only_metadata_not_body(tmp_path):
    heading = "é" * 30000
    reply, rows = extract(tmp_path, ("<h1>" + heading + "</h1><p>next</p>").encode(), "html")
    assert reply["type"] == "completed"
    assert "".join(row["text"] for row in rows) == heading + "next"
    assert all(row["locator"]["heading"] is None for row in rows)
    assert [row["locator"]["block"] for row in rows] == [1, 1, 2]


def test_rejects_unsupported_bad_pdf_encrypted_and_invalid_text(tmp_path):
    for data, kind, code in [(b"text", "docx", "operation"), (b"not-pdf", "pdf", "pdf"),
                             (b"%PDF-1.7\ninvalid", "pdf", "pdf"),
                             (pdf_bytes(encrypted=True), "pdf", "encrypted"),
                             (b"\xff", "txt", "text"), (b"a\x00b", "md", "text"),
                             (b" \n\t", "txt", "empty"), (b"<script>text</script>", "html", "empty")]:
        reply, _ = extract(tmp_path, data, kind)
        assert reply["type"] == "error", (kind, reply)
        assert reply["error"]["code"] == code


def test_real_byte_section_page_and_output_limits(tmp_path):
    cases = [(b"x" * (16 * 1024 * 1024 + 1), "txt", None),
             (b"<p>x</p>" * 10001, "html", None),
             (b"\x01" * (6 * 1024 * 1024), "txt", None),
             (pdf_bytes(pages=2001), "pdf", None),
             (b"x", "txt", lambda r: Path(r["source"]["path"]).open("r+b").truncate(256 * 1024 * 1024 + 1))]
    for data, kind, change in cases:
        reply, _ = extract(tmp_path, data, kind, change)
        assert reply["type"] == "error"
        assert reply["error"]["code"] == "limit"


def test_file_identity_hash_symlink_fifo_and_adjacent_module(tmp_path):
    (tmp_path / "json.py").write_text("raise RuntimeError('untrusted json imported')")
    reply, _ = extract(tmp_path, b"safe")
    assert reply["type"] == "completed"
    for change, code in [
        (lambda r: r["source"].update(sha256="0" * 64), "hash"),
        (lambda r: r["source"].update(path="relative"), "protocol"),
    ]:
        reply, _ = extract(tmp_path, b"safe", change=change)
        assert reply["type"] == "error"
        assert reply["error"]["code"] == code
    # Capability validation, independent of request metadata paths.
    reply, _ = extract(tmp_path, b"safe", cap_output=tmp_path / "input")
    assert reply["type"] == "error"
    assert (tmp_path / "input").read_bytes() == b"safe"
    hardlink = tmp_path / "hardlink"
    hardlink.hardlink_to(tmp_path / "input")
    reply, _ = extract(tmp_path, b"safe", cap_output=hardlink)
    assert reply["type"] == "error"
    assert (tmp_path / "input").read_bytes() == b"safe"
    fifo = tmp_path / "fifo"
    os.mkfifo(fifo)
    reply, _ = extract(tmp_path, b"safe", cap_output=fifo)
    assert reply["type"] == "error"
    reply, _ = extract(tmp_path, b"safe", cap_input=fifo)
    assert reply["type"] == "error"
    protected = tmp_path / "protected"
    protected.write_bytes(b"do not truncate")
    reply, _ = extract(tmp_path, b"safe", cap_output=protected)
    assert reply["type"] == "error"
    assert protected.read_bytes() == b"do not truncate"


def test_request_paths_have_no_file_authority_and_hash_precedes_writes(tmp_path):
    protected = tmp_path / "protected"
    protected.write_bytes(b"do not truncate")
    reply, _ = extract(tmp_path, b"safe", caps=False,
                       change=lambda r: r.update(output_path=str(protected)))
    assert reply["type"] == "error"
    assert protected.read_bytes() == b"do not truncate"
    reply, _ = extract(tmp_path, b"safe", change=lambda r: (
        r["source"].update(sha256="0" * 64), r.update(output_path=str(protected))))
    assert reply["type"] == "error"
    assert reply["error"]["code"] == "hash"
    assert protected.read_bytes() == b"do not truncate"
    reply, rows = extract(tmp_path, b"safe", change=lambda r: r.update(output_path=str(protected)))
    assert reply["type"] == "completed"
    assert rows[0]["text"] == "safe"
    assert protected.read_bytes() == b"do not truncate"


def test_pdf_large_page_is_split_without_changing_physical_anchor(tmp_path):
    reply, rows = extract(tmp_path, pdf_bytes(pages=1, digital_text=b"x" * 70000), "pdf")
    assert reply["type"] == "completed"
    assert reply["result"] == dict(sections=3, text_bytes=70000, no_text=0, units=1)
    assert "".join(row["text"] for row in rows) == "x" * 70000
    assert all(row["locator"] == dict(kind="pdf", page=1) for row in rows)


def test_text_preflight_rejects_oversize_and_whitespace_before_line_parser(tmp_path):
    # Trusted bootstrap lowers the real bound and makes parser entry observable;
    # no imported document contributes executable code to this subprocess.
    script = ("import sys,runpy;sys.path.insert(0,sys.argv[1]);"
              "import ccie_sidecar.courses.extract as e;e.MAX_TEXT=8\n"
              "def forbidden(*args):\n raise AssertionError('line parser entered')\n"
              "e.lines_document=forbidden\n"
              "runpy.run_module('ccie_sidecar.courses.worker',run_name='__main__')")
    command = [sys.executable, "-I", "-B", "-u", "-c", script, str(SOURCE)]
    for kind in ("txt", "md"):
        for data, code in [(b"123456789", "limit"), (b" \n\t", "empty")]:
            reply, _ = extract(tmp_path, data, kind, command=command)
            assert reply["type"] == "error"
            assert reply["error"]["code"] == code


def test_extract_strict_request_fields_and_duplicate_json(tmp_path):
    for change in [lambda r: r["source"].update(extra=True),
                   lambda r: r["source"].update(sha256=True),
                   lambda r: r.update(output_path=[]),
                   lambda r: r.update(attempt=True),
                   lambda r: r.update(extra=True)]:
        reply, _ = extract(tmp_path, b"safe", change=change)
        assert reply["type"] == "error"
        assert reply["error"]["code"] == "protocol"
    result = subprocess.run(COMMAND, input=b'{"protocol":1,"protocol":1}\n',
                            capture_output=True, timeout=5)
    assert json.loads(result.stdout)["error"]["code"] == "protocol"
