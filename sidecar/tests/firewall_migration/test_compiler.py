"""Inline-only private fixtures; compiler tests deny all socket networking."""
from dataclasses import fields, is_dataclass, replace, FrozenInstanceError
import json
import re
import socket

import pytest

from ccie_sidecar.firewall_migration import compiler as c
from ccie_sidecar.firewall_migration.fortios import parse_config
from ccie_sidecar.firewall_migration.normalize import SourceScope, SourceDecisions, TypeDecision

FEATURES = ('network_objects', 'service_objects', 'interfaces_zones', 'static_routes',
            'access_policies', 'nat', 'identity', 'inspection')
SCOPE = dict(version=1, kind='scope', selected=['network_objects'],
             excluded=list(FEATURES[1:]), approved_dependencies=[])
GLOBAL = SourceScope('global')


@pytest.fixture(autouse=True)
def deny_network(monkeypatch):
    def deny(*args, **kwargs):
        raise AssertionError('network denied')
    for name in ('socket', 'create_connection', 'getaddrinfo', 'gethostbyname'):
        monkeypatch.setattr(socket, name, deny)


def address(name='host', value='192.0.2.10 255.255.255.255', extra=''):
    return f'config firewall address\n edit "{name}"\n set type ipmask\n set subnet {value}\n{extra} next\nend\n'


def group(name='g', members='host'):
    return f'config firewall addrgrp\n edit "{name}"\n set member {members}\n next\nend\n'


def compile(text, **kwargs):
    parsed = parse_config('config global\n' + text + 'end\n')
    return c.compile_ipv4_objects(parsed, selected_scope=GLOBAL, scope=SCOPE, **kwargs)


def test_literal_bodies_and_frozen_source_accounting():
    draft = compile(address() + address('net', '198.51.100.23 255.255.255.0'))
    assert draft is not None
    assert [r.status for r in draft.records] == ['candidate', 'candidate']
    host, net = draft.records
    assert host.body.to_dict() == {'name': host.generated_name, 'type': 'Host',
                                   'value': '192.0.2.10', 'overridable': False}
    assert net.body.to_dict() == {'name': net.generated_name, 'type': 'Network',
                                  'value': '198.51.100.0/24', 'overridable': False}
    assert net.original_ipv4 == ('198.51.100.23', '255.255.255.0')
    assert json.loads(json.dumps(host.body.to_dict()))['overridable'] is False
    assert not draft.blocked
    assert draft.draft and draft.source_only
    assert not any((draft.runnable, draft.approval, draft.target_verified, draft.full_schema_validated))
    with pytest.raises((FrozenInstanceError, AttributeError)):
        draft.runnable = True
    with pytest.raises(ValueError):
        replace(draft, approval=True)


def test_ordered_forward_direct_dependencies_not_cisco_objects():
    draft = compile(group(members='net host') + address() + address('net', '198.51.100.0 255.255.255.0'))
    g, h, n = draft.records
    assert g.status == 'candidate_template'
    assert g.body.to_dict() == {'name': g.generated_name, 'type': 'NetworkGroup', 'overridable': False}
    assert [(d.symbol, d.source_id, d.draft_id, d.kind) for d in g.dependencies] == [
        ('net', n.source_id, n.draft_id, 'Network'), ('host', h.source_id, h.draft_id, 'Host')]
    assert not g.post_ready
    assert 'objects' not in g.body.to_dict()


@pytest.mark.parametrize('text,code', [
    (address(extra=' set status disable\n'), 'unsupported_field'),
    (address(extra=' set private-key SUPERSECRET\n'), 'unsupported_field'),
    (address(extra=' unset subnet\n'), 'ambiguous_field_semantics'),
    (address().replace(' set type ipmask\n', ''), 'unknown_address_type'),
    (address().replace('ipmask', 'fqdn'), 'unsupported_address_type'),
    (address() + address(), 'duplicate_name'),
    (group(members='missing'), 'missing_member'),
    (group('a', 'b') + group('b', 'a'), 'cyclic_group_dependency'),
    (group('a', 'b') + group('b') + address(), 'nested_group_unsupported'),
    ('config firewall address6\n edit six\n set type ipprefix\n set ip6 2001:db8::/64\n next\nend\n', 'unsupported_address_table'),
])
def test_blocking_accounted_without_any(text, code):
    draft = compile(text)
    assert draft.blocked
    assert code in {i.code for i in draft.issues}
    assert any(r.status.startswith('blocked') for r in draft.records)
    assert 'ANY' not in repr(draft)


