"""Synthetic declaration evidence only; no effective forwarding assertions."""
import pytest

from ccie_sidecar.firewall_migration.fortios import parse_config
from ccie_sidecar.firewall_migration.normalize import SourceScope, NormalizationError
from ccie_sidecar.firewall_migration import networking as n

BLUE = SourceScope('vdom', 'blue')
FEATURES = ('network_objects', 'service_objects', 'interfaces_zones', 'static_routes',
            'access_policies', 'nat', 'identity', 'inspection')


def scope(*active):
    return dict(version=1, kind='scope', selected=list(active), approved_dependencies=[],
                excluded=[f for f in FEATURES if f not in active])


def entry(name, fields):
    return f'edit "{name}"\n{fields}\nnext\n'


def table(path, body):
    return f'config {path}\n{body}end\n'


def vdom(body, name='blue'):
    return f'config vdom\nedit {name}\n{body}next\nend\n'


def physical(name='port1', assignment='blue'):
    return entry(name, f'set type physical\nset mode static\nset status up\nset vdom {assignment}\nset ip 192.0.2.17 255.255.255.0')


def vlan(parent='port1', vlanid='100'):
    return entry('v100', f'set type vlan\nset mode static\nset status up\nset vdom blue\nset ip 198.51.100.19 255.255.255.0\nset interface {parent}\nset vlanid {vlanid}')


def zone(members='port1 v100'):
    return table('system zone', entry('inside', f'set interface {members}'))


def route(fields=''):
    return table('router static', entry('1', 'set dst 203.0.113.0 255.255.255.0\nset gateway 192.0.2.1\nset device port1\nset status enable' + fields))


def assess(text, decisions=None, selection=None, selected=BLUE):
    return n.assess_networking(parse_config(text), selected_scope=selected,
        scope=scope('interfaces_zones', 'static_routes') if selection is None else selection,
        decisions=decisions)


def codes(result):
    return {issue.code for issue in result.issues}


def test_explicit_global_assignment_host_vlan_zone_route():
    text = 'config global\n' + table('system interface', physical() + vlan()) + 'end\n'
    text += vdom(zone() + route())
    result = assess(text)
    assert not result.blocked
    assert result.assessment_only and not result.effective_resolved
    resources = {r.name: r for r in result.resources}
    assert set(resources) == {'port1', 'v100', 'inside', '1'}
    host = resources['port1']
    assert (host.address, host.netmask, host.prefix_length) == ('192.0.2.17', '255.255.255.0', 24)
    assert host.assigned_scope == BLUE and host.mode == 'static' and host.status == 'up'
    assert resources['v100'].vlan_id == 100
    assert resources['v100'].parent.item_id == host.item_id
    assert [m.name for m in resources['inside'].members] == ['port1', 'v100']
    assert resources['1'].destination == '203.0.113.0/24'
    assert resources['1'].gateway == '192.0.2.1'
    assert resources['1'].device.item_id == host.item_id
    item = next(i for i in result.items if i.key == 'port1')
    assert item.source_scope == SourceScope('global') and item.effective_scope == BLUE
    assert item.omitted_defaults == 'unknown'
    assert '192.0.2.17' not in repr(result) + repr(host)


def test_namespace_collisions_never_fall_back_across_domains_or_case():
    text = 'config global\n' + table('system interface', physical('port1', 'red')) + 'end\n'
    text += vdom(table('system interface', physical('Port1')) + zone('port1'), 'blue')
    text += vdom(table('system interface', physical('port1', 'red')), 'red')
    result = assess(text)
    assert codes(result) == {'missing_interface'}
    assert [(r.name, r.kind) for r in result.resources] == [('Port1', 'physical')]
    assert {i.disposition for i in result.items if i.key == 'port1'} == {'out_of_scope'}


def test_unwrapped_source_needs_exact_source_binding_and_keeps_provenance():
    text = table('system interface', physical())
    parsed = parse_config(text)
    before = assess(text)
    assert before.blocked and not before.resources and 'unresolved_scope' in codes(before)
    result = assess(text, n.NetworkDecisions(parsed.sha256, BLUE))
    assert not result.blocked and result.resources[0].address == '192.0.2.17'
    assert result.items[0].source_scope == SourceScope('unresolved')
    assert result.items[0].scope_provenance == 'operator'
    wrong = assess(text, n.NetworkDecisions(parsed.sha256, SourceScope('vdom', 'red')), selected=SourceScope('vdom', 'red'))
    assert wrong.blocked and not wrong.resources and 'invalid_vdom_assignment' in codes(wrong)
    with pytest.raises(NormalizationError) as error:
        assess(text + '# changed\n', n.NetworkDecisions(parsed.sha256, BLUE))
    assert error.value.code == 'stale_decision'


