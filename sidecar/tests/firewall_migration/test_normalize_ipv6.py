"""Synthetic explicit IPv6 prefix declarations and symbolic group assessment."""
import pytest

from ccie_sidecar.firewall_migration.fortios import parse_config
from ccie_sidecar.firewall_migration import normalize as n

BLUE = n.SourceScope('vdom', 'blue')
FEATURES = ('network_objects', 'service_objects', 'interfaces_zones', 'static_routes',
            'access_policies', 'nat', 'identity', 'inspection')


def scope(active=True, dependency=False):
    return dict(version=1, kind='scope', selected=['network_objects'] if active and not dependency else [],
                approved_dependencies=['network_objects'] if active and dependency else [],
                excluded=[f for f in FEATURES if f != 'network_objects' or not active])


def table(body, name='address6'):
    return f'config firewall {name}\n{body}end\n'


def entry(name='host6', fields='set type ipprefix\nset ip6 2001:db8::1234/64\n'):
    return f'edit "{name}"\n{fields}next\n'


def wrapped(text, vdom='blue'):
    return f'config vdom\nedit "{vdom}"\n{text}next\nend\n'


def assess(text, selection=None, selected=BLUE, decisions=None):
    return n.assess_ipv6_addresses(parse_config(text), selected_scope=selected,
                                   scope=scope() if selection is None else selection, decisions=decisions)


def codes(result):
    return {issue.code for issue in result.issues}


def test_explicit_ipv6_prefix_canonicalization_keeps_source_span_and_values():
    text = wrapped(table(entry()))
    result = assess(text)
    assert not result.blocked and result.assessment_only
    resource = result.resources[0]
    assert resource.kind == 'ipv6_network' and resource.network == '2001:db8::/64'
    item = result.items[0]
    field = next(f for f in item.fields if f.name == 'ip6')
    assert field.node.tokens == ('set', 'ip6', '2001:db8::1234/64')
    raw = result.source.source[field.node.span.byte_start:field.node.span.byte_end]
    assert raw == b'set ip6 2001:db8::1234/64\n'
    assert item.source_scope == BLUE and item.effective_scope == BLUE
    assert item.omitted_defaults == 'unknown'
    assert assess(text).resources[0].item_id == resource.item_id


@pytest.mark.parametrize('prefix,expected', [('::/0', '::/0'), ('ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff/128', 'ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff/128'),
                                            ('2001:db8::3/127', '2001:db8::2/127'), ('::ffff:192.0.2.1/128', '::ffff:c000:201/128')])
def test_explicit_prefix_boundaries(prefix, expected):
    result = assess(wrapped(table(entry(fields=f'set type ipprefix\nset ip6 {prefix}\n'))))
    assert result.resources[0].network == expected


@pytest.mark.parametrize('prefix', ['192.0.2.0/24', '2001:db8::/129', '2001:db8::/-1', '2001:db8::/+64',
                                    '2001:db8::/64.0', '2001:db8::/６４', 'fe80::1%eth0/64', 'fe80::1%1/128',
                                    '2001:db8::', '2001:db8::/64/64', 'bad/64', '/64', '::/', '::/ffff:ffff::',
                                    '2001:db8::/64 extra'])
def test_invalid_family_zone_arity_and_prefixes_block(prefix):
    result = assess(wrapped(table(entry(fields=f'set type ipprefix\nset ip6 {prefix}\n'))))
    assert 'invalid_ipv6_prefix' in codes(result) and result.blocked and not result.resources


def test_missing_type_is_unknown_and_source_bound_answer_has_provenance():
    parsed = parse_config(wrapped(table(entry(fields='set ip6 2001:db8::/64\n'))))
    before = n.assess_ipv6_addresses(parsed, selected_scope=BLUE, scope=scope())
    assert 'unknown_address_type' in codes(before) and not before.resources
    item_id = before.items[0].item_id
    answers = n.SourceDecisions(parsed.sha256, address_types=(n.TypeDecision(item_id, 'ipprefix'),))
    after = n.assess_ipv6_addresses(parsed, selected_scope=BLUE, scope=scope(), decisions=answers)
    assert after.resources[0].network == '2001:db8::/64'
    assert after.decisions == answers
    assert any(f.name == 'type' and f.node is None and f.provenance == 'operator' for f in after.items[0].fields)
    with pytest.raises(n.NormalizationError) as caught:
        n.assess_ipv6_addresses(parse_config(parsed.source + b'\n'), selected_scope=BLUE, scope=scope(), decisions=answers)
    assert caught.value.code == 'stale_decision' and caught.value.__context__ is None


