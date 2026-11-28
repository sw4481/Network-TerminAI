"""Offline, CPU-only Docling adapter for the disposable FD-authorized worker.

PDF structure is optional: only a complete pinned TableFormer bundle enables it.
Legacy bundles emit unavailable markers, never fabricated table structure.
Layout/OCR weights are Apache-2.0; TableFormer is CDLA-Permissive-2.0.
"""
from contextlib import contextmanager
import hashlib
from io import BytesIO
import logging
import os
from pathlib import Path, PurePosixPath
import sys
import unicodedata
import zipfile

from .extract import ExtractionError, MAX_INPUT, MAX_PAGES, MAX_TEXT

# docling-project/docling-layout-heron @ 8f39ad3c0b4c58e9c2d2c84a38465abf757272d8
# RapidOCR 3.10.0 bundled weights, preserved ModelScope v3.9.2 provenance.
LAYOUT = {
    "config.json": "fdea30805ce2f5666b147fca941dcdd27ad468e27d6ed21902207d3da056a97d",
    "preprocessor_config.json": "cd38cd59999e7a95d68e487fbe5132df3d4e5c32a0836add57e6126ba0c4eaf1",
    "model.safetensors": "00333a43451945aaf89db8ca9c0a17e75d1537c17db60fdb91aa95f4c7929e0c",
}
OCR = {
    "PP-OCRv6_det_small.onnx": "090f04abcd9d9a7498bc4ebf677e4cb9bdce1fe4197ddb7e529f1ef44e1ff94f",
    "PP-OCRv6_rec_small.onnx": "6f327246b50388f3c176ae304bd95767ea6dc0c9ae92153ef8cbe210b3c14884",
    "ch_ppocr_mobile_v2.0_cls_mobile.onnx": "e47acedf663230f8863ff1ab0e64dd2d82b838fceb5957146dab185a89d6215c",
}

# docling-project/docling-models v2.3.0 resolves to this immutable commit:
# fc0f2d45e2218ea24bce5045f58a389aed16dc23 (model card: CDLA-Permissive-2.0).
# Configuration Git blob 5036aa114b9393f607440cb0f6cc54229b5b30e1 and weight
# LFS SHA/size were independently checked before the first CPU evaluation.
TABLE = {
    "tm_config.json": (7060, "984e122ceb8ccf84d84c9d2882f6f2302a44b4f1e577babd6289892c36f3cffd"),
    "tableformer_accurate.safetensors": (212758388, "2a7d6c924b3cd12fb99a09280ca9c33a89c5d60b93253617d2e088c1a40374d9"),
}


TABLE_EXTRACTOR_VERSION = "docling-2.150.1-tables-v2:2a7d6c924b3cd12fb99a09280ca9c33a89c5d60b93253617d2e088c1a40374d9"


def table_models(root):
    """Absent is legacy; a present but incomplete/tampered bundle fails closed."""
    directory = root / "docling-project--docling-models/model_artifacts/tableformer/accurate"
    if not directory.exists():
        return False
    try:
        # The trusted loader selects the first glob match: disallow shadow weights.
        if {p.name for p in directory.glob("tableformer_*.safetensors")} != {"tableformer_accurate.safetensors"}:
            raise ExtractionError("assets")
        for name, (size, expected) in TABLE.items():
            with (directory / name).open("rb") as asset:
                if os.fstat(asset.fileno()).st_size != size or hashlib.file_digest(asset, "sha256").hexdigest() != expected:
                    raise ExtractionError("assets")
    except (OSError, ValueError):
        raise ExtractionError("assets") from None
    return True


def model_root():
    value = os.environ.get("CCIE_COURSE_DOCLING_MODEL_DIR", "")
    if not value or not os.path.isabs(value) or "\0" in value:
        raise ExtractionError("assets")
    root = Path(value)
    try:
        for directory, hashes in [(root / "docling-project--docling-layout-heron", LAYOUT), (root / "ocr", OCR)]:
            for name, expected in hashes.items():
                digest = hashlib.sha256()
                with (directory / name).open("rb") as asset:
                    while chunk := asset.read(1024 * 1024):
                        digest.update(chunk)
                if digest.hexdigest() != expected:
                    raise ExtractionError("assets")
    except (OSError, ValueError):
        raise ExtractionError("assets") from None
    return root


def metadata(value):
    return value if (value and len(value.encode("utf-8")) <= 512
                     and not any(unicodedata.category(c) == "Cc" for c in value)) else None