@pytest.mark.parametrize('field', ['type', 'mode', 'status', 'vdom', 'ip'])
def test_missing_interface_material_is_never_defaulted(field):
    lines = physical().splitlines()
    text = table('system interface', '\n'.join(line for line in lines if not line.startswith('set ' + field + ' ')) + '\n')
    result = assess(vdom(text))
    assert result.blocked and not result.resources
    assert 'missing_material_field' in codes(result)
    assert any(f.name == field and f.node is None and f.provenance == 'unknown' for f in result.items[0].fields)


@pytest.mark.parametrize('old,new,code', [
    ('set mode static', 'set mode dhcp', 'unsupported_interface_mode'),
    ('set status up', 'set status auto', 'invalid_interface_status'),
    ('set type physical', 'set type aggregate', 'unsupported_interface_type'),
    ('set vdom blue', 'set vdom red', 'invalid_vdom_assignment'),
    ('set ip 192.0.2.17 255.255.255.0', 'set ip 192.0.2.17/24', 'invalid_interface_ip'),
    ('set ip 192.0.2.17 255.255.255.0', 'set ip 192.0.2.17 0.0.0.255', 'invalid_interface_ip'),
    ('set ip 192.0.2.17 255.255.255.0', 'set ip 192.0.2.17 255.0.255.0', 'invalid_interface_ip'),
    ('set ip 192.0.2.17 255.255.255.0', 'set ip 999.0.2.17 255.255.255.0', 'invalid_interface_ip'),
    ('set ip 192.0.2.17 255.255.255.0', 'set ip 192.0.2.17 24', 'invalid_interface_ip'),
    ('set mode static', 'set mode static extra', 'unsupported_interface_mode'),
])
def test_unsupported_or_malformed_interface_forms(old, new, code):
    result = assess(vdom(table('system interface', physical().replace(old, new))))
    assert result.blocked and not result.resources and code in codes(result)


@pytest.mark.parametrize('extra,code', [
    ('set status down', 'duplicate_field'),
    ('unset status', 'ambiguous_field_semantics'),
    ('append ip 192.0.2.2 255.255.255.0', 'ambiguous_field_semantics'),
    ('set allowaccess ping ssh', 'unsupported_field'),
    ('set secondary-IP enable', 'unsupported_field'),
    ('set dhcp-relay-service enable', 'unsupported_field'),
    ('set member port2', 'unsupported_field'),
    ('config secondaryip\nedit 1\nset ip 198.51.100.1 255.255.255.0\nnext\nend', 'ambiguous_field_semantics'),
])
def test_material_unknowns_and_mutations_block_interface_and_dependents(extra, code):
    body = physical().replace('next\n', extra + '\nnext\n')
    result = assess(vdom(table('system interface', body + vlan()) + zone() + route()))
    assert result.blocked and not result.resources and code in codes(result)
    assert 'blocked_interface' in codes(result)
    assert any(f.disposition == 'blocked' for f in result.items[0].fields)


@pytest.mark.parametrize('extra', ['set distance 10', 'set priority 2', 'set blackhole enable',
                                   'set gateway 192.0.2.2', 'append device port2'])
def test_unsupported_route_semantics_are_blockers(extra):
    result = assess(vdom(table('system interface', physical()) + route('\n' + extra)))
    assert result.blocked and [r.name for r in result.resources] == ['port1']
    assert next(i for i in result.items if i.key == '1').disposition == 'blocked'


@pytest.mark.parametrize('old,new,code', [
    ('203.0.113.0 255.255.255.0', '203.0.113.17 255.255.255.0', 'unaligned_route_destination'),
    ('203.0.113.0 255.255.255.0', '203.0.113.0 255.0.255.0', 'invalid_route_destination'),
    ('203.0.113.0 255.255.255.0', '203.0.113.0/24', 'invalid_route_destination'),
    ('set gateway 192.0.2.1', 'set gateway 2001:db8::1', 'invalid_gateway'),
    ('set gateway 192.0.2.1', 'set gateway 192.0.2.1 192.0.2.2', 'invalid_gateway'),
    ('set device port1', 'set device port1 port2', 'invalid_device'),
    ('set status enable', 'set status up', 'invalid_route_status'),
])
def test_invalid_routes_do_not_become_default_routes(old, new, code):
    result = assess(vdom(table('system interface', physical()) + route().replace(old, new)))
    assert result.blocked and [r.name for r in result.resources] == ['port1']
    assert code in codes(result)


