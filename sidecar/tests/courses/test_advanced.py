"""Advanced extraction at the inherited-FD worker seam; synthetic documents only."""
import hashlib
from io import BytesIO
import json
import os
from pathlib import Path
import subprocess
import sys

try:
    import pytest
except ModuleNotFoundError as error:
    if error.name != "pytest":
        raise
else:
    pytestmark = pytest.mark.skipif(
        "CCIE_COURSE_TEST_MODEL_DIR" not in os.environ,
        reason="Optional advanced extraction acceptance requires courses extras and CCIE_COURSE_TEST_MODEL_DIR",
    )

SOURCE = Path(__file__).resolve().parents[2] / "src"
COMMAND = [sys.executable, "-I", "-B", "-u", "-c",
           "import sys,runpy;sys.path.insert(0,sys.argv[1]);"
           "runpy.run_module('ccie_sidecar.courses.worker',run_name='__main__')", str(SOURCE)]


def run_worker(tmp_path, data, kind, *, modelroot=None, digest=None, caps=True, output_data=b"", audit_network=False):
    source, output = tmp_path / "input", tmp_path / "output"
    source.write_bytes(data)
    output.write_bytes(output_data)
    request = dict(protocol=1, job_id="job", task_id="task", attempt=1, operation="extract_docling",
                   source=dict(path=str(source), kind=kind, sha256=digest or hashlib.sha256(data).hexdigest()),
                   output_path=str(output))
    descriptors = [os.open(source, os.O_RDONLY), os.open(output, os.O_RDWR)]
    env = {"LC_ALL": "C"}
    if caps:
        env.update(CCIE_COURSE_INPUT_FD=str(descriptors[0]), CCIE_COURSE_OUTPUT_FD=str(descriptors[1]))
    if modelroot:
        env["CCIE_COURSE_DOCLING_MODEL_DIR"] = str(modelroot)
    command = COMMAND
    if audit_network:
        command = COMMAND[:5] + [
            "import sys,runpy;events=[];"
            "sys.addaudithook(lambda event,args:events.append(event) if event in "
            "{'socket.connect','socket.connect_ex','socket.getaddrinfo','socket.sendto'} else None);"
            "sys.path.insert(0,sys.argv[1]);"
            "runpy.run_module('ccie_sidecar.courses.worker',run_name='__main__');"
            "assert not events, 'Network access attempted'", str(SOURCE)]
    try:
        result = subprocess.run(command, input=json.dumps(request).encode() + b"\n",
                                capture_output=True, cwd=tmp_path, timeout=180,
                                env=env, pass_fds=descriptors)
    finally:
        for fd in descriptors:
            os.close(fd)
    assert result.returncode == 0, result.stderr
    assert result.stderr == b"", result.stderr
    reply = json.loads(result.stdout)
    assert str(tmp_path) not in str(reply)
    if output_data:
        assert output.read_bytes() == output_data
        rows = []
    else:
        rows = [json.loads(line) for line in output.read_bytes().splitlines()]
    if reply["type"] == "error":
        assert rows == []
    return reply, rows


def test_docx_heading_and_table(tmp_path):
    from docx import Document
    doc = Document()
    doc.add_heading("Routing", 1)
    doc.add_paragraph("OSPF adjacency")
    table = doc.add_table(rows=2, cols=2)
    for row, values in zip(table.rows, [("Port", "State"), ("Gi1", "up")]):
        for cell, value in zip(row.cells, values):
            cell.text = value
    data = BytesIO()
    doc.save(data)
    reply, rows = run_worker(tmp_path, data.getvalue(), "docx")
    assert reply["type"] == "completed", reply
    assert reply["result"]["extractor_version"] == "docling-2.150.1-v1"
    assert any(row["text"] == "OSPF adjacency" and row["locator"]["heading"] == "Routing" for row in rows)
    assert any("Gi1" in row["text"] and "|" in row["text"] for row in rows)


