"""Synthetic source only: pure parser behavior, not conversion support."""
import hashlib

import pytest

from ccie_sidecar.firewall_migration import fortios


def test_order_duplicates_and_nested_blocks():
    raw = b'config firewall address\n edit "same"\n set subnet 192.0.2.0 255.255.255.0\n next\n edit "same"\n config unknown table\n set future value\n end\n next\nend\n'
    result = fortios.parse_config(raw)
    table = result.nodes[0]
    assert table.tokens == ('config', 'firewall', 'address')
    assert [n.tokens for n in table.children] == [('edit', 'same'), ('edit', 'same')]
    assert table.children[1].children[0].children[0].tokens == ('set', 'future', 'value')
    assert table.span.line_start == 1 and table.span.line_end == 10
    assert raw[table.span.byte_start:table.span.byte_end] == raw
    assert result.source == raw
    assert result.sha256 == hashlib.sha256(raw).hexdigest()
    assert table.close_span.line_start == 10
    assert table.children[0].span.line_end == 4


def test_strings_escapes_multiline_hash_and_empty_values():
    raw = 'config x\n edit "a#b"\n set values "" "a\\\"b" "c\\\\d" escaped\\ name bare#hash \'single value\'\n set text "first\nend\nnext\nlast"\n next\nend\n'
    edit = fortios.parse_config(raw).nodes[0].children[0]
    assert edit.tokens == ('edit', 'a#b')
    assert edit.children[0].tokens == ('set', 'values', '', 'a"b', 'c\\d', 'escaped name', 'bare#hash', 'single value')
    assert edit.children[1].tokens == ('set', 'text', 'first\nend\nnext\nlast')
    assert edit.children[1].span.line_start == 4
    assert edit.children[1].span.line_end == 7


def test_crlf_bom_unicode_and_exact_byte_spans():
    raw = '﻿config x\r\n set name "雪"\r\nend\r\n'.encode()
    result = fortios.parse_config(raw)
    statement = result.nodes[0].children[0]
    assert statement.tokens == ('set', 'name', '雪')
    assert raw[statement.span.byte_start:statement.span.byte_end] == ' set name "雪"\r\n'.encode()
    assert result.source == raw
    assert result.sha256 == hashlib.sha256(raw).hexdigest()
    assert result.nodes[0].span.line_end == 3


def test_explicit_scope_and_unscoped_are_not_root_defaults():
    raw = 'config system interface\nend\nconfig global\n config x\n end\nend\nconfig vdom\n edit "blue"\n config x\n end\n next\nend\n'
    nodes = fortios.parse_config(raw).nodes
    assert nodes[0].scope == 'unresolved' and nodes[0].vdom is None
    assert nodes[1].scope == 'global' and nodes[1].children[0].scope == 'global'
    vdom = nodes[2].children[0]
    assert vdom.scope == 'vdom' and vdom.vdom == 'blue'
    assert vdom.children[0].vdom == 'blue'
    assert nodes[2].scope == 'unresolved'


def test_headers_comments_and_unknown_commands_survive():
    result = fortios.parse_config('#config-version=FGTTEST-7.4.3-FW-build2573-240201:opmode=0\n# comment\nconfig mystery\n unset x\n append future a b\n strange payload\nend\n')
    assert result.version == '7.4.3' and result.build == '2573'
    assert result.nodes[0].kind == 'comment'
    assert [n.tokens for n in result.nodes[2].children] == [('unset', 'x'), ('append', 'future', 'a', 'b'), ('strange', 'payload')]
    assert result.completeness == 'unknown'
    assert fortios.parse_config('# FortiOS 7.4.3\n').version is None
    assert fortios.parse_config('config x\n#config-version=FGTTEST-7.4.3-FW-build2573-x\nend\n').version is None


def test_conflicting_headers_remain_unknown():
    parsed = fortios.parse_config('#config-version=FGTTEST-7.4.3-FW-build2573-x\n#config-version=FGTTEST-7.2.1-FW-build1234-x\n')
    assert parsed.version is None and parsed.build is None
    assert len(parsed.header_facts) == 2


@pytest.mark.parametrize('raw,code,line', [
    ('config x\n set password "SECRET', 'unterminated_quote', 2),
    ('config x\n', 'unclosed_block', 1),
    ('end\n', 'unmatched_closer', 1),
    ('next\n', 'unmatched_closer', 1),
    ('config x\nnext\n', 'unmatched_closer', 2),
    ('config x\nedit a\nend\n', 'unmatched_closer', 3),
    ('edit a\nnext\n', 'invalid_structure', 1),
    ('config\nend\n', 'invalid_structure', 1),
    ('config x\nedit a b\n', 'invalid_structure', 2),
    ('config x\nend extra\n', 'invalid_structure', 2),
    ('set password SECRET\x00\n', 'invalid_control', 1),
    ('# SECRET\x7f\n', 'invalid_control', 1),
    (b'set x SECRET\xff', 'invalid_utf8', 1),
    ('set x \ud800', 'invalid_utf8', 1),
    ('set x SECRET\\', 'dangling_escape', 1),
])
def test_owned_sanitized_errors(raw, code, line):
    with pytest.raises(fortios.ParseError) as caught:
        fortios.parse_config(raw)
    error = caught.value
    assert error.code == code and error.line == line
    assert 'SECRET' not in str(error) + repr(error)
    assert error.__cause__ is None


@pytest.mark.parametrize('name,limit,raw,code', [
    ('MAX_SOURCE_BYTES', 8, 'set x abc', 'source_limit'),
    ('MAX_DEPTH', 1, 'config x\nconfig y\nend\nend\n', 'depth_limit'),
    ('MAX_NODES', 1, 'set x a\nset y b\n', 'node_limit'),
    ('MAX_TOKEN_BYTES', 3, 'set x abcd\n', 'token_limit'),
    ('MAX_STATEMENT_BYTES', 8, 'set x abc\n', 'statement_limit'),
    ('MAX_TOKENS', 3, 'set x a b\n', 'token_count_limit'),
])
def test_fixed_bounds(monkeypatch, name, limit, raw, code):
    monkeypatch.setattr(fortios, name, limit)
    with pytest.raises(fortios.ParseError) as caught:
        fortios.parse_config(raw)
    assert caught.value.code == code


def test_data_does_not_leak_in_reprs():
    result = fortios.parse_config('config SECRET\n edit SECRET\n set password SECRET\n next\nend\n')
    edit = result.nodes[0].children[0]
    for item in (result, result.nodes[0], edit, edit.children[0]):
        assert 'SECRET' not in repr(item)


def test_empty_source_and_unknown_backslash_escape():
    assert fortios.parse_config(b'').nodes == ()
    node = fortios.parse_config('set x "a\\qb"\n').nodes[0]
    assert node.tokens == ('set', 'x', 'a\\qb')