@pytest.mark.parametrize('field', ['dst', 'gateway', 'device', 'status'])
def test_missing_route_fields_block(field):
    text = '\n'.join(line for line in route().splitlines() if not line.startswith('set ' + field + ' ')) + '\n'
    result = assess(vdom(table('system interface', physical()) + text))
    assert result.blocked and [r.name for r in result.resources] == ['port1']
    assert 'missing_material_field' in codes(result)


@pytest.mark.parametrize('tag', ['0', '4095', '-1', '+1', '1.0', 'all', '100 extra', '9' * 5000])
def test_invalid_vlan_tags(tag):
    result = assess(vdom(table('system interface', physical() + vlan(vlanid=tag))))
    assert result.blocked and [r.name for r in result.resources] == ['port1']
    assert 'invalid_vlan_id' in codes(result)


@pytest.mark.parametrize('parent', ['missing', 'Port1', 'v100', 'inside'])
def test_vlan_parent_requires_exact_same_domain_physical_declaration(parent):
    result = assess(vdom(table('system interface', physical() + vlan(parent=parent)) + zone('port1')))
    assert result.blocked and {r.name for r in result.resources} == {'port1', 'inside'}
    assert {'missing_interface', 'incompatible_parent'} & codes(result)


def test_cross_domain_references_block_vlan_zone_and_route():
    text = 'config global\n' + table('system interface', physical(assignment='red')) + 'end\n'
    text += vdom(table('system interface', vlan()) + zone('port1') + route())
    result = assess(text)
    assert result.blocked and not result.resources and codes(result) == {'missing_interface'}


@pytest.mark.parametrize('members', ['', 'port1 port1', 'any', 'Port1'])
def test_zone_missing_duplicate_builtin_or_case_mismatch_members(members):
    result = assess(vdom(table('system interface', physical()) + zone(members)))
    assert result.blocked and [r.name for r in result.resources] == ['port1']


def test_zone_intrazone_is_accounted_not_interpreted():
    text = zone('port1').replace('next\n', 'set intrazone allow\nnext\n')
    result = assess(vdom(table('system interface', physical()) + text))
    assert result.blocked and 'unsupported_field' in codes(result)
    assert next(f for i in result.items if i.key == 'inside' for f in i.fields if f.name == 'intrazone').disposition == 'blocked'


def test_duplicate_interfaces_across_global_assignment_and_vdom_block_dependents():
    text = 'config global\n' + table('system interface', physical()) + 'end\n'
    text += vdom(table('system interface', physical()) + zone('port1') + route())
    result = assess(text)
    assert not result.resources
    assert {'duplicate_name', 'ambiguous_interface'} <= codes(result)
    assert len([i for i in result.items if i.key == 'port1']) == 2


@pytest.mark.parametrize('mutation', ['delete port1', 'rename port1 to other', 'clone port1 to other'])
def test_table_mutations_block_repeated_table_path_and_dependents(mutation):
    text = table('system interface', physical()) + table('system interface', mutation + '\n')
    result = assess(vdom(text + route()))
    assert result.blocked and not result.resources and 'ambiguous_table_semantics' in codes(result)


@pytest.mark.parametrize('prefix', ['delete blue\n', 'config global\nunset vdom\nend\n'])
def test_root_and_wrapper_mutations_block_selected_declarations(prefix):
    result = assess(prefix + vdom(table('system interface', physical())))
    assert result.blocked and not result.resources
    assert {'ambiguous_source_semantics', 'ambiguous_scope_semantics'} & codes(result)


def test_inactive_features_keep_inventory_and_do_not_supply_route_dependencies():
    text = vdom(table('system interface', physical()) + route())
    inactive = assess(text, selection=scope('network_objects'))
    assert not inactive.blocked and not inactive.resources
    assert all(i.disposition == 'not_selected' for i in inactive.items)
    route_only = assess(text, selection=scope('static_routes'))
    assert route_only.blocked and not route_only.resources and 'missing_interface' in codes(route_only)
    approved = scope('static_routes')
    approved['excluded'].remove('interfaces_zones')
    approved['approved_dependencies'] = ['interfaces_zones']
    assert len(assess(text, selection=approved).resources) == 2


def test_static6_and_unsupported_tables_remain_visible_without_operand_projection():
    unsupported = table('router static6', entry('v6', 'set dst 2001:db8::/64\nset device port1'))
    unknown = table('router policy', entry('pbr', 'set input-device port1\nset output-device port2'))
    result = assess(vdom(unsupported + unknown))
    assert result.blocked and not result.resources and 'unsupported_network_table' in codes(result)
    assert {t.path for t in result.tables} >= {('router', 'static6'), ('router', 'policy')}
    assert next(i for i in result.items if i.key == 'v6').disposition == 'blocked'
    assert next(i for i in result.items if i.key == 'pbr').disposition == 'blocked'
    assert '2001:db8' not in repr(result)


