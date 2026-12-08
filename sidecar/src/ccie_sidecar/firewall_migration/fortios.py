"""Bounded, loss-aware FortiOS text grammar; no interpretation or execution.

All source-derived values are sensitive. Only spans and fixed diagnostic codes
are suitable for ordinary logs. See docs/FIREWALL_MIGRATION_PARSER.md.
"""
from dataclasses import dataclass, field, replace
import hashlib
import re
from typing import Literal

MAX_SOURCE_BYTES = 256 * 1024 * 1024
MAX_DEPTH = 128
MAX_NODES = 2_000_000
MAX_TOKEN_BYTES = 1024 * 1024
MAX_STATEMENT_BYTES = 4 * 1024 * 1024
MAX_TOKENS = 65_536


class ParseError(ValueError):
    """Owned diagnostic containing no source data."""

    def __init__(self, code: str, line: int):
        self.code = code
        self.line = line
        super().__init__(f"Invalid FortiOS text ({code}, line {line}).")


@dataclass(frozen=True, slots=True)
class Span:
    byte_start: int
    byte_end: int  # exclusive; source bytes, not Unicode character offsets
    line_start: int
    line_end: int  # inclusive; CRLF is one line ending


@dataclass(frozen=True, slots=True)
class Node:
    kind: Literal['config', 'edit', 'statement', 'comment']
    tokens: tuple[str, ...] = field(repr=False)
    span: Span
    opener_span: Span
    close_span: Span | None = None
    children: tuple['Node', ...] = field(default=(), repr=False)
    scope: Literal['unresolved', 'global', 'vdom'] = 'unresolved'
    vdom: str | None = field(default=None, repr=False)


@dataclass(frozen=True, slots=True)
class HeaderFact:
    version: str = field(repr=False)
    build: str = field(repr=False)
    span: Span


@dataclass(frozen=True, slots=True)
class ParsedConfig:
    source: bytes = field(repr=False)
    sha256: str = field(repr=False)
    nodes: tuple[Node, ...] = field(repr=False)
    header_facts: tuple[HeaderFact, ...] = field(repr=False)
    version: str | None = field(default=None, repr=False)
    build: str | None = field(default=None, repr=False)
    completeness: Literal['unknown'] = 'unknown'


@dataclass(slots=True)
class _Frame:
    node: Node = field(repr=False)
    children: list[Node] = field(default_factory=list, repr=False)


_HEADER = re.compile(rb'#config-version=[A-Za-z0-9_]+-([0-9]+\.[0-9]+\.[0-9]+)-FW-build([0-9]+)-[^\r\n]+')


def _statements(source: bytes):
    """Scan bytes: ASCII grammar separators cannot split UTF-8 codepoints."""
    size = len(source)
    i = 3 if source.startswith(b'\xef\xbb\xbf') else 0
    line = 1
    while i < size:
        start, first_line = i, line
        tokens: list[str] = []
        value = bytearray()
        active = False
        quote = 0
        quote_line = line
        comment = False
        while i < size:
            if i - start >= MAX_STATEMENT_BYTES:
                raise ParseError('statement_limit', first_line)
            ch = source[i]
            if not tokens and not active and ch == 35:
                comment = True
                while i < size and source[i] not in (10, 13):
                    if i - start >= MAX_STATEMENT_BYTES:
                        raise ParseError('statement_limit', first_line)
                    i += 1
                break
            if ch in (10, 13):
                width = 2 if ch == 13 and i + 1 < size and source[i + 1] == 10 else 1
                if quote:
                    value.extend(source[i:i + width])
                    i += width
                    line += 1
                else:
                    break
            elif ch == 92:
                active = True
                if i + 1 >= size:
                    raise ParseError('dangling_escape', line)
                following = source[i + 1]
                if not quote and following in (10, 13):
                    raise ParseError('dangling_escape', line)
                # Do not reinterpret unknown escapes as Python/C escapes.
                if following in (34, 39, 92, 32, 35, 9):
                    value.append(following)
                    i += 2
                else:
                    value.append(ch)
                    i += 1
            elif quote:
                if ch == quote:
                    quote = 0
                else:
                    value.append(ch)
                i += 1
            elif ch in (34, 39):
                active, quote, quote_line = True, ch, line
                i += 1
            elif ch in (32, 9):
                if active:
                    tokens.append(value.decode('utf-8'))
                    value.clear()
                    active = False
                i += 1
            else:
                active = True
                value.append(ch)
                i += 1
            if len(value) > MAX_TOKEN_BYTES:
                raise ParseError('token_limit', line)
            if len(tokens) > MAX_TOKENS:
                raise ParseError('token_count_limit', first_line)
        if quote:
            raise ParseError('unterminated_quote', quote_line)
        if active:
            tokens.append(value.decode('utf-8'))
        if len(tokens) > MAX_TOKENS:
            raise ParseError('token_count_limit', first_line)
        last_line = line
        if i < size:
            i += 2 if source[i:i + 2] == b'\r\n' else 1
            line += 1
        if i - start > MAX_STATEMENT_BYTES:
            raise ParseError('statement_limit', first_line)
        if tokens or comment:
            yield tuple(tokens), Span(start, i, first_line, last_line), comment


