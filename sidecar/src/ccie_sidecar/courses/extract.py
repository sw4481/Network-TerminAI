"""BASIC extraction in the disposable courses process; never the shared sidecar.

No OCR, browser, resource fetching or execution. Artifacts remain provisional until
Rust validates and imports them. Unix rlimits supplement the supervisor deadline;
RLIMIT_AS bounds virtual address space, NOT RSS (not a macOS sandbox/RSS guarantee).
"""
import hashlib
from html.parser import HTMLParser
import json
import logging
import os
import stat
import sys
import unicodedata

MAX_INPUT = 256 * 1024 * 1024
MAX_PAGES = 2000
MAX_SECTIONS = 10000
MAX_SECTION = 32 * 1024
MAX_TEXT = 16 * 1024 * 1024
MAX_OUTPUT = 32 * 1024 * 1024


class ExtractionError(Exception):
    def __init__(self, code):
        self.code = code


def limits(advanced=False):
    # Process-local, irreversible ceilings. CPU is cumulative over this one-shot
    # process. DATA covers heap allocations; AS also covers mappings on Unix.
    import resource
    ceilings = [(resource.RLIMIT_CPU, 300 if advanced else 60), (resource.RLIMIT_FSIZE, MAX_OUTPUT)]
    # Darwin 27 rejects finite AS/DATA rlimits (EINVAL); RSS rlimit is not
    # enforced. Do not pretend these provide a memory sandbox on macOS.
    # Linux has enforceable AS/DATA ceilings; macOS relies on bounded inputs,
    # pypdf expansion limits and kill/reap deadline, not a hard RSS guarantee.
    if sys.platform != "darwin":
        # Advanced torch/ONNX maps substantial shared libraries. These are
        # conservative address/heap ceilings, not tested Linux RSS guarantees.
        ceilings += [(resource.RLIMIT_AS, (8192 if advanced else 1536) * 1024 * 1024),
                     (resource.RLIMIT_DATA, (4096 if advanced else 768) * 1024 * 1024)]
    for kind, ceiling in ceilings:
        soft, hard = resource.getrlimit(kind)
        value = min(ceiling, hard) if hard != resource.RLIM_INFINITY else ceiling
        resource.setrlimit(kind, (min(soft, value) if soft != resource.RLIM_INFINITY else value, value))


def descriptor_file(name, writable=False):
    """Only supervisor-inherited descriptors grant authority; never open paths.

    Duplicate before wrapping so request cleanup does not close the process's
    inherited capability. Descriptors are not chosen by the NDJSON request.
    """
    import fcntl
    value = os.environ.get(name, "")
    if not (1 <= len(value) <= 10 and value.isascii() and value.isdecimal() and int(value) >= 3):
        raise ExtractionError("file")
    fd = os.dup(int(value))
    try:
        info = os.fstat(fd)
        access = fcntl.fcntl(fd, fcntl.F_GETFL) & os.O_ACCMODE
        if (not stat.S_ISREG(info.st_mode) or info.st_uid != os.geteuid()
                or access != (os.O_RDWR if writable else os.O_RDONLY)):
            raise ExtractionError("file")
        return os.fdopen(fd, "r+b" if writable else "rb"), info
    except BaseException:
        os.close(fd)
        raise


def pieces(text):
    """Split only at Unicode boundaries, without dropping whitespace or bytes."""
    data = text.encode("utf-8")
    offset = 0
    while offset < len(data):
        end = min(offset + MAX_SECTION, len(data))
        while end < len(data) and data[end] & 0xC0 == 0x80:
            end -= 1
        yield data[offset:end].decode("utf-8")
        offset = end