def test_empty_selected_static6_table_is_still_unsupported():
    result = assess(vdom(table('router static6', '')))
    assert result.blocked and 'unsupported_network_table' in codes(result)


@pytest.mark.parametrize('decisions', [object(), n.NetworkDecisions('0' * 64), n.NetworkDecisions('', SourceScope('unresolved'))])
def test_invalid_decisions_fail_with_owned_code(decisions):
    with pytest.raises(NormalizationError):
        assess(vdom(table('system interface', physical())), decisions)


def test_explicit_down_interface_disabled_route_and_zero_prefix_are_literal_facts():
    text = table('system interface', physical().replace('status up', 'status down').replace('255.255.255.0', '0.0.0.0'))
    text += route().replace('203.0.113.0 255.255.255.0', '0.0.0.0 0.0.0.0').replace('status enable', 'status disable')
    result = assess(vdom(text))
    assert not result.blocked and len(result.resources) == 2
    assert result.resources[0].address == '192.0.2.17' and result.resources[0].prefix_length == 0
    assert result.resources[0].status == 'down' and result.resources[1].status == 'disable'
    assert result.resources[1].destination == '0.0.0.0/0' and not result.effective_resolved


def test_unrelated_vdom_table_mutation_does_not_taint_selected_vdom():
    text = vdom(table('system interface', physical()))
    text += vdom(table('system interface', 'delete other\n'), 'red')
    result = assess(text)
    assert not result.blocked and len(result.resources) == 1


@pytest.mark.parametrize('body', [physical() + physical(),
                                 physical() + entry('port1', 'set interface port1')])
def test_duplicate_names_in_interface_zone_namespace_block(body):
    # Separate table case is below; this case keeps even incompatible edits visible.
    result = assess(vdom(table('system interface', body)))
    assert result.blocked and not result.resources and 'duplicate_name' in codes(result)


def test_zone_name_collision_and_zone_as_route_device_cannot_resolve():
    text = table('system interface', physical()) + zone('port1').replace('inside', 'port1') + route()
    result = assess(vdom(text))
    assert result.blocked and not result.resources and 'duplicate_name' in codes(result)
    result = assess(vdom(table('system interface', physical()) + zone('port1') + route().replace('set device port1', 'set device inside')))
    assert 'missing_interface' in codes(result) and not any(r.kind == 'static_route' for r in result.resources)


@pytest.mark.parametrize('name', ['interface', 'vlanid'])
def test_vlan_missing_parent_or_tag_is_not_filled(name):
    body = '\n'.join(line for line in vlan().splitlines() if not line.startswith('set ' + name + ' ')) + '\n'
    result = assess(vdom(table('system interface', physical() + body)))
    assert result.blocked and [r.name for r in result.resources] == ['port1']
    assert 'missing_material_field' in codes(result)


def test_global_wrapper_without_assignment_is_not_selected_vdom():
    body = physical().replace('set vdom blue\n', '')
    result = assess('config global\n' + table('system interface', body) + 'end\n')
    assert result.blocked and not result.resources and 'unresolved_scope' in codes(result)
    assert result.items[0].source_scope == SourceScope('global')
    assert result.items[0].effective_scope == SourceScope('unresolved')


def test_duplicate_vdom_assignment_cannot_choose_first_or_last():
    body = physical().replace('set vdom blue', 'set vdom blue\nset vdom red')
    result = assess(vdom(table('system interface', body) + route()))
    assert result.blocked and not result.resources
    assert 'duplicate_field' in codes(result) and 'invalid_vdom_assignment' in codes(result)


def test_reference_budget_fails_closed_without_truncation(monkeypatch):
    monkeypatch.setattr(n, 'MAX_REFERENCES', 2)
    text = table('system interface', physical() + vlan()) + zone() + route()
    with pytest.raises(NormalizationError) as error:
        assess(vdom(text))
    assert error.value.code == 'assessment_limit'


def test_unknown_unrelated_table_values_stay_only_in_retained_inventory():
    text = table('unrecognized feature', entry('opaque', 'set password SYNTHETIC_PRIVATE_VALUE'))
    result = assess(vdom(table('system interface', physical()) + text))
    assert not result.blocked and [r.name for r in result.resources] == ['port1']
    assert next(i for i in result.items if i.key == 'opaque').disposition == 'pending'
    assert 'SYNTHETIC_PRIVATE_VALUE' not in repr(result) + repr(result.items) + repr(result.resources)


def test_route_device_must_not_be_an_empty_named_interface():
    result = assess(vdom(table('system interface', physical(name=''))))
    assert result.blocked and not result.resources and 'invalid_declaration_name' in codes(result)
