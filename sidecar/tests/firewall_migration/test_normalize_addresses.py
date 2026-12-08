"""Synthetic static-address assessment, not destination compilation."""
import pytest

from ccie_sidecar.firewall_migration.fortios import parse_config
from ccie_sidecar.firewall_migration import normalize as n

FEATURES = ('network_objects', 'service_objects', 'interfaces_zones', 'static_routes',
            'access_policies', 'nat', 'identity', 'inspection')
BLUE = n.SourceScope('vdom', 'blue')
GLOBAL = n.SourceScope('global')


def scope(*selected, dependencies=()):
    return dict(version=1, kind='scope', selected=list(selected),
                excluded=[x for x in FEATURES if x not in selected + dependencies],
                approved_dependencies=list(dependencies))


def address(name='host', fields='set type ipmask\nset subnet 192.0.2.99 255.255.255.0\n'):
    return f'edit "{name}"\n{fields}next\n'


def table(body, name='address'):
    return f'config firewall {name}\n{body}end\n'


def wrapped(text, name='blue'):
    return f'config vdom\nedit "{name}"\n{text}next\nend\n'


def assess(text, selected=BLUE, selection=None, decisions=None):
    return n.assess_addresses(parse_config(text), selected_scope=selected,
                              scope=scope('network_objects') if selection is None else selection,
                              decisions=decisions)


def codes(result):
    return {issue.code for issue in result.issues}


def test_static_network_preserves_host_bits_and_field_provenance():
    source = wrapped(table(address()))
    result = assess(source)
    assert len(result.resources) == 1
    resource = result.resources[0]
    assert (resource.kind, resource.network) == ('network', '192.0.2.0/24')
    item = next(item for item in result.items if item.key == 'host')
    subnet = next(field for field in item.fields if field.name == 'subnet')
    assert subnet.node.tokens == ('set', 'subnet', '192.0.2.99', '255.255.255.0')
    assert subnet.disposition == 'normalized' and subnet.provenance == 'explicit'
    assert resource.item_id == item.item_id
    assert item.source_scope == BLUE and item.effective_scope == BLUE
    assert result.source.source == source.encode()
    assert not result.blocked and result.assessment_only
    assert assess(source).resources[0].item_id == resource.item_id


@pytest.mark.parametrize('mask,expected', [('255.255.255.255', '/32'), ('0.0.0.0', '/0'), ('255.255.254.0', '/23')])
def test_contiguous_dotted_masks(mask, expected):
    result = assess(wrapped(table(address(fields=f'set type ipmask\nset subnet 192.0.2.1 {mask}\n'))))
    assert result.resources[0].network.endswith(expected)


@pytest.mark.parametrize('subnet', ['192.0.2.1 0.0.0.255', '192.0.2.1 255.0.255.0',
                                     '192.0.2.1 24', '192.0.2.1/24', 'bad 255.255.255.0',
                                     '2001:db8::1 ffff:ffff::', '192.0.2.1 255.255.255.0 extra'])
def test_bad_or_hostmask_subnets_block(subnet):
    result = assess(wrapped(table(address(fields=f'set type ipmask\nset subnet {subnet}\n'))))
    assert not result.resources and 'invalid_subnet' in codes(result) and result.blocked


def test_ranges_are_symbolic_and_ordered():
    result = assess(wrapped(table(address(fields='set type iprange\nset start-ip 192.0.2.1\nset end-ip 192.0.2.254\n'))))
    resource = result.resources[0]
    assert (resource.kind, resource.range_start, resource.range_end) == ('range', '192.0.2.1', '192.0.2.254')
    assert resource.network is None and resource.members == ()


@pytest.mark.parametrize('start,end', [('192.0.2.9', '192.0.2.1'), ('192.0.2.1', '2001:db8::1'), ('oops', '192.0.2.1')])
def test_invalid_ranges_block(start, end):
    result = assess(wrapped(table(address(fields=f'set type iprange\nset start-ip {start}\nset end-ip {end}\n'))))
    assert not result.resources and 'invalid_range' in codes(result)


def test_unknown_type_default_requires_hash_bound_per_item_answer():
    parsed = parse_config(wrapped(table(address(fields='set subnet 192.0.2.1 255.255.255.255\n'))))
    before = n.assess_addresses(parsed, selected_scope=BLUE, scope=scope('network_objects'))
    assert not before.resources and 'unknown_address_type' in codes(before)
    item = next(item for item in before.items if item.key == 'host')
    decisions = n.SourceDecisions(parsed.sha256, address_types=(n.TypeDecision(item.item_id, 'ipmask'),))
    after = n.assess_addresses(parsed, selected_scope=BLUE, scope=scope('network_objects'), decisions=decisions)
    assert after.resources[0].network == '192.0.2.1/32'
    assert after.decisions == decisions
    assert any(f.name == 'type' and f.provenance == 'operator' and f.node is None for f in after.items[0].fields)
    with pytest.raises(n.NormalizationError) as caught:
        n.assess_addresses(parse_config(parsed.source + b'\n'), selected_scope=BLUE,
                           scope=scope('network_objects'), decisions=decisions)
    assert caught.value.code == 'stale_decision'