def test_slides_and_sheets_preserve_empty_units(tmp_path):
    from pptx import Presentation
    from openpyxl import Workbook
    deck = Presentation()
    slide = deck.slides.add_slide(deck.slide_layouts[6])
    slide.shapes.add_textbox(0, 0, 3000000, 1000000).text = "BGP neighbors"
    deck.slides.add_slide(deck.slide_layouts[6])
    data = BytesIO()
    deck.save(data)
    reply, rows = run_worker(tmp_path, data.getvalue(), "pptx")
    assert reply["type"] == "completed", reply
    assert reply["result"]["units"] == 2
    assert any(r["text"] == "BGP neighbors" and r["locator"] == {"kind": "slide", "slide": 1} for r in rows)
    assert any(r["status"] == "no_text" and r["locator"]["slide"] == 2 for r in rows)
    book = Workbook()
    book.active.title = "Ports"
    book.active.append(["Interface", "Status"])
    book.active.append(["Gi1", "up"])
    book.active["C2"] = "=1+1"
    book.create_sheet("Empty")
    data = BytesIO()
    book.save(data)
    reply, rows = run_worker(tmp_path, data.getvalue(), "xlsx")
    assert reply["type"] == "completed", reply
    assert reply["result"]["units"] == 2
    assert "spreadsheet_formulas_not_evaluated" in reply["result"]["warnings"]
    assert any("Gi1" in r["text"] and r["locator"] == {"kind": "sheet", "index": 1, "name": "Ports"} for r in rows)
    assert any(r["status"] == "no_text" and r["locator"] == {"kind": "sheet", "index": 2, "name": "Empty"} for r in rows)


def digital_pdf(table=False):
    content = b"BT /F1 20 Tf 50 740 Td (Routing fundamentals) Tj ET\n"
    if table:
        content += b"0.5 w 50 600 m 450 600 l S 50 560 m 450 560 l S 50 520 m 450 520 l S 50 600 m 50 520 l S 250 600 m 250 520 l S 450 600 m 450 520 l S\n"
        for x, y, text in [(60, 575, b"Port"), (260, 575, b"State"), (60, 535, b"Gi1"), (260, 535, b"up")]:
            content += b"BT /F1 16 Tf " + str(x).encode() + b" " + str(y).encode() + b" Td (" + text + b") Tj ET\n"
    objects = [b'<< /Type /Catalog /Pages 2 0 R >>',
               b'<< /Type /Pages /Kids [3 0 R 6 0 R] /Count 2 >>',
               b'<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>',
               b'<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>',
               b'<< /Length ' + str(len(content)).encode() + b' >>\nstream\n' + content + b'endstream',
               b'<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << >> >>']
    result = b'%PDF-1.4\n'
    offsets = []
    for index, obj in enumerate(objects, 1):
        offsets.append(len(result))
        result += str(index).encode() + b' 0 obj\n' + obj + b'\nendobj\n'
    xref = len(result)
    result += b'xref\n0 7\n0000000000 65535 f \n'
    result += b''.join(f'{offset:010d} 00000 n \n'.encode() for offset in offsets)
    return result + b'trailer\n<< /Size 7 /Root 1 0 R >>\nstartxref\n' + str(xref).encode() + b'\n%%EOF\n'


def trusted_models():
    value = os.environ.get("CCIE_COURSE_TEST_MODEL_DIR")
    if not value:
        raise AssertionError("Set CCIE_COURSE_TEST_MODEL_DIR to the verified private model root")
    return Path(value)