def _source_bytes(source: str | bytes) -> bytes:
    if type(source) not in (str, bytes):
        raise ParseError('invalid_type', 1)
    if len(source) > MAX_SOURCE_BYTES:
        raise ParseError('source_limit', 1)
    is_text = isinstance(source, str)
    text = source
    if not is_text:
        invalid_encoding = False
        try:
            text = source.decode('utf-8')
        except UnicodeError:
            invalid_encoding = True
        # Raise outside except: codec exception context retains raw input.
        if invalid_encoding:
            raise ParseError('invalid_utf8', 1)
    line, previous_cr, byte_count = 1, False, 0
    for ch in text:
        number = ord(ch)
        if is_text:
            if 0xD800 <= number <= 0xDFFF:
                raise ParseError('invalid_utf8', 1)
            byte_count += (1 if number < 0x80 else 2 if number < 0x800
                           else 3 if number < 0x10000 else 4)
            if byte_count > MAX_SOURCE_BYTES:
                raise ParseError('source_limit', 1)
        if (number < 32 and ch not in '\t\r\n') or 127 <= number <= 159:
            raise ParseError('invalid_control', line)
        if ch == '\r' or (ch == '\n' and not previous_cr):
            line += 1
        previous_cr = ch == '\r'
    # Encode only after the str byte-count preflight; never decode that copy.
    return source.encode('utf-8') if is_text else source


def parse_config(source: str | bytes) -> ParsedConfig:
    """Parse exact UTF-8 source in memory; unknown syntax stays inventoryable.

    Blocks are structural only. No field is considered translated, deployable,
    defaulted or semantically validated merely because it was tokenized.
    """
    raw = _source_bytes(source)
    roots: list[Node] = []
    stack: list[_Frame] = []
    headers: list[HeaderFact] = []
    count = 0
    seen_statement = False
    for tokens, span, comment in _statements(raw):
        count += 1
        if count > MAX_NODES:
            raise ParseError('node_limit', span.line_start)
        scope = stack[-1].node.scope if stack else 'unresolved'
        vdom = stack[-1].node.vdom if stack else None
        target = stack[-1].children if stack else roots
        if comment:
            if not seen_statement:
                match = _HEADER.fullmatch(raw[span.byte_start:span.byte_end].strip(b' \t\r\n'))
                if match:
                    headers.append(HeaderFact(match[1].decode(), match[2].decode(), span))
            target.append(Node('comment', (), span, span, scope=scope, vdom=vdom))
            continue
        seen_statement = True
        verb = tokens[0]
        if verb in ('next', 'end'):
            if len(tokens) != 1:
                raise ParseError('invalid_structure', span.line_start)
            expected = 'edit' if verb == 'next' else 'config'
            if not stack or stack[-1].node.kind != expected:
                raise ParseError('unmatched_closer', span.line_start)
            frame = stack.pop()
            node = replace(frame.node, span=Span(frame.node.span.byte_start, span.byte_end,
                           frame.node.span.line_start, span.line_end),
                           close_span=span, children=tuple(frame.children))
            (stack[-1].children if stack else roots).append(node)
        elif verb in ('config', 'edit'):
            if len(tokens) < 2 or (verb == 'edit' and (len(tokens) != 2 or not stack or stack[-1].node.kind != 'config')):
                raise ParseError('invalid_structure', span.line_start)
            if len(stack) >= MAX_DEPTH:
                raise ParseError('depth_limit', span.line_start)
            if not stack and tokens == ('config', 'global'):
                scope = 'global'
            elif verb == 'edit' and len(stack) == 1 and stack[-1].node.tokens == ('config', 'vdom'):
                scope, vdom = 'vdom', tokens[1]
            stack.append(_Frame(Node(verb, tokens, span, span, scope=scope, vdom=vdom)))
        else:
            target.append(Node('statement', tokens, span, span, scope=scope, vdom=vdom))
    if stack:
        raise ParseError('unclosed_block', stack[-1].node.span.line_start)
    pairs = {(fact.version, fact.build) for fact in headers}
    version, build = next(iter(pairs)) if len(pairs) == 1 else (None, None)
    return ParsedConfig(raw, hashlib.sha256(raw).hexdigest(), tuple(roots), tuple(headers), version, build)