def test_unscoped_needs_explicit_binding_and_global_never_leaks_into_vdom():
    parsed = parse_config(table(address()))
    before = n.assess_addresses(parsed, selected_scope=BLUE, scope=scope('network_objects'))
    assert 'unresolved_scope' in codes(before) and not before.resources
    decisions = n.SourceDecisions(parsed.sha256, unscoped_binding=BLUE)
    after = n.assess_addresses(parsed, selected_scope=BLUE, scope=scope('network_objects'), decisions=decisions)
    assert len(after.resources) == 1
    assert after.items[0].source_scope == n.SourceScope('unresolved')
    assert after.items[0].effective_scope == BLUE and after.items[0].scope_provenance == 'operator'
    global_text = 'config global\n' + table(address()) + 'end\n'
    assert not assess(global_text).resources
    assert len(assess(global_text, selected=GLOBAL).resources) == 1


def test_whole_source_inventory_even_when_excluded():
    text = wrapped(table(address()) + table('edit S\nset protocol TCP/UDP/SCTP\nnext\n', 'service custom')
                   + 'config vpn ipsec phase1-interface\nedit VPN\nset mystery value\nnext\nend\n')
    result = assess(text, selection=scope('service_objects'))
    assert not result.resources
    assert {t.feature for t in result.tables} >= {'network_objects', 'service_objects', None}
    assert any(item.key == 'VPN' for item in result.items)
    assert any(item.disposition == 'not_selected' for item in result.items if item.key == 'host')
    assert result.selection.selected == ('service_objects',)
    assert 'network_objects' in result.selection.excluded
    assert any(f.node.tokens == ('set', 'mystery', 'value') for item in result.items for f in item.fields)


def test_explicit_dependency_selection_retained():
    result = assess(wrapped(table(address())), selection=scope('access_policies', dependencies=('network_objects',)))
    assert len(result.resources) == 1
    assert result.selection.approved_dependencies == ('network_objects',)


def test_forward_nested_groups_keep_exact_symbolic_members():
    groups = 'edit outer\nset member inner Host\nnext\nedit inner\nset member Host\nnext\n'
    result = assess(wrapped(table(groups, 'addrgrp') + table(address('Host'))))
    assert not result.blocked
    assert [r.name for r in result.resources] == ['outer', 'inner', 'Host']
    outer = result.resources[0]
    assert outer.kind == 'group' and [m.name for m in outer.members] == ['inner', 'Host']
    assert all(m.item_id in {r.item_id for r in result.resources} for m in outer.members)
    assert outer.network is None


@pytest.mark.parametrize('member', ['missing', 'all', 'host'])
def test_missing_builtin_and_case_mismatch_refs_are_questions(member):
    result = assess(wrapped(table(address('Host')) + table(f'edit g\nset member {member}\nnext\n', 'addrgrp')))
    assert 'missing_member' in codes(result) and result.blocked
    assert [r.name for r in result.resources] == ['Host']


def test_cycles_and_dependents_block_without_flattening():
    groups = 'edit a\nset member b\nnext\nedit b\nset member a\nnext\nedit outer\nset member a\nnext\n'
    result = assess(wrapped(table(groups, 'addrgrp')))
    assert not result.resources and 'cyclic_group_dependency' in codes(result)
    assert result.blocked


def test_long_forward_chain_is_iterative(monkeypatch):
    groups = ''.join(f'edit g{i}\nset member g{i+1}\nnext\n' for i in range(1100))
    groups += 'edit g1100\nset member Host\nnext\n'
    result = assess(wrapped(table(groups, 'addrgrp') + table(address('Host'))))
    assert len(result.resources) == 1102 and not result.blocked
    assert sum(len(r.members) for r in result.resources) == 1101


def test_duplicate_names_across_tables_and_references_never_last_win():
    result = assess(wrapped(table(address('same') + address('same'))
                            + table('edit g\nset member same\nnext\n', 'addrgrp')))
    assert 'duplicate_name' in codes(result) and 'ambiguous_member' in codes(result)
    assert not result.resources
    assert len([i for i in result.items if i.key == 'same']) == 2


@pytest.mark.parametrize('fields', [
    'set type ipmask\nset type ipmask\nset subnet 192.0.2.1 255.255.255.255\n',
    'set type ipmask\nset subnet 192.0.2.1 255.255.255.255\nunset subnet\n',
    'set type ipmask\nset subnet 192.0.2.1 255.255.255.255\nappend tag unknown\n',
    'set type ipmask\nset subnet 192.0.2.1 255.255.255.255\nset associated-interface port1\n',
    'set type fqdn\nset fqdn example.invalid\n',
    'set type ipmask\nset subnet 192.0.2.1 255.255.255.255\nset exclude enable\n',
])
def test_material_ambiguity_or_unsupported_fields_block(fields):
    result = assess(wrapped(table(address(fields=fields))))
    assert result.blocked and not result.resources
    assert all(f.disposition in ('normalized', 'blocked', 'retained_metadata', 'pending')
               for item in result.items for f in item.fields)