def test_pdf_digital_and_raster_ocr(tmp_path):
    from PIL import Image, ImageDraw, ImageFont
    root = trusted_models()
    reply, rows = run_worker(tmp_path, digital_pdf(), "pdf", modelroot=root)
    assert reply["type"] == "completed", reply
    assert reply["result"]["units"] == 2
    assert any("Routing fundamentals" in r["text"] and r["locator"] == {"kind": "pdf", "page": 1} for r in rows)
    assert any(r["status"] == "no_text" and r["locator"] == {"kind": "pdf", "page": 2} for r in rows)
    image = Image.new("RGB", (1400, 600), "white")
    font = ImageFont.truetype("/System/Library/Fonts/Supplemental/Arial.ttf", 64) if sys.platform == "darwin" else ImageFont.truetype("DejaVuSans.ttf", 64)
    ImageDraw.Draw(image).text((80, 150), "OSPF routing protocol", fill="black", font=font)
    data = BytesIO()
    image.save(data, format="PDF", resolution=150)
    reply, rows = run_worker(tmp_path, data.getvalue(), "pdf", modelroot=root)
    assert reply["type"] == "completed", reply
    assert any("OSPF" in r["text"] and "routing" in r["text"] for r in rows), rows
    assert all(r["locator"] == {"kind": "pdf", "page": 1} for r in rows)


def test_pdf_table_is_explicitly_unavailable_not_fake_structured(tmp_path):
    reply, rows = run_worker(tmp_path, digital_pdf(table=True), "pdf", modelroot=trusted_models())
    assert reply["type"] == "completed", reply
    assert "unstructured_tables" in reply["result"]["warnings"], (reply, rows)
    assert any(r["status"] == "no_text" and r["locator"] == {"kind": "pdf", "page": 1} for r in rows)
    assert any("Routing fundamentals" in r["text"] for r in rows)
    assert all("|" not in r["text"] for r in rows)
    assert any(r["text"] == "Port" for r in rows)


def test_hash_fd_empty_output_and_missing_models_fail_closed(tmp_path):
    data = digital_pdf()
    for kwargs, code in [({"digest": "0" * 64}, "hash"), ({"caps": False}, "file"),
                         ({"output_data": b"existing"}, "file"), ({}, "assets"),
                         ({"modelroot": tmp_path / "missing"}, "assets")]:
        reply, _ = run_worker(tmp_path, data, "pdf", **kwargs)
        assert reply["type"] == "error" and reply["error"]["code"] == code, reply


def test_archive_traversal_external_and_expansion_fail_closed(tmp_path):
    import zipfile
    for member, content, code in [("../escape", b"x", "archive"),
        ("word/_rels/document.xml.rels", b'<Relationships><Relationship TargetMode="External" Target="https://invalid.example/"/></Relationships>', "archive"),
        ("word/document.xml", b"x" * (64 * 1024 * 1024 + 1), "archive")]:
        data = BytesIO()
        with zipfile.ZipFile(data, "w", compression=zipfile.ZIP_DEFLATED) as archive:
            archive.writestr(member, content)
        reply, _ = run_worker(tmp_path, data.getvalue(), "docx")
        assert reply["type"] == "error" and reply["error"]["code"] == code, reply


def test_mapping_multipage_provenance_and_missing_provenance():
    sys.path.insert(0, str(SOURCE))
    from ccie_sidecar.courses.advanced import map_document
    from ccie_sidecar.courses.extract import Inventory, ExtractionError
    from docling_core.types.doc import DoclingDocument, DocItemLabel, ProvenanceItem, BoundingBox, TableData
    doc = DoclingDocument(name="fixture")
    def prov(page):
        return ProvenanceItem(page_no=page, bbox=BoundingBox(l=0, t=0, r=10, b=10), charspan=(0, 4))
    item = doc.add_text(label=DocItemLabel.TEXT, text="Spans pages", prov=prov(3))
    item.prov.extend([prov(1), prov(3)])
    out = BytesIO()
    inventory = Inventory(out)
    map_document(doc, "pdf", inventory, [None] * 3, set())
    rows = [json.loads(line) for line in out.getvalue().splitlines()]
    assert rows[0]["locator"] == {"kind": "pdf_pages", "pages": [1, 3]}
    assert rows[1]["locator"] == {"kind": "pdf", "page": 2} and rows[1]["status"] == "no_text"
    table = doc.add_table(data=TableData(num_rows=0, num_cols=0), prov=prov(1))
    table.prov.extend([prov(2), prov(2)])
    out = BytesIO()
    warnings = set()
    map_document(doc, "pdf", Inventory(out), [None] * 3, warnings)
    rows = [json.loads(line) for line in out.getvalue().splitlines()]
    assert warnings == {"unstructured_tables"}
    assert [row["locator"] for row in rows if row["status"] == "no_text"] == [
        {"kind": "pdf", "page": 1}, {"kind": "pdf", "page": 2}]
    item.prov.clear()
    try:
        map_document(doc, "pdf", Inventory(BytesIO()), [None] * 3, set())
        raise AssertionError("missing provenance accepted")
    except ExtractionError as error:
        assert error.code == "structure"