def test_ranges_endpoints_and_mixed_groups_never_partially_admitted():
    text = 'config firewall address\n edit r\n set type iprange\n set start-ip 192.0.2.1\n set end-ip 192.0.2.9\n next\nend\n'
    d = compile(group(members='host r absent') + address() + text)
    g, h, r = d.records
    assert r.range_endpoints == ('192.0.2.1', '192.0.2.9')
    assert r.body is None and r.status == 'blocked_no_candidate'
    assert [x.symbol for x in g.dependencies] == ['host', 'r', 'absent']
    assert g.status == 'blocked_candidate'
    assert not g.admitted and not r.admitted


def test_determinism_names_and_reverse_map():
    text = ''.join(address(n) for n in ('', '中文', 'A' * 100, 'a', 'A'))
    a, b = compile(text), compile(text)
    assert a == b
    names = [r.generated_name for r in a.records]
    assert len(set(names)) == len(names)
    assert all(re.fullmatch('[a-z][a-z0-9_]{0,63}', n) for n in names)
    assert [(r.source_id, r.source_name, r.generated_name) for r in a.records] == list(a.reverse_map)
    assert a.fingerprint != compile(text + '# changed\n').fingerprint


def test_collision_blocks_every_participant(monkeypatch):
    monkeypatch.setattr(c, '_name_digest', lambda identity: '0' * 24)
    d = compile(address('a-b') + address('a_b'))
    assert all(r.status == 'blocked_candidate' for r in d.records)
    assert all('candidate_name_collision' in r.reasons for r in d.records)


def test_actual_source_reparsed_and_stale_hash_rejected():
    p = parse_config('config global\n' + address() + 'end\n')
    forged = replace(p, nodes=())
    d = c.compile_ipv4_objects(forged, selected_scope=GLOBAL, scope=SCOPE)
    assert len(d.records) == 1
    with pytest.raises(c.CompilationError, match='source_hash'):
        c.compile_ipv4_objects(replace(p, sha256='0'*64), selected_scope=GLOBAL, scope=SCOPE)
    with pytest.raises(c.CompilationError, match='stale_decision'):
        c.compile_ipv4_objects(p, selected_scope=GLOBAL, scope=SCOPE,
                               decisions=SourceDecisions('0'*64))


def test_binding_and_empty_not_false_clear():
    p = parse_config(address())
    with pytest.raises(c.CompilationError, match='scope_binding'):
        c.compile_ipv4_objects(p, selected_scope=GLOBAL, scope=SCOPE,
                               decisions=SourceDecisions(p.sha256, SourceScope('vdom', 'wrong')))
    d = c.compile_ipv4_objects(p, selected_scope=GLOBAL, scope=SCOPE)
    assert d.blocked and len(d.records) == 1
    assert compile('').blocked
    assert compile('config firewall mystery-address\n edit x\n set secret HIDDEN\n next\nend\n').blocked


def test_other_vdom_and_explicit_exclusions():
    p = parse_config('config vdom\n edit a\n' + address() + 'next\n edit b\n' + address() + 'next\nend\n')
    d = c.compile_ipv4_objects(p, selected_scope=SourceScope('vdom', 'a'), scope=SCOPE)
    assert [r.status for r in d.records] == ['candidate', 'out_of_scope']
    scope = dict(SCOPE, selected=[], excluded=list(FEATURES))
    d = c.compile_ipv4_objects(p, selected_scope=SourceScope('vdom', 'a'), scope=scope)
    assert all(r.status == 'excluded' for r in d.records)
    assert d.blocked


def walk(value):
    yield value
    if is_dataclass(value):
        for f in fields(value):
            yield from walk(getattr(value, f.name))
    elif isinstance(value, (list, tuple)):
        for v in value:
            yield from walk(v)


def test_no_raw_source_unknown_operands_or_authority_anywhere():
    d = compile(address(extra=' set private-key SUPERSECRET\n set comment SECRETCOMMENT\n'))
    assert not any(isinstance(x, bytes) for x in walk(d))
    assert not any(isinstance(x, str) and ('SUPERSECRET' in x or 'SECRETCOMMENT' in x) for x in walk(d))
    assert 'host' not in repr(d) and '192.0.2' not in repr(d)
    assert not any(type(x).__name__ in ('ParsedConfig', 'Node') for x in walk(d))
    forbidden = {'artifact_id', 'approval_id', 'target_id', 'manifest', 'converted_revision'}
    assert forbidden.isdisjoint({f.name for x in walk(d) if is_dataclass(x) for f in fields(x)})