@pytest.mark.parametrize('verb', ['rename host to other', 'clone host to other', 'delete host', 'unset x'])
def test_table_mutations_block_affected_scope(verb):
    result = assess(wrapped(table(address() + verb + '\n')))
    assert 'ambiguous_table_semantics' in codes(result) and not result.resources


def test_metadata_is_explicitly_retained_and_unknown_sections_pending():
    fields = 'set type ipmask\nset subnet 192.0.2.1 255.255.255.255\nset comment "synthetic"\nset uuid 00000000\nset color 3\n'
    result = assess(wrapped(table(address(fields=fields)) + table(address('v6', 'set ip6 2001:db8::/64\n'), 'address6')))
    host = next(item for item in result.items if item.key == 'host')
    assert {f.name for f in host.fields if f.disposition == 'retained_metadata'} == {'comment', 'uuid', 'color'}
    assert 'unsupported_address_table' in codes(result) and result.blocked
    assert [r.name for r in result.resources] == ['host']  # Partial assessment, never category-ready.


@pytest.mark.parametrize('constant,cap,source', [
    ('MAX_ITEMS', 1, wrapped(table(address('a') + address('b')))),
    ('MAX_FIELDS', 1, wrapped(table(address()))),
    ('MAX_REFERENCES', 1, wrapped(table('edit g\nset member a b\nnext\n', 'addrgrp'))),
    ('MAX_VISITED_NODES', 1, wrapped(table(address()))),
])
def test_fixed_assessment_bounds(monkeypatch, constant, cap, source):
    monkeypatch.setattr(n, constant, cap)
    with pytest.raises(n.NormalizationError) as caught:
        assess(source)
    assert caught.value.code == 'assessment_limit'


def test_ipv6_namespace_does_not_resolve_or_shadow_ipv4_members():
    text = wrapped(table(address('same')) + table(address('same', 'set ip6 2001:db8::/64\n'), 'address6')
                   + table('edit g\nset member same\nnext\n', 'addrgrp'))
    result = assess(text)
    assert [r.name for r in result.resources] == ['same', 'g']
    assert 'unsupported_address_table' in codes(result)
    assert 'ambiguous_member' not in codes(result)


@pytest.mark.parametrize('prefix', ['rename blue to red\n', 'append x y\n'])
def test_unscoped_top_level_mutations_prevent_address_candidates(prefix):
    result = assess(prefix + wrapped(table(address())))
    assert 'ambiguous_source_semantics' in codes(result)
    assert not result.resources


def test_vdom_wrapper_mutation_prevents_candidates_for_that_scope():
    text = 'config vdom\nrename blue to red\nedit blue\n' + table(address()) + 'next\nend\n'
    result = assess(text)
    assert 'ambiguous_scope_semantics' in codes(result) and not result.resources


def test_empty_group_and_invalidated_child_block_dependents():
    text = wrapped(table(address('bad', 'set type ipmask\nset subnet invalid invalid\n'))
                   + table('edit empty\nnext\nedit parent\nset member bad\nnext\n', 'addrgrp'))
    result = assess(text)
    assert not result.resources
    assert {'invalid_subnet', 'missing_member', 'blocked_member'} <= codes(result)


def test_supplied_type_decision_cannot_override_explicit_source_or_unknown_item():
    parsed = parse_config(wrapped(table(address())))
    result = n.assess_addresses(parsed, selected_scope=BLUE, scope=scope('network_objects'))
    for item_id in (result.items[0].item_id, '0' * 64):
        decisions = n.SourceDecisions(parsed.sha256, address_types=(n.TypeDecision(item_id, 'iprange'),))
        with pytest.raises(n.NormalizationError) as caught:
            n.assess_addresses(parsed, selected_scope=BLUE, scope=scope('network_objects'), decisions=decisions)
        assert caught.value.code == 'invalid_decision'


def test_errors_and_reprs_are_safe_and_scope_uses_frozen_contract():
    result = assess(wrapped(table(address('SECRET', 'set type ipmask\nset subnet SECRET SECRET\n'))))
    for value in (result, result.items[0], result.items[0].fields[0], result.tables[0], result.issues[0], BLUE):
        assert 'SECRET' not in repr(value)
    invalid_scope = scope('network_objects')
    invalid_scope['selected'].append('SECRET')
    with pytest.raises(n.NormalizationError) as caught:
        assess('', selection=invalid_scope)
    assert caught.value.code == 'invalid_scope'
    assert 'SECRET' not in repr(caught.value) + str(caught.value)
    assert caught.value.__context__ is None