def test_archive_entry_count_and_encryption_fail_closed(tmp_path):
    import zipfile
    data = BytesIO()
    with zipfile.ZipFile(data, "w") as archive:
        for index in range(10001):
            archive.writestr(f"part{index}", b"")
    reply, _ = run_worker(tmp_path, data.getvalue(), "docx")
    assert reply["type"] == "error" and reply["error"]["code"] == "limit", reply
    data = BytesIO()
    with zipfile.ZipFile(data, "w") as archive:
        archive.writestr("word/document.xml", b"<document/>")
    encrypted = bytearray(data.getvalue())
    encrypted[6] |= 1
    encrypted[encrypted.index(b"PK\x01\x02") + 8] |= 1
    reply, _ = run_worker(tmp_path, bytes(encrypted), "docx")
    assert reply["type"] == "error" and reply["error"]["code"] == "archive", reply


def test_corrupt_model_config_and_ocr_fail_before_conversion(tmp_path):
    root = trusted_models()
    stage = tmp_path / "models"
    stage.mkdir()
    for subdir in ("docling-project--docling-layout-heron", "ocr"):
        (stage / subdir).mkdir()
        for source in (root / subdir).iterdir():
            (stage / subdir / source.name).symlink_to(source.resolve())
    config = stage / "docling-project--docling-layout-heron" / "config.json"
    config.unlink()
    config.write_bytes(b"{}")
    reply, _ = run_worker(tmp_path, digital_pdf(), "pdf", modelroot=stage)
    assert reply["type"] == "error" and reply["error"]["code"] == "assets", reply
    config.unlink()
    config.symlink_to((root / "docling-project--docling-layout-heron" / "config.json").resolve())
    weight = stage / "ocr" / "PP-OCRv6_rec_small.onnx"
    weight.unlink()
    weight.write_bytes(b"corrupt")
    reply, _ = run_worker(tmp_path, digital_pdf(), "pdf", modelroot=stage)
    assert reply["type"] == "error" and reply["error"]["code"] == "assets", reply


def test_text_caps_and_utf8_sections_do_not_truncate():
    sys.path.insert(0, str(SOURCE))
    from ccie_sidecar.courses.advanced import map_document
    from ccie_sidecar.courses.extract import Inventory, ExtractionError, MAX_TEXT
    from docling_core.types.doc import DoclingDocument, DocItemLabel
    doc = DoclingDocument(name="fixture")
    text = "é" * 40000
    item = doc.add_text(label=DocItemLabel.TEXT, text=text)
    out = BytesIO()
    map_document(doc, "docx", Inventory(out), [], set())
    rows = [json.loads(line) for line in out.getvalue().splitlines()]
    assert "".join(row["text"] for row in rows) == text
    assert all(len(row["text"].encode()) <= 32768 for row in rows)
    item.text = "x" * (MAX_TEXT + 1)
    try:
        map_document(doc, "docx", Inventory(BytesIO()), [], set())
        raise AssertionError("oversized text accepted")
    except ExtractionError as error:
        assert error.code == "limit"
    # JSON escaping can exceed the 32 MiB output cap before the 16 MiB
    # source-text cap. Exercise the actual serializer, not a patched ceiling.
    item.text = "content " + "\x01" * (6 * 1024 * 1024)
    try:
        map_document(doc, "docx", Inventory(BytesIO()), [], set())
        raise AssertionError("oversized NDJSON accepted")
    except ExtractionError as error:
        assert error.code == "limit"