@pytest.mark.parametrize('cap', ['MAX_RECORDS', 'MAX_CANDIDATES', 'MAX_NAME_BYTES', 'MAX_REFERENCES', 'MAX_RECORD_BYTES'])
def test_budgets_fail_owned_no_truncation(monkeypatch, cap):
    monkeypatch.setattr(c, cap, 0)
    with pytest.raises(c.CompilationError, match='compiler_limit'):
        compile(group() + address())


def test_nonrecursive_nested_group_chain():
    d = compile(''.join(group('g'+str(i), 'g'+str(i+1)) for i in range(1100)) + group('g1100') + address())
    assert len(d.records) == 1102 and d.blocked


def test_table_and_root_mutations_block_explicit_candidates_and_parents():
    for text in ('delete hidden\n' + address() + group(),
                 address().replace(' edit', ' delete removed\n edit', 1) + group()):
        d = compile(text)
        assert d.blocked and len(d.records) == 2
        assert all(r.status == 'blocked_candidate' and not r.admitted for r in d.records)


def test_duplicate_members_and_append_symbols_never_dropped():
    d = compile(group(members='host host').replace(' next', ' append member absent\n next') + address())
    assert [r.symbol for r in d.records[0].dependencies] == ['host', 'host', 'absent']
    assert d.records[0].status == 'blocked_candidate'
    assert 'duplicate_member' in d.records[0].reasons


def test_unknown_empty_tables_and_unknown_family_block_without_leaking_operands():
    for text in ('config firewall address6\nend\n',
                 'config firewall6 privateoperand\n edit x\n set token SUPERSECRET\n next\nend\n'):
        d = compile(text + address())
        assert d.blocked
        assert 'unsupported_address_table' in {i.code for i in d.issues}
        assert not any(isinstance(x, str) and ('privateoperand' in x or 'SUPERSECRET' in x) for x in walk(d))


def test_bound_unscoped_source_and_decision_change_fingerprint():
    p = parse_config(address())
    d = c.compile_ipv4_objects(p, selected_scope=GLOBAL, scope=SCOPE,
                              decisions=SourceDecisions(p.sha256, GLOBAL))
    assert d.records[0].status == 'candidate' and not d.blocked
    p = parse_config(address().replace(' set type ipmask\n', ''))
    base = c.compile_ipv4_objects(p, selected_scope=GLOBAL, scope=SCOPE,
                                 decisions=SourceDecisions(p.sha256, GLOBAL))
    answered = c.compile_ipv4_objects(p, selected_scope=GLOBAL, scope=SCOPE,
        decisions=SourceDecisions(p.sha256, GLOBAL, (TypeDecision(base.records[0].source_id, 'ipmask'),)))
    assert base.fingerprint != answered.fingerprint
    # Deliberate ceiling: source type must still be explicit for a body candidate.
    assert answered.blocked and answered.records[0].body is None


def test_closed_feature_scope_and_owned_input_errors():
    p = parse_config('config global\n' + address() + 'end\n')
    for bad in (dict(SCOPE, selected=['network_objects', 'nat'], excluded=list(FEATURES[1:5]) + list(FEATURES[6:])),
                dict(SCOPE, selected=[], approved_dependencies=['network_objects'])):
        with pytest.raises(c.CompilationError, match='objects_only_scope'):
            c.compile_ipv4_objects(p, selected_scope=GLOBAL, scope=bad)
    for bad in (None, 'SUPERSECRET', replace(p, source='SUPERSECRET')):
        with pytest.raises(c.CompilationError) as error:
            c.compile_ipv4_objects(bad, selected_scope=GLOBAL, scope=SCOPE)
        assert 'SUPERSECRET' not in str(error.value)
    with pytest.raises(c.CompilationError):
        c.compile_ipv4_objects(p, selected_scope=GLOBAL, scope={})


def test_template_does_not_admit_blocked_literal_dependency():
    d = compile(group() + address(extra=' set status disable\n'))
    assert all(r.status == 'blocked_candidate' for r in d.records)
    assert d.records[0].dependencies[0].kind == 'Host'
    assert not any(r.admitted for r in d.records)


def test_issue_budget_fails_before_draft_output(monkeypatch):
    monkeypatch.setattr(c, 'MAX_ISSUES', 0)
    with pytest.raises(c.CompilationError, match='compiler_limit'):
        compile(group(members='missing'))
    with pytest.raises(c.CompilationError, match='compiler_limit'):
        compile('')


def test_source_and_compiler_version_invalidate(monkeypatch):
    original = compile(address())
    monkeypatch.setattr(c, 'COMPILER_VERSION', 'objects-candidate-test')
    changed = compile(address())
    assert changed.fingerprint != original.fingerprint
    assert changed.records[0].generated_name != original.records[0].generated_name
