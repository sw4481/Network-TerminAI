"""Bounded, inert link inventory from one retained HTML snapshot; no fetching."""
import hashlib
from html.parser import HTMLParser
import json
import os
import sys

from .extract import ExtractionError, descriptor_file, limits as basic_limits

MAX_INPUT = 8 * 1024 * 1024
MAX_OUTPUT = 2 * 1024 * 1024
MAX_LINE = 16 * 1024
MAX_HREF = 2048
MAX_LINKS = 512


def limits():
    # Reuse BASIC's Unix memory ceilings/caveat, but discovery gets less CPU
    # and disk. Darwin still has no enforceable hard RSS ceiling here.
    import resource
    basic_limits()
    for kind, ceiling in ((resource.RLIMIT_CPU, 15), (resource.RLIMIT_FSIZE, MAX_OUTPUT)):
        soft, hard = resource.getrlimit(kind)
        value = min(ceiling, hard) if hard != resource.RLIM_INFINITY else ceiling
        resource.setrlimit(kind, (min(soft, value) if soft != resource.RLIM_INFINITY else value, value))


class Links(HTMLParser):
    HIDDEN = {"script", "style", "template", "noscript"}

    def __init__(self, output):
        super().__init__(convert_charrefs=True)
        self.output = output
        self.hidden = []
        self.in_head = False
        self.base_href = None
        self.links = self.output_bytes = 0
        self.truncated = False

    def handle_starttag(self, tag, attrs):
        if self.hidden:
            if tag in self.HIDDEN:
                self.hidden.append(tag)
            return
        if tag in self.HIDDEN:
            self.hidden.append(tag)
            return
        if tag == "head":
            self.in_head = True
        elif tag == "body":
            self.in_head = False
        # HTML's first duplicate attribute wins, unlike dict(attrs).
        attributes = {}
        for key, value in attrs:
            attributes.setdefault(key, value)
        if "href" not in attributes:
            return
        href = attributes["href"] or ""
        if tag == "base" and self.in_head and self.base_href is None:
            if len(href.encode("utf-8")) <= MAX_HREF:
                self.base_href = href
            else:
                self.truncated = True
        if tag != "a" or "nofollow" in (attributes.get("rel") or "").lower().split():
            return
        if self.links >= MAX_LINKS or len(href.encode("utf-8")) > MAX_HREF:
            self.truncated = True
            return
        row = (json.dumps({"href": href}, ensure_ascii=False, separators=(",", ":")) + "\n").encode("utf-8")
        if len(row) > MAX_LINE or self.output_bytes + len(row) > MAX_OUTPUT:
            self.truncated = True
            return
        self.output.write(row)
        self.links += 1
        self.output_bytes += len(row)

    def handle_startendtag(self, tag, attrs):
        self.handle_starttag(tag, attrs)
        # HTML ignores the self-closing slash on non-void script/template/etc.
        if tag not in self.HIDDEN:
            self.handle_endtag(tag)

    def handle_endtag(self, tag):
        if self.hidden:
            if tag == self.hidden[-1]:
                self.hidden.pop()
            return
        if tag == "head":
            self.in_head = False


def discover_links(request):
    """Request paths are metadata only; inherited FDs are the sole authority."""
    limits()
    output = None
    dirty = False
    try:
        for path in (request["source"]["path"], request["output_path"]):
            if not os.path.isabs(path) or "\0" in path or len(path) > 4096:
                raise ExtractionError("protocol")
        with descriptor_file("CCIE_COURSE_INPUT_FD")[0] as source:
            if os.fstat(source.fileno()).st_size > MAX_INPUT:
                raise ExtractionError("limit")
            output, out_info = descriptor_file("CCIE_COURSE_OUTPUT_FD", writable=True)
            in_info = os.fstat(source.fileno())
            if (in_info.st_dev, in_info.st_ino) == (out_info.st_dev, out_info.st_ino) or out_info.st_size:
                raise ExtractionError("file")
            source.seek(0)
            data = source.read(MAX_INPUT + 1)
            if len(data) > MAX_INPUT:
                raise ExtractionError("limit")
            if hashlib.sha256(data).hexdigest() != request["source"]["sha256"].lower():
                raise ExtractionError("hash")
            try:
                text = data.decode("utf-8")
            except UnicodeError:
                raise ExtractionError("text") from None
            if "\0" in text:
                raise ExtractionError("text")
            if os.fstat(output.fileno()).st_size:
                raise ExtractionError("file")
            output.seek(0)
            dirty = True
            parser = Links(output)
            parser.feed(text)
            parser.close()
            output.flush()
            return dict(links=parser.links, truncated=parser.truncated, base_href=parser.base_href)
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