def test_no_meaningful_text_fails(tmp_path):
    from docx import Document
    doc = Document()
    data = BytesIO()
    doc.save(data)
    reply, _ = run_worker(tmp_path, data.getvalue(), "docx")
    assert reply["type"] == "error" and reply["error"]["code"] in {"empty", "structure"}, reply


def test_office_web_hyperlinks_are_inert_text_without_network(tmp_path):
    from docx import Document
    from docx.oxml import OxmlElement
    from docx.oxml.ns import qn
    from docx.opc.constants import RELATIONSHIP_TYPE
    from pptx import Presentation
    doc = Document()
    paragraph = doc.add_paragraph("See ")
    relation = paragraph.part.relate_to("https://example.invalid/reference", RELATIONSHIP_TYPE.HYPERLINK, is_external=True)
    link = OxmlElement("w:hyperlink")
    link.set(qn("r:id"), relation)
    run = OxmlElement("w:r")
    text = OxmlElement("w:t")
    text.text = "Routing reference"
    run.append(text)
    link.append(run)
    paragraph._p.append(link)
    data = BytesIO()
    doc.save(data)
    reply, rows = run_worker(tmp_path, data.getvalue(), "docx", audit_network=True)
    assert reply["type"] == "completed", reply
    assert any("Routing reference" in row["text"] for row in rows)
    assert all("example.invalid" not in row["text"] for row in rows)
    deck = Presentation()
    slide = deck.slides.add_slide(deck.slide_layouts[6])
    box = slide.shapes.add_textbox(0, 0, 4000000, 1000000)
    run = box.text_frame.paragraphs[0].add_run()
    run.text = "Routing reference"
    run.hyperlink.address = "https://example.invalid/reference"
    data = BytesIO()
    deck.save(data)
    reply, rows = run_worker(tmp_path, data.getvalue(), "pptx", audit_network=True)
    assert reply["type"] == "completed", reply
    assert any("Routing reference" in row["text"] for row in rows)
    assert all("example.invalid" not in row["text"] for row in rows)
    import zipfile
    data = BytesIO()
    with zipfile.ZipFile(data, "w") as archive:
        archive.writestr("word/_rels/document.xml.rels", '<Relationships><Relationship Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" TargetMode="External" Target="https://example.invalid/image.png"/></Relationships>')
    reply, _ = run_worker(tmp_path, data.getvalue(), "docx", audit_network=True)
    assert reply["type"] == "error" and reply["error"]["code"] == "archive", reply


def main():
    # Standalone runner deliberately needs no pytest in the optional dependency env.
    import tempfile
    import time
    for name, test in list(globals().items()):
        if name.startswith("test_"):
            started = time.monotonic()
            with tempfile.TemporaryDirectory(prefix="course-advanced-test-") as directory:
                if test.__code__.co_argcount:
                    test(Path(directory))
                else:
                    test()
            print(f"{name}: PASS ({time.monotonic() - started:.2f}s)", flush=True)
    import resource
    import importlib.metadata
    print("Runtime:", sys.version.split()[0], sys.platform,
          {name: importlib.metadata.version(name) for name in ("docling", "docling-core", "torch", "transformers", "onnxruntime", "rapidocr")})
    print("Maximum child ru_maxrss:", resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss,
          "bytes" if sys.platform == "darwin" else "KiB", "(observed, not a hard RSS ceiling)")


if __name__ == "__main__":
    main()