def office_preflight(data, kind, warnings):
    """Inspect the entire bounded archive before Docling opens any XML or media."""
    from defusedxml import ElementTree as ET
    try:
        with zipfile.ZipFile(BytesIO(data)) as archive:
            entries = archive.infolist()
            if len(entries) > 10000 or sum(e.file_size for e in entries) > MAX_INPUT:
                raise ExtractionError("limit")
            names = set()
            for entry in entries:
                name = entry.filename
                if (name in names or entry.flag_bits & 1 or entry.file_size > 64 * 1024 * 1024
                        or "\\" in name or "\0" in name or ":" in name
                        or PurePosixPath(name).is_absolute() or ".." in PurePosixPath(name).parts):
                    raise ExtractionError("archive")
                names.add(name)
                if any(part in {"media", "charts", "diagrams"} for part in PurePosixPath(name).parts):
                    warnings.add("non_text_content")
                # No macros, executable embedded packages, external-resource fetching,
                # or subprocess-based legacy image conversion in this worker.
                if any(part.lower() in {"embeddings", "activex"} for part in PurePosixPath(name).parts) or name.lower().endswith(("vbaproject.bin", ".emf", ".wmf")):
                    raise ExtractionError("archive")
                if name.endswith(".rels"):
                    relations = ET.fromstring(archive.read(entry))
                    # Ordinary citations are inert text, not fetched resources.
                    # Only these exact OOXML relationship types may be external;
                    # images, objects, linked workbooks and unknown types fail.
                    hyperlinks = {
                        "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink",
                        "http://purl.oclc.org/ooxml/officeDocument/relationships/hyperlink",
                    }
                    if any(r.attrib.get("TargetMode", "").lower() == "external"
                           and r.attrib.get("Type") not in hyperlinks for r in relations):
                        raise ExtractionError("archive")
            if kind == "pptx":
                tree = ET.fromstring(archive.read("ppt/presentation.xml"))
                units = len(tree.findall(".//{*}sldId"))
                return [None] * units
            if kind == "xlsx":
                tree = ET.fromstring(archive.read("xl/workbook.xml"))
                sheets = [s.attrib.get("name", "") for s in tree.findall(".//{*}sheet")]
                if any(metadata(name) is None for name in sheets):
                    raise ExtractionError("structure")
                return sheets
            if "word/document.xml" not in names:
                raise ExtractionError("format")
            return []
    except ExtractionError:
        raise
    except Exception:
        raise ExtractionError("archive") from None


@contextmanager
def quiet_offline():
    """Native libraries may print paths; reserve stdout solely for our protocol.

    Process-wide audit policy is intentional: this is a one-shot worker. It also
    denies subprocess-based media conversion and network even if a library regresses.
    """
    def audit(event, args):
        if event in {"socket.connect", "socket.connect_ex", "socket.getaddrinfo", "socket.sendto"}:
            raise ExtractionError("format")
    sys.addaudithook(audit)
    for key in ("HF_HUB_OFFLINE", "TRANSFORMERS_OFFLINE", "HF_HUB_DISABLE_TELEMETRY", "DO_NOT_TRACK"):
        os.environ[key] = "1"
    # Never consult the operator's ambient Hugging Face cache. Office needs no
    # cache at all; PDF assets come only from the supervisor's private bundle.
    cache = os.environ.get("CCIE_COURSE_DOCLING_MODEL_DIR") or os.devnull
    os.environ["HF_HOME"] = cache
    os.environ["HF_HUB_CACHE"] = cache
    for key in ("OMP_NUM_THREADS", "MKL_NUM_THREADS", "OPENBLAS_NUM_THREADS"):
        os.environ[key] = "2"
    logging.disable(logging.CRITICAL)
    saved = [os.dup(1), os.dup(2)]
    try:
        with open(os.devnull, "wb") as sink:
            os.dup2(sink.fileno(), 1)
            os.dup2(sink.fileno(), 2)
            yield
    finally:
        sys.stdout.flush()
        sys.stderr.flush()
        for target, fd in zip((1, 2), saved):
            os.dup2(fd, target)
            os.close(fd)


