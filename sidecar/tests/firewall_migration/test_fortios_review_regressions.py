"""Review regressions; all source is synthetic and prior tests stay unchanged."""
import tracemalloc

import pytest

from ccie_sidecar.firewall_migration import fortios


def test_multibyte_source_exact_byte_boundary(monkeypatch):
    source = 'set x "😀"\n'
    size = len(source.encode('utf-8'))
    monkeypatch.setattr(fortios, 'MAX_SOURCE_BYTES', size)
    assert fortios.parse_config(source).source == source.encode('utf-8')
    monkeypatch.setattr(fortios, 'MAX_SOURCE_BYTES', size - 1)
    with pytest.raises(fortios.ParseError) as caught:
        fortios.parse_config(source)
    assert caught.value.code == 'source_limit'


def test_oversized_multibyte_rejection_does_not_allocate_full_copies(monkeypatch):
    cap = 65_536
    monkeypatch.setattr(fortios, 'MAX_SOURCE_BYTES', cap)
    source = '😀' * cap  # Allocate input before measuring the rejection path.
    tracemalloc.start()
    try:
        tracemalloc.reset_peak()
        baseline = tracemalloc.get_traced_memory()[0]
        with pytest.raises(fortios.ParseError) as caught:
            fortios.parse_config(source)
        peak = tracemalloc.get_traced_memory()[1] - baseline
    finally:
        tracemalloc.stop()
    assert caught.value.code == 'source_limit'
    # Broad allocation budget, not a timing/micro-allocation assertion. The old
    # encode+decode path allocated ~24x cap; counting needs no full-size copies.
    assert peak < cap * 8


def test_size_preflight_stops_before_invalid_suffix(monkeypatch):
    cap = 64
    monkeypatch.setattr(fortios, 'MAX_SOURCE_BYTES', cap)
    source = '😀' * (cap // 4 + 1) + '\ud800'
    with pytest.raises(fortios.ParseError) as caught:
        fortios.parse_config(source)
    assert caught.value.code == 'source_limit'
    assert caught.value.__context__ is None


@pytest.mark.parametrize('ending', [b'\n', b'\r\n', b'\r', b''])
def test_unquoted_trailing_backslash_rejected(ending):
    with pytest.raises(fortios.ParseError) as caught:
        fortios.parse_config(b'# synthetic\nset x SECRET' + bytes([92]) + ending)
    error = caught.value
    assert (error.code, error.line) == ('dangling_escape', 2)
    assert 'SECRET' not in str(error) + repr(error)
    assert error.__context__ is None and error.__cause__ is None


@pytest.mark.parametrize('ending', [b'\n', b'\r\n', b'\r'])
def test_quoted_backslash_and_physical_newline_still_preserved(ending):
    raw = b'set x "a' + bytes([92]) + ending + b'end' + ending + b'next"' + ending
    parsed = fortios.parse_config(raw)
    assert parsed.nodes[0].tokens == ('set', 'x', 'a\\' + ending.decode() + 'end' + ending.decode() + 'next')
    assert parsed.source == raw
    assert parsed.nodes[0].span.line_end == 3


def test_escaped_backslash_before_unquoted_newline_is_valid():
    parsed = fortios.parse_config(b'set x a' + bytes([92, 92, 10]))
    assert parsed.nodes[0].tokens == ('set', 'x', 'a\\')