class Inventory:
    def __init__(self, output):
        self.output = output
        self.sections = self.text_bytes = self.no_text = self.units = self.output_bytes = 0

    def add(self, text, locator, status="ready"):
        if "\0" in text:
            raise ExtractionError("text")
        for chunk in pieces(text) if text else [""]:
            size = len(chunk.encode("utf-8"))
            if self.sections >= MAX_SECTIONS or self.text_bytes + size > MAX_TEXT:
                raise ExtractionError("limit")
            row = dict(ordinal=self.sections, locator=locator, status=status, text=chunk)
            encoded = (json.dumps(row, ensure_ascii=False, separators=(",", ":")) + "\n").encode("utf-8")
            if self.output_bytes + len(encoded) > MAX_OUTPUT:
                raise ExtractionError("limit")
            self.output.write(encoded)
            self.sections += 1
            self.text_bytes += size
            self.output_bytes += len(encoded)
            self.no_text += status == "no_text"

    def report(self):
        return dict(sections=self.sections, text_bytes=self.text_bytes,
                    no_text=self.no_text, units=self.units)


def lines_document(text, inventory):
    pending = ""
    start = 1
    end = 0
    size = 0
    # splitlines(keepends=True) preserves the original bytes and physical lines.
    for number, line in enumerate(text.splitlines(keepends=True), 1):
        inventory.units = number
        for chunk in pieces(line):
            length = len(chunk.encode("utf-8"))
            if pending and size + length > MAX_SECTION:
                inventory.add(pending, dict(kind="lines", start=start, end=end))
                pending, size = "", 0
            if not pending:
                start = number
            pending += chunk
            size += length
            end = number
    if pending:
        inventory.add(pending, dict(kind="lines", start=start, end=end))


class Blocks(HTMLParser):
    # ponytail: semantic block boundaries, not browser layout/visibility. Upgrade
    # only with a proven need; this parser never loads external resources.
    BLOCKS = {"p", "div", "section", "article", "li", "ul", "ol", "pre", "blockquote",
              "table", "tr", "td", "th", "header", "footer", "main", "aside", "br", "hr"}
    HEADINGS = {"h1", "h2", "h3", "h4", "h5", "h6"}
    HIDDEN = {"script", "style", "head", "template", "noscript"}

    def __init__(self, inventory):
        super().__init__(convert_charrefs=True)
        self.inventory = inventory
        self.hidden = []
        self.parts = []
        self.heading = None
        self.in_heading = False

    def flush(self):
        text = "".join(self.parts).strip()
        self.parts.clear()
        if not text:
            return
        if self.in_heading:
            heading = " ".join(text.split())
            # Heading metadata is optional; never truncate or discard source
            # body text to fit the repository's 512-byte locator ceiling.
            self.heading = heading if (heading and len(heading.encode("utf-8")) <= 512
                                       and not any(unicodedata.category(c) == "Cc" for c in heading)) else None
        self.inventory.units += 1
        self.inventory.add(text, dict(kind="html", block=self.inventory.units, heading=self.heading))

    def handle_starttag(self, tag, attrs):
        if self.hidden:
            if tag in self.HIDDEN:
                self.hidden.append(tag)
            return
        if tag in self.HIDDEN:
            self.hidden.append(tag)
            return
        if tag in self.BLOCKS or tag in self.HEADINGS:
            self.flush()
        if tag in self.HEADINGS:
            self.in_heading = True

    def handle_startendtag(self, tag, attrs):
        self.handle_starttag(tag, attrs)
        self.handle_endtag(tag)

    def handle_endtag(self, tag):
        if self.hidden:
            if tag == self.hidden[-1]:
                self.hidden.pop()
            return
        if tag in self.BLOCKS or tag in self.HEADINGS:
            self.flush()
        if tag in self.HEADINGS:
            self.in_heading = False

    def handle_data(self, data):
        if not self.hidden:
            self.parts.append(data)