def test_missing_prefix_never_becomes_default_route():
    result = assess(wrapped(table(entry(fields='set type ipprefix\n'))))
    assert 'unknown_ipv6_prefix' in codes(result) and not result.resources
    assert result.blocked


def test_header_is_not_evidence_for_missing_defaults():
    text = '#config-version=FGTTEST-7.6.0-FW-build1234-synthetic\n' + wrapped(table(entry(fields='')))
    result = assess(text)
    assert result.source.version == '7.6.0'
    assert 'unknown_address_type' in codes(result) and not result.resources


def test_decisions_cannot_override_explicit_type_or_target_ipv4_or_unknown_ids():
    parsed = parse_config(wrapped(table(entry()) + table(entry('v4', 'set type ipmask\nset subnet 192.0.2.1 255.255.255.255\n'), 'address')))
    before = n.assess_ipv6_addresses(parsed, selected_scope=BLUE, scope=scope())
    for item_id in [item.item_id for item in before.items] + ['0' * 64]:
        answer = n.SourceDecisions(parsed.sha256, address_types=(n.TypeDecision(item_id, 'ipprefix'),))
        with pytest.raises(n.NormalizationError) as caught:
            n.assess_ipv6_addresses(parsed, selected_scope=BLUE, scope=scope(), decisions=answer)
        assert caught.value.code == 'invalid_decision'


def test_ipv4_api_and_default_decision_acceptance_remain_unchanged():
    parsed = parse_config(wrapped(table(entry('v4', 'set subnet 192.0.2.1 255.255.255.255\n'), 'address')))
    item_id = n.assess_addresses(parsed, selected_scope=BLUE, scope=scope()).items[0].item_id
    bad = n.SourceDecisions(parsed.sha256, address_types=(n.TypeDecision(item_id, 'ipprefix'),))
    with pytest.raises(n.NormalizationError) as caught:
        n.assess_addresses(parsed, selected_scope=BLUE, scope=scope(), decisions=bad)
    assert caught.value.code == 'invalid_decision'
    good = n.SourceDecisions(parsed.sha256, address_types=(n.TypeDecision(item_id, 'ipmask'),))
    assert n.assess_addresses(parsed, selected_scope=BLUE, scope=scope(), decisions=good).resources[0].network == '192.0.2.1/32'


def test_exact_family_namespace_with_identical_names_and_forward_groups():
    text = wrapped(table('edit outer\nset member inner same\nnext\nedit inner\nset member same\nnext\n', 'addrgrp6')
                   + table(entry('same'))
                   + table(entry('same', 'set type ipmask\nset subnet 192.0.2.1 255.255.255.255\n'), 'address')
                   + table('edit outer\nset member same\nnext\n', 'addrgrp'))
    result = assess(text)
    assert not result.blocked and [r.name for r in result.resources] == ['outer', 'inner', 'same']
    assert result.resources[0].kind == 'ipv6_group'
    assert [m.name for m in result.resources[0].members] == ['inner', 'same']
    assert all(m.item_id in {r.item_id for r in result.resources} for m in result.resources[0].members)
    assert len(result.items) == 5


@pytest.mark.parametrize('member', ['missing', 'all', 'ALL', 'Host6', 'v4only'])
def test_unknown_builtin_case_and_cross_family_members_never_any(member):
    text = wrapped(table(entry('host6')) + table('edit g\nset member ' + member + '\nnext\n', 'addrgrp6')
                   + table(entry('v4only', 'set type ipmask\nset subnet 192.0.2.1 255.255.255.255\n'), 'address'))
    result = assess(text)
    assert 'missing_member' in codes(result) and [r.name for r in result.resources] == ['host6']


def test_cycles_duplicates_and_invalid_children_block_symbolically():
    cycle = assess(wrapped(table('edit a\nset member b\nnext\nedit b\nset member a\nnext\nedit c\nset member a\nnext\n', 'addrgrp6')))
    assert 'cyclic_group_dependency' in codes(cycle) and not cycle.resources
    duplicates = assess(wrapped(table(entry('same') + entry('same')) + table('edit g\nset member same\nnext\n', 'addrgrp6')))
    assert {'duplicate_name', 'ambiguous_member'} <= codes(duplicates) and not duplicates.resources
    child = assess(wrapped(table(entry('bad', 'set type ipprefix\nset ip6 INVALID\n')) + table('edit g\nset member bad\nnext\n', 'addrgrp6')))
    assert 'blocked_member' in codes(child) and not child.resources


