"""Real optional CPU/FD-worker checks plus explicitly synthetic mapper checks.

Run with the exact optional dependency graph and CCIE_COURSE_TEST_TABLE_MODEL_DIR
pointing to a complete verified bundle. Legacy tests keep their six-file root.
No downloaded fixtures, mocked inference, or expected values derived from Docling.
"""
from io import BytesIO
import json
import os
from pathlib import Path
import sys
from xml.etree import ElementTree as ET

try:
    import pytest
except ModuleNotFoundError as error:
    if error.name != "pytest":
        raise
else:
    pytestmark = pytest.mark.skipif(
        "CCIE_COURSE_TEST_TABLE_MODEL_DIR" not in os.environ,
        reason="Optional table extraction acceptance requires courses extras and CCIE_COURSE_TEST_TABLE_MODEL_DIR (plus CCIE_COURSE_TEST_MODEL_DIR for legacy checks)",
    )

sys.path.insert(0, str(Path(__file__).resolve().parent))
from test_advanced import run_worker, trusted_models

SOURCE = Path(__file__).resolve().parents[2] / "src"
sys.path.insert(0, str(SOURCE))


def ledger_pdf(*, blank=False):
    """Hand-drawn 3-page PDF, cover then two 8x4 continuation tables.

    Repeated two-tier headers and column/row merges; optional empty numeric cell.
    The literal truth below drives drawing and assertions, never model results.
    """
    contents = [b"BT /F1 18 Tf 50 740 Td (Network capacity ledger) Tj ET\n"]
    truth = []
    for page, entries in enumerate((
        [("West", "A1", "12", "0"), ("West", "A2", "8", "2"),
         ("East", "B1", "14", "1"), ("East", "B2", "6", "" if blank else "5"),
         ("South", "C1", "20", "3"), ("South", "C2", "18", "0")],
        [("North", "D1", "22", "1"), ("North", "D2", "16", "0"),
         ("Central", "E1", "24", "4"), ("Central", "E2", "10", "2"),
         ("Coast", "F1", "26", "0"), ("Coast", "F2", "28", "1")]), 2):
        stream = f"BT /F1 16 Tf 50 740 Td (Capacity ledger - page {page}) Tj ET\n".encode()
        xs = [50, 170, 290, 410, 530]
        ys = [680 - i * 45 for i in range(9)]
        def line(x1, y1, x2, y2):
            return f"{x1} {y1} m {x2} {y2} l S\n".encode()
        for j, y in enumerate(ys):
            stream += line(xs[1] if j in (1, 3, 5, 7) else xs[0], y, xs[-1], y)
        for j, x in enumerate(xs):
            stream += line(x, ys[1] if j == 3 else ys[0], x, ys[-1])
        def text(x, y, value):
            return f"BT /F1 12 Tf {x} {y} Td ({value}) Tj ET\n".encode()
        stream += text(60, 629, "Region") + text(180, 653, "Site") + text(380, 653, "Links")
        stream += text(180, 608, "Code") + text(300, 608, "Active") + text(420, 608, "Failed")
        cells = [("Region", 0, 2, 0, 1), ("Site", 0, 1, 1, 2), ("Links", 0, 1, 2, 4),
                 ("Code", 1, 2, 1, 2), ("Active", 1, 2, 2, 3), ("Failed", 1, 2, 3, 4)]
        for i, entry in enumerate(entries):
            row = i + 2
            if i % 2 == 0:
                stream += text(60, ys[row] - 51, entry[0])
                cells.append((entry[0], row, row + 2, 0, 1))
            for col, value in enumerate(entry[1:], 1):
                if value:
                    stream += text(xs[col] + 10, ys[row] - 28, value)
                cells.append((value, row, row + 1, col, col + 1))
        truth.append((page, cells))
        contents.append(stream)
    objects = [b"<< /Type /Catalog /Pages 2 0 R >>",
               b"<< /Type /Pages /Kids [4 0 R 6 0 R 8 0 R] /Count 3 >>",
               b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>"]
    for n, content in enumerate(contents):
        objects.extend([f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents {5 + 2*n} 0 R >>".encode(),
                        b"<< /Length " + str(len(content)).encode() + b" >>\nstream\n" + content + b"endstream"])
    result = b"%PDF-1.4\n"
    offsets = []
    for i, obj in enumerate(objects, 1):
        offsets.append(len(result))
        result += str(i).encode() + b" 0 obj\n" + obj + b"\nendobj\n"
    xref = len(result)
    result += f"xref\n0 {len(objects)+1}\n0000000000 65535 f \n".encode()
    result += b"".join(f"{offset:010d} 00000 n \n".encode() for offset in offsets)
    result += f"trailer\n<< /Size {len(objects)+1} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n".encode()
    return result, truth


def html_cells(text):
    """Read actual serialized cell positions without filling holes or empty values."""
    table = ET.fromstring(text)
    occupied, cells = set(), []
    rows = table.findall("./tbody/tr")
    for r, row in enumerate(rows):
        c = 0
        for cell in row:
            while (r, c) in occupied:
                c += 1
            end_r = r + int(cell.get("rowspan", "1"))
            end_c = c + int(cell.get("colspan", "1"))
            cells.append(("".join(cell.itertext()), r, end_r, c, end_c))
            for rr in range(r, end_r):
                for cc in range(c, end_c):
                    assert (rr, cc) not in occupied
                    occupied.add((rr, cc))
            c = end_c
    assert len(rows) == 8 and occupied == {(r, c) for r in range(8) for c in range(4)}
    return cells


def complete_models():
    return Path(os.environ["CCIE_COURSE_TEST_TABLE_MODEL_DIR"])


def test_real_merged_repeated_headers_and_page_evidence(tmp_path):
    data, truth = ledger_pdf()
    reply, rows = run_worker(tmp_path, data, "pdf", modelroot=complete_models(), audit_network=True)
    assert reply["type"] == "completed", reply
    assert reply["result"]["extractor_version"] == "docling-2.150.1-tables-v2:2a7d6c924b3cd12fb99a09280ca9c33a89c5d60b93253617d2e088c1a40374d9"
    assert reply["result"]["units"] == 3
    assert "unstructured_tables" not in reply["result"].get("warnings", [])
    tables = [row for row in rows if row["text"].startswith("<table>")]
    assert len(tables) == 2, (reply, rows)
    for actual, (page, expected) in zip(tables, truth):
        assert actual["locator"] == {"kind": "pdf", "page": page}
        assert sorted(html_cells(actual["text"])) == sorted(expected)
    assert any(row["text"] == "Network capacity ledger" and row["locator"] == {"kind": "pdf", "page": 1} for row in rows)
    assert all(row["status"] == "ready" for row in rows)


def test_real_blank_cell_omission_is_unavailable_not_synthesized(tmp_path):
    # TableFormer omits B2/Failed from raw table_cells on this actual PDF.
    # Its HTML exporter would manufacture an empty cell; our mapper must not.
    data, truth = ledger_pdf(blank=True)
    reply, rows = run_worker(tmp_path, data, "pdf", modelroot=complete_models(), audit_network=True)
    assert reply["type"] == "completed", reply
    assert "unstructured_tables" in reply["result"]["warnings"]
    tables = [row for row in rows if row["text"].startswith("<table>")]
    assert len(tables) == 1 and tables[0]["locator"] == {"kind": "pdf", "page": 3}
    assert sorted(html_cells(tables[0]["text"])) == sorted(truth[1][1])
    assert any(row["status"] == "no_text" and row["locator"] == {"kind": "pdf", "page": 2} for row in rows)


def test_real_legacy_root_still_warns_without_reconstructed_tables(tmp_path):
    data, _ = ledger_pdf()
    reply, rows = run_worker(tmp_path, data, "pdf", modelroot=trusted_models(), audit_network=True)
    assert reply["type"] == "completed", reply
    assert "unstructured_tables" in reply["result"]["warnings"]
    assert not any("<table>" in row["text"] for row in rows)
    assert {row["locator"]["page"] for row in rows if row["status"] == "no_text"} == {2, 3}


def test_table_assets_missing_partial_corrupt_and_shadow_weight(tmp_path):
    from ccie_sidecar.courses.advanced import table_models
    root = tmp_path / "models"
    root.mkdir()
    assert table_models(root) is False
    source = complete_models() / "docling-project--docling-models/model_artifacts/tableformer/accurate"
    target = root / "docling-project--docling-models/model_artifacts/tableformer/accurate"
    target.mkdir(parents=True)
    for asset in source.iterdir():
        (target / asset.name).symlink_to(asset.resolve())
    assert table_models(root) is True
    from ccie_sidecar.courses.extract import ExtractionError
    config = target / "tm_config.json"
    for value in (None, b"{}", b" " * 7060):
        config.unlink()
        if value is not None:
            config.write_bytes(value)
        try:
            table_models(root)
            raise AssertionError("unverified table assets accepted")
        except ExtractionError as error:
            assert error.code == "assets"
        if value is None:
            config.symlink_to(source / "tm_config.json")
    config.unlink()
    config.symlink_to(source / "tm_config.json")
    (target / "tableformer_shadow.safetensors").write_bytes(b"unverified")
    try:
        table_models(root)
        raise AssertionError("loader glob may select unverified weights")
    except ExtractionError as error:
        assert error.code == "assets"


def test_synthetic_table_mapping_never_fills_holes_or_guesses_pages():
    from ccie_sidecar.courses.advanced import map_document
    from ccie_sidecar.courses.extract import Inventory, ExtractionError
    from docling_core.types.doc import (DoclingDocument, TableData, TableCell, ProvenanceItem, BoundingBox, DocItemLabel)
    doc = DoclingDocument(name="synthetic mapper check, not model inference")
    def prov(page):
        return ProvenanceItem(page_no=page, bbox=BoundingBox(l=0, t=0, r=100, b=100), charspan=(0, 0))
    doc.add_text(label=DocItemLabel.TEXT, text="Actual text", prov=prov(2))
    table = doc.add_table(data=TableData(num_rows=1, num_cols=2, table_cells=[
        TableCell(text="<unsafe>&", start_row_offset_idx=0, end_row_offset_idx=1,
                  start_col_offset_idx=0, end_col_offset_idx=1)]), prov=prov(2))
    def mapped():
        out, warnings = BytesIO(), set()
        map_document(doc, "pdf", Inventory(out), [None] * 3, warnings, pdf_tables=True)
        return [json.loads(line) for line in out.getvalue().splitlines()], warnings
    rows, warnings = mapped()
    assert warnings == {"unstructured_tables"}
    assert not any("<table>" in row["text"] for row in rows)
    table.data.table_cells.append(TableCell(text="", start_row_offset_idx=0, end_row_offset_idx=1,
                                           start_col_offset_idx=1, end_col_offset_idx=2))
    table.prov.append(prov(3))
    caption = doc.add_text(label=DocItemLabel.CAPTION, text="Separate caption", prov=prov(1))
    table.captions.append(caption.get_ref())
    rows, warnings = mapped()
    assert not warnings
    actual = next(row for row in rows if "<table>" in row["text"])
    assert actual["locator"] == {"kind": "pdf_pages", "pages": [2, 3]}
    assert "&lt;unsafe&gt;&amp;" in actual["text"] and "<unsafe>" not in actual["text"]
    assert "<td></td>" in actual["text"]
    assert "Separate caption" not in actual["text"]
    assert any(row["text"] == "Separate caption" and row["locator"] == {"kind": "pdf", "page": 1} for row in rows)
    table.data.table_cells.append(table.data.table_cells[0].model_copy())
    assert mapped()[1] == {"unstructured_tables"}  # overlaps are not repaired
    table.data.table_cells.pop()
    table.data.table_cells[0].col_span = 2
    assert mapped()[1] == {"unstructured_tables"}  # inconsistent span
    table.data.table_cells[0].col_span = 1
    table.prov.clear()
    try:
        mapped()
        raise AssertionError("missing table provenance accepted")
    except ExtractionError as error:
        assert error.code == "structure"


def test_synthetic_empty_out_of_bounds_and_grid_resource_limit():
    from ccie_sidecar.courses.advanced import pdf_table_text
    from ccie_sidecar.courses.extract import ExtractionError
    from docling_core.types.doc import DoclingDocument, TableData, TableCell
    doc = DoclingDocument(name="synthetic bounds check")
    table = doc.add_table(data=TableData(num_rows=1, num_cols=1, table_cells=[]))
    assert pdf_table_text(table, doc) == ""
    cell = TableCell(text="value", start_row_offset_idx=0, end_row_offset_idx=1,
                     start_col_offset_idx=0, end_col_offset_idx=1)
    table.data.table_cells.append(cell)
    cell.end_row_offset_idx = 2
    assert pdf_table_text(table, doc) == ""
    table.data.num_rows = 100001
    try:
        pdf_table_text(table, doc)
        raise AssertionError("unbounded dense table allocation accepted")
    except ExtractionError as error:
        assert error.code == "limit"


def main():
    import tempfile
    import time
    for name, test in list(globals().items()):
        if name.startswith("test_"):
            start = time.monotonic()
            with tempfile.TemporaryDirectory(prefix="courses-table-test-") as directory:
                test(Path(directory)) if test.__code__.co_argcount else test()
            print(f"{name}: PASS ({time.monotonic() - start:.2f}s)", flush=True)


if __name__ == "__main__":
    main()