def pdf_table_text(item, document):
    """Keep model cell spans in HTML; never let the exporter fill missing cells."""
    data = item.data
    if data.num_rows * data.num_cols > 100000:
        raise ExtractionError("limit")
    if not data.num_rows or not data.num_cols or not any(c.text.strip() for c in data.table_cells):
        return ""
    occupied = set()
    for cell in data.table_cells:
        r0, r1 = cell.start_row_offset_idx, cell.end_row_offset_idx
        c0, c1 = cell.start_col_offset_idx, cell.end_col_offset_idx
        if (not 0 <= r0 < r1 <= data.num_rows or not 0 <= c0 < c1 <= data.num_cols
                or cell.row_span != r1 - r0 or cell.col_span != c1 - c0):
            return ""
        for row in range(r0, r1):
            for col in range(c0, c1):
                if (row, col) in occupied:
                    return ""
                occupied.add((row, col))
    if len(occupied) != data.num_rows * data.num_cols:
        return ""
    # Captions/footnotes are mapped separately with their own provenance.
    return item.model_copy(update={"captions": [], "footnotes": []}).export_to_html(doc=document)


def map_document(document, kind, inventory, physical, warnings, *, pdf_tables=False):
    """Map only actual provenance. No guessed page 1 or invented character spans."""
    from docling_core.types.doc import ContentLayer, PictureItem, SectionHeaderItem, TableItem, TextItem
    rows = []
    heading = None
    covered = set()
    unavailable = set()
    block = 0
    text_bytes = 0
    # Body-only traversal omits real headers/footers and hidden-sheet content.
    # Preserve source text from every layer; this is extraction, not rendering.
    for item, _ in document.iterate_items(included_content_layers=set(ContentLayer)):
        if isinstance(item, PictureItem):
            warnings.add("non_text_content")
            continue
        if not isinstance(item, (TextItem, TableItem)):
            continue
        if isinstance(item, SectionHeaderItem):
            heading = metadata(item.text)
        is_table = isinstance(item, TableItem)
        if is_table and kind == "pdf":
            text = pdf_table_text(item, document) if pdf_tables else ""
            if not text:
                warnings.add("unstructured_tables")
        else:
            text = item.export_to_markdown(doc=document) if is_table else item.text
        if not text.strip() and not (is_table and kind == "pdf"):
            continue
        text_bytes += len(text.encode("utf-8"))
        if text_bytes > MAX_TEXT:
            raise ExtractionError("limit")
        if kind == "docx":
            block += 1
            rows.append((block, text, dict(kind="document", block=block, heading=heading)))
            continue
        pages = sorted({p.page_no for p in item.prov})
        if not pages or any(type(p) is not int or not 1 <= p <= len(physical) for p in pages):
            raise ExtractionError("structure")
        if is_table and kind == "pdf" and not text:
            unavailable.update(pages)
            continue
        covered.update(pages)
        if kind == "pdf":
            locator = dict(kind="pdf", page=pages[0]) if len(pages) == 1 else dict(kind="pdf_pages", pages=pages)
        elif len(pages) != 1:
            raise ExtractionError("structure")
        elif kind == "pptx":
            locator = dict(kind="slide", slide=pages[0])
        else:
            locator = dict(kind="sheet", index=pages[0], name=physical[pages[0] - 1])
        rows.append((pages[0], text, locator))
    if kind != "docx":
        for number in range(1, len(physical) + 1):
            if number not in covered or number in unavailable:
                locator = (dict(kind="pdf", page=number) if kind == "pdf" else
                           dict(kind="slide", slide=number) if kind == "pptx" else
                           dict(kind="sheet", index=number, name=physical[number - 1]))
                rows.append((number, "", locator))
    for _, text, locator in sorted(rows, key=lambda row: row[0]):
        inventory.add(text, locator, "ready" if text.strip() else "no_text")
    inventory.units = block if kind == "docx" else len(physical)
    if not inventory.text_bytes:
        raise ExtractionError("empty")