def test_group_chain_is_iterative_not_flattened():
    groups = ''.join(f'edit g{i}\nset member g{i+1}\nnext\n' for i in range(1050))
    groups += 'edit g1050\nset member leaf\nnext\n'
    result = assess(wrapped(table(groups, 'addrgrp6') + table(entry('leaf'))))
    assert len(result.resources) == 1052 and not result.blocked
    assert sum(len(r.members) for r in result.resources) == 1051


def test_unknown_scope_explicit_binding_and_global_selection():
    parsed = parse_config(table(entry()))
    before = n.assess_ipv6_addresses(parsed, selected_scope=BLUE, scope=scope())
    assert 'unresolved_scope' in codes(before) and not before.resources
    answers = n.SourceDecisions(parsed.sha256, unscoped_binding=BLUE)
    after = n.assess_ipv6_addresses(parsed, selected_scope=BLUE, scope=scope(), decisions=answers)
    assert after.items[0].source_scope == n.SourceScope('unresolved')
    assert after.items[0].effective_scope == BLUE and after.items[0].scope_provenance == 'operator'
    assert len(after.resources) == 1
    global_text = 'config global\n' + table(entry()) + 'end\n'
    assert not assess(global_text).resources
    assert len(assess(global_text, selected=n.SourceScope('global')).resources) == 1


def test_excluded_network_scope_inventory_and_explicit_dependency():
    text = wrapped(table(entry()) + 'config vpn mystery\nedit SECRET\nset unknown field\nnext\nend\n')
    excluded = assess(text, selection=scope(False))
    assert not excluded.resources and any(item.key == 'SECRET' for item in excluded.items)
    assert excluded.items[0].disposition == 'not_selected'
    assert len(assess(text, selection=scope(dependency=True)).resources) == 1


@pytest.mark.parametrize('fields', ['set type iprange\nset start-ip ::1\nset end-ip ::2\n',
                                    'set type ipprefix extra\nset ip6 ::/0\n',
                                    'set type ipprefix\nset ip6 ::/0\nset ip6 ::/0\n',
                                    'set type ipprefix\nset type ipprefix\nset ip6 ::/0\n',
                                    'set type ipprefix\nset ip6 ::/0\nunset ip6\n',
                                    'set type ipprefix\nset ip6 ::/0\nappend member mystery\n',
                                    'set type ipprefix\nset ip6 ::/0\nset exclude enable\n',
                                    'set type fqdn\nset fqdn example.invalid\n'])
def test_unsupported_types_mutations_and_contradictory_fields_block(fields):
    result = assess(wrapped(table(entry(fields=fields))))
    assert result.blocked and not result.resources


def test_metadata_and_root_or_table_mutations_accounted():
    fields = 'set type ipprefix\nset ip6 ::1/128\nset comment synthetic\nset uuid synthetic\nset color 3\n'
    result = assess(wrapped(table(entry(fields=fields))))
    assert {f.name for f in result.items[0].fields if f.disposition == 'retained_metadata'} == {'comment', 'uuid', 'color'}
    for text in ('rename blue to red\n' + wrapped(table(entry())), wrapped(table(entry() + 'clone host6 to other\n'))):
        result = assess(text)
        assert result.blocked and not result.resources


@pytest.mark.parametrize('name,cap,text', [('MAX_ITEMS', 1, wrapped(table(entry('a') + entry('b')))),
                                         ('MAX_FIELDS', 1, wrapped(table(entry()))),
                                         ('MAX_REFERENCES', 1, wrapped(table('edit g\nset member a b\nnext\n', 'addrgrp6'))),
                                         ('MAX_VISITED_NODES', 1, wrapped(table(entry())))])
def test_shared_fixed_bounds(name, cap, text, monkeypatch):
    monkeypatch.setattr(n, name, cap)
    with pytest.raises(n.NormalizationError) as caught:
        assess(text)
    assert caught.value.code == 'assessment_limit'


def test_private_reprs_and_safe_errors():
    result = assess(wrapped(table(entry('SECRET'))))
    for value in (result, result.resources[0], result.items[0], result.items[0].fields[0], result.tables[0]):
        assert 'SECRET' not in repr(value)
    bad = scope()
    bad['selected'].append('SECRET')
    with pytest.raises(n.NormalizationError) as caught:
        assess('', selection=bad)
    assert caught.value.code == 'invalid_scope' and 'SECRET' not in repr(caught.value)
    assert caught.value.__context__ is None