def pdf_document(source, inventory):
    from pypdf import PdfReader
    import pypdf.filters as filters
    # Installed pypdf 6.12.2 limits Flate expansion (75MB by default) and
    # damaged-stream recovery (5MB). Tighten these; they are not whole-PDF caps.
    filters.ZLIB_MAX_OUTPUT_LENGTH = min(filters.ZLIB_MAX_OUTPUT_LENGTH or MAX_TEXT, MAX_TEXT)
    filters.ZLIB_MAX_RECOVERY_INPUT_LENGTH = min(filters.ZLIB_MAX_RECOVERY_INPUT_LENGTH, 1024 * 1024)
    logging.getLogger("pypdf").disabled = True
    logging.getLogger("pypdf").addHandler(logging.NullHandler())
    logging.getLogger("pypdf").propagate = False
    try:
        if source.read(5) != b"%PDF-":
            raise ExtractionError("pdf")
        source.seek(0)
        reader = PdfReader(source, strict=True, root_object_recovery_limit=1000)
        if reader.is_encrypted:
            raise ExtractionError("encrypted")
        if len(reader.pages) > MAX_PAGES:
            raise ExtractionError("limit")
        for number, page in enumerate(reader.pages, 1):
            inventory.units += 1
            text = page.extract_text() or ""
            inventory.add(text if text.strip() else "", dict(kind="pdf", page=number),
                          "ready" if text.strip() else "no_text")
    except ExtractionError:
        raise
    except Exception:
        raise ExtractionError("pdf") from None


def extract(request):
    """Private worker entry; fixed safe errors, output cleared on any failure."""
    advanced = request.get("operation") == "extract_docling"
    limits(advanced)
    output = None
    dirty = False
    try:
        # Paths remain bounded compatibility metadata, never file authority.
        for path in (request["source"]["path"], request["output_path"]):
            if not os.path.isabs(path) or "\0" in path or len(path) > 4096:
                raise ExtractionError("protocol")
        kind = request["source"]["kind"]
        with descriptor_file("CCIE_COURSE_INPUT_FD")[0] as source:
            source_info = os.fstat(source.fileno())
            # TXT/MD preserve every byte as text, so their output ceiling is
            # also an input ceiling, before decode/splitlines allocate memory.
            if source_info.st_size > MAX_INPUT or (kind in {"txt", "md"} and source_info.st_size > MAX_TEXT):
                raise ExtractionError("limit")
            output, output_info = descriptor_file("CCIE_COURSE_OUTPUT_FD", writable=True)
            if (source_info.st_dev, source_info.st_ino) == (output_info.st_dev, output_info.st_ino) or output_info.st_size != 0:
                raise ExtractionError("file")
            source.seek(0)
            digest = hashlib.sha256()
            size = 0
            while data := source.read(1024 * 1024):
                size += len(data)
                if size > MAX_INPUT or (kind in {"txt", "md"} and size > MAX_TEXT):
                    raise ExtractionError("limit")
                digest.update(data)
            if digest.hexdigest() != request["source"]["sha256"].lower():
                raise ExtractionError("hash")
            source.seek(0)
            if os.fstat(output.fileno()).st_size != 0:
                raise ExtractionError("file")
            # Hash verification and empty/distinct capability checks precede
            # every output mutation, including cleanup truncation on failure.
            output.seek(0)
            dirty = True
            inventory = Inventory(output)
            if advanced:
                from .advanced import docling_document
                warnings, extractor_version = docling_document(source, kind, inventory)
            elif kind == "pdf":
                pdf_document(source, inventory)
            else:
                try:
                    text = source.read(MAX_INPUT + 1).decode("utf-8")
                except UnicodeError:
                    raise ExtractionError("text") from None
                if "\0" in text:
                    raise ExtractionError("text")
                if kind == "html":
                    parser = Blocks(inventory)
                    parser.feed(text)
                    parser.close()
                    parser.flush()
                else:
                    if not text.strip():
                        raise ExtractionError("empty")
                    lines_document(text, inventory)
                if not inventory.text_bytes or not inventory.sections:
                    raise ExtractionError("empty")
            if not inventory.units:
                raise ExtractionError("empty")
            output.flush()
            report = inventory.report()
            if advanced:
                report.update(extractor_version=extractor_version, warnings=sorted(warnings))
            return report
    except ExtractionError:
        raise
    except (MemoryError, OverflowError, RecursionError):
        raise ExtractionError("limit") from None
    except Exception:
        raise ExtractionError("file") from None
    finally:
        if output is not None:
            if dirty and sys.exc_info()[0] is not None:
                output.seek(0)
                output.truncate(0)
            output.close()
