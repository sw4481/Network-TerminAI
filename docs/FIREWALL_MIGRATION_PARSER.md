# FortiOS text parser boundary

T04 pure parsing component, not a migration engine. Public API:

```python
from ccie_sidecar.firewall_migration.fortios import parse_config, ParseError
parsed = parse_config(source)  # exact str or bytes; UTF-8 only
```

No filesystem, CLI, API, manager, storage, normalization, compiler or execution entrypoint is added. Frozen contract models are unchanged. Source DTO emission and protected artifact ownership remain later work; the parser creates no artifact IDs or claims that artifact files exist.

## Tree and provenance

`ParsedConfig` contains exact `source` bytes, their lowercase SHA-256, ordered `nodes`, ordered `header_facts`, consensus `version`/`build` or `None`, and `completeness='unknown'`. A string is encoded strictly to UTF-8; bytes are not rewritten. BOM, CRLF, Unicode, whitespace and comments remain in source bytes.

Each immutable `Node` has `kind` (`config`, `edit`, `statement`, `comment`), ordered decoded `tokens`, ordered `children`, whole `span`, `opener_span`, optional `close_span`, `scope` and optional `vdom`. Duplicate edit keys and repeated commands are separate nodes; there is no dict overwrite or effective-value evaluation. Closing `next`/`end` are represented by `close_span`, not lost or counted as child statements. Spans use zero-based byte offsets with exclusive end and inclusive one-based line numbers; CRLF counts once. A block span includes its closer and its line ending. Statement spans include indentation and line endings. Blank lines remain in the original source, not separate AST nodes. Slice `parsed.source[node.span.byte_start:node.span.byte_end]` for exact raw source.

Only top-level `config global` establishes explicit global context. Only direct `edit` entries under top-level `config vdom` establish named VDOM context, inherited by descendants. The VDOM wrapper itself remains unresolved. Unwrapped exports, including single-VDOM files and interface sections, remain `scope='unresolved'`, `vdom=None`: the parser never invents root/global attribution. Nested lookalike wrappers are preserved but do not establish new scope.

Only leading whole-line `#config-version=<model>-<major.minor.patch>-FW-build<digits>-<suffix>` comments contribute version/build header facts. Arbitrary comments, commands, nested comments and later header-looking comments do not. Identical headers agree; conflicting pairs leave version and build unknown while retaining every fact and its span. These are source-declared facts, not authenticated software identification or a release-support claim. Export kind, completeness, omitted defaults and effective configuration cannot be established by this lexer.

## Deliberate syntax boundary

The iterative state machine recognizes nested `config`/`edit` blocks and matching `end`/`next`, preserving siblings and order. `config` needs a path; `edit` needs exactly one decoded key and a directly enclosing config block. Closers accept no arguments. Unknown config paths, commands, fields and values remain inventoryable verbatim via tokens and source spans. All statement semantics, including known-looking `set`, `unset`, `append`, UUIDs and policy order effects, remain unvalidated and **not deployable**. Parsing does not satisfy reference resolution, group-cycle checking, source coverage accounting, secret classification or traffic-semantic closure.

Whitespace separates tokens outside single/double quotes. Adjacent quoted/unquoted fragments form one token. Empty quotes produce an empty token. Backslash escapes quotes, backslash, space, tab and hash; other escapes retain the backslash, rather than interpreting Python/C `\n`, hexadecimal or octal sequences. Literal newlines (including CRLF) inside quotes are retained, so literal `end`/`next` lines inside strings do not close blocks. Whole-line comments begin with `#` after optional indentation; `#` within a token or following a command is preserved as token data, not discarded as a speculative inline comment. No shell substitution, command execution, include expansion or escaped-line continuation interpretation occurs. Alternate export grammars/encodings require deliberate future support, not a silent compatibility claim.

## Bounds and safe failures

Fixed module caps: source 256 MiB (the contract's absolute source/artifact ceiling), depth 128, 2,000,000 nonblank grammar records (including closers/comments), 1 MiB decoded UTF-8 bytes per token, 4 MiB per complete statement/comment including line ending, and 65,536 tokens per statement. There is no caller-supplied limits API or truncation. Tests monkeypatch constants only to exercise small boundary examples. These are admission ceilings, not promised memory usage or throughput. The in-memory tree and decoded source require more memory than original bytes; no target-scale performance benchmark has been run.

Malformed UTF-8/surrogates, C0 controls other than tab/CR/LF, DEL/C1 controls, unterminated quotes/blocks, unmatched closers, malformed structural commands, trailing escapes and exceeded bounds raise owned `ParseError` with fixed `code` and one-based `line`. Encoding rejection conservatively reports line 1. Errors contain no source excerpts or secret values; codec exception context is not retained. Source-bearing dataclass fields suppress default repr, but explicit attribute access remains sensitive. The parser does not redact source or declare statements nonsensitive: callers must treat the entire tree/source/header metadata/hash as protected and must not log raw inputs, tokens, locals or traceback-local dumps.

## Verification

Synthetic tests only, in `sidecar/tests/firewall_migration/test_fortios.py`. Initial test-first run failed collection because the new parser module did not yet exist (exit 2); after implementation the same installed-environment command passed 29 tests:

```text
sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration/test_fortios.py
```

The initial complete feature folder passed 316 tests. Subsequent independent review identified two defects: oversized multibyte strings were fully encoded/decoded before byte-limit rejection, and unquoted backslashes immediately before physical line endings were accepted. New `test_fortios_review_regressions.py` reproduced both before fixes: **5 failed, 6 passed** (allocation budget, early-stop processing, LF/CRLF/CR rejection). The allocation regression observed 1,573,718 traced bytes with a 65,536-byte cap before the fix; its deliberately broad budget is eight times the cap, not a micro-allocation or timing guarantee.

The string path now counts UTF-8 bytes and validates scalars directly on the original string, stopping at the cap before any full encoded copy, then encodes only admitted input without decoding that copy. Bytes are length-checked before decoding. Unquoted backslash before LF/CRLF/CR rejects with `dangling_escape`; escaped backslashes and quoted backslash/newline content remain preserved. After fixes, review regressions passed **11 tests**. `sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration` passed **327 tests**, including the unchanged original 29 parser tests. Existing feature tests were not edited. The original missing-module RED remains collection evidence only, not retroactive behavioral RED.

No claim of normalized semantics, supported FortiOS releases, cross-language handoff, manager admission, UI reachability, device deployment or traffic equivalence follows from these tests.