def docling_document(source, kind, inventory):
    warnings = set()
    try:
        with quiet_offline():
            from importlib.metadata import version, PackageNotFoundError
            try:
                if version("docling") != "2.150.1":
                    raise ExtractionError("dependency")
            except PackageNotFoundError:
                raise ExtractionError("dependency") from None
            from docling.document_converter import (DocumentConverter, PdfFormatOption,
                ExcelFormatOption, WordFormatOption, PowerpointFormatOption)
            from docling.datamodel.base_models import InputFormat, ConversionStatus
            from docling.datamodel.pipeline_options import (PdfPipelineOptions, ConvertPipelineOptions,
                RapidOcrOptions, TableStructureOptions, TableFormerMode)
            from docling.datamodel.accelerator_options import AcceleratorOptions
            from docling.datamodel.backend_options import MsExcelBackendOptions
            from docling_core.types.io import DocumentStream
            import torch
            torch.set_num_threads(2)
            torch.set_num_interop_threads(2)
            # Trusted imports probe host architecture via uname/file. From this
            # point on, before reading source bytes, no child execution is allowed.
            def deny_execution(event, args):
                if event in {"subprocess.Popen", "os.system", "os.posix_spawn", "os.exec"}:
                    raise ExtractionError("format")
            sys.addaudithook(deny_execution)
            source.seek(0)
            data = source.read(MAX_INPUT + 1)
            if len(data) > MAX_INPUT:
                raise ExtractionError("limit")
            formats = {"pdf": InputFormat.PDF, "docx": InputFormat.DOCX,
                       "pptx": InputFormat.PPTX, "xlsx": InputFormat.XLSX}
            options = {}
            pdf_tables = False
            if kind == "pdf":
                root = model_root()
                pdf_tables = table_models(root)
                import pypdfium2 as pdfium
                try:
                    with pdfium.PdfDocument(data) as pdf:
                        physical = [None] * len(pdf)
                except pdfium.PdfiumError as error:
                    raise ExtractionError("encrypted" if error.err_code == 4 else "format") from None
                ocr = root / "ocr"
                pipeline = PdfPipelineOptions(
                    artifacts_path=root, enable_remote_services=False, allow_external_plugins=False,
                    accelerator_options=AcceleratorOptions(device="cpu", num_threads=2),
                    do_table_structure=pdf_tables,
                    table_structure_options=TableStructureOptions(mode=TableFormerMode.ACCURATE, do_cell_matching=True),
                    do_picture_description=False,
                    do_picture_classification=False, do_code_enrichment=False, do_formula_enrichment=False,
                    layout_batch_size=1, ocr_batch_size=1, table_batch_size=1, queue_max_size=2,
                    ocr_options=RapidOcrOptions(backend="onnxruntime", lang=["ch"],
                        det_model_path=str(ocr / "PP-OCRv6_det_small.onnx"),
                        rec_model_path=str(ocr / "PP-OCRv6_rec_small.onnx"),
                        cls_model_path=str(ocr / "ch_ppocr_mobile_v2.0_cls_mobile.onnx"),
                        rapidocr_params={"EngineConfig.onnxruntime.intra_op_num_threads": 2,
                                         "EngineConfig.onnxruntime.inter_op_num_threads": 2}))
                options[InputFormat.PDF] = PdfFormatOption(pipeline_options=pipeline)
            else:
                physical = office_preflight(data, kind, warnings)
                native = ConvertPipelineOptions(enable_remote_services=False, allow_external_plugins=False,
                    do_picture_classification=False, do_picture_description=False, do_chart_extraction=False,
                    accelerator_options=AcceleratorOptions(device="cpu", num_threads=2))
                if kind == "docx":
                    options[InputFormat.DOCX] = WordFormatOption(pipeline_options=native)
                elif kind == "pptx":
                    options[InputFormat.PPTX] = PowerpointFormatOption(pipeline_options=native)
                if kind == "xlsx":
                    warnings.add("spreadsheet_formulas_not_evaluated")
                    options[InputFormat.XLSX] = ExcelFormatOption(pipeline_options=native, backend_options=MsExcelBackendOptions(
                        enable_remote_fetch=False, enable_local_fetch=False, parse_charts=False,
                        render_chart_images=False, max_total_bytes=MAX_INPUT, max_file_bytes=64*1024*1024))
            if len(physical) > MAX_PAGES:
                raise ExtractionError("limit")
            converter = DocumentConverter(allowed_formats=[formats[kind]], format_options=options)
            result = converter.convert(DocumentStream(name="document." + kind, stream=BytesIO(data)),
                                       max_num_pages=MAX_PAGES, max_file_size=MAX_INPUT)
            if result.status != ConversionStatus.SUCCESS or result.errors:
                raise ExtractionError("structure")
            map_document(result.document, kind, inventory, physical, warnings, pdf_tables=pdf_tables)
        return warnings, TABLE_EXTRACTOR_VERSION if kind == "pdf" and pdf_tables else "docling-2.150.1-v1"
    except ExtractionError:
        raise
    except (ImportError, ModuleNotFoundError):
        raise ExtractionError("dependency") from None
    except (MemoryError, OverflowError, RecursionError):
        raise ExtractionError("limit") from None
    except Exception:
        raise ExtractionError("format") from None
