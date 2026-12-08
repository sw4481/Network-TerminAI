"""Synthetic source-only NAT checks; no target or traffic certification."""
import pytest
from ccie_sidecar.firewall_migration.fortios import parse_config
from ccie_sidecar.firewall_migration.normalize import SourceScope, NormalizationError
from ccie_sidecar.firewall_migration import nat as n

BLUE = SourceScope('vdom', 'blue')
FEATURES = ('network_objects', 'service_objects', 'interfaces_zones', 'static_routes',
            'access_policies', 'nat', 'identity', 'inspection')
VIP = ('set type static-nat\nset extip 198.51.100.20\nset mappedip 10.0.0.20\n'
       'set extintf WAN\nset portforward enable\nset protocol tcp\nset extport 8443\nset mappedport 443')


def table(path, body):
    return f'config {path}\n{body}\nend\n'


def entry(body, name='web'):
    return f'edit "{name}"\n{body}\nnext\n'


def vdom(body, name='blue'):
    return f'config vdom\nedit {name}\n{body}next\nend\n'


def assess(body, decisions=None, selected=True, wrapped=True):
    return n.assess_nat(parse_config(vdom(body) if wrapped else body), selected_scope=BLUE,
        scope=dict(version=1, kind='scope', selected=['nat'] if selected else [],
                   approved_dependencies=[], excluded=[f for f in FEATURES if f != 'nat' or not selected]),
        decisions=decisions)


def codes(result):
    return {i.code for i in result.issues}


def test_complete_literal_is_retained_despite_effective_blockers():
    result = assess(table('firewall vip', entry(VIP)))
    assert result.resources[0].declaration_complete
    assert result.resources[0].external_ip == '198.51.100.20'
    assert result.blocked and result.assessment_only and not result.effective_resolved
    assert 'effective_nat_semantics_unresolved' in codes(result)


@pytest.mark.parametrize('protocol', ['tcp', 'udp'])
def test_independent_conditional_tuple(protocol):
    vip = assess(table('firewall vip', entry(VIP.replace('protocol tcp', 'protocol ' + protocol)))).resources[0]
    original = n.FlowTuple(protocol, '192.0.2.10', 53000, '198.51.100.20', 8443)
    assert n.conditional_destination_rewrite(vip, original) == n.FlowTuple(
        protocol, '192.0.2.10', 53000, '10.0.0.20', 443)
    for packet in (n.FlowTuple('icmp', '192.0.2.10', 53000, '198.51.100.20', 8443),
                   n.FlowTuple(protocol, '192.0.2.10', 53000, '198.51.100.20', 443),
                   n.FlowTuple(protocol, '192.0.2.10', 53000, '10.0.0.20', 443)):
        assert n.conditional_destination_rewrite(vip, packet) is None


def test_address_only_preserves_port():
    fields = VIP.split('set portforward')[0] + 'set portforward disable'
    vip = assess(table('firewall vip', entry(fields))).resources[0]
    assert vip.declaration_complete
    original = n.FlowTuple('udp', '192.0.2.10', 53000, '198.51.100.20', 8443)
    assert n.conditional_destination_rewrite(vip, original) == n.FlowTuple(
        'udp', '192.0.2.10', 53000, '10.0.0.20', 8443)


@pytest.mark.parametrize('field,value', [
    ('type', 'load-balance'), ('type', 'nat64'), ('extip', '0.0.0.0'),
    ('extip', '198.51.100.20-198.51.100.21'), ('extip', '2001:db8::1'),
    ('mappedip', '0.0.0.0'), ('mappedip', '10.0.0.20 10.0.0.21'),
    ('extintf', 'any'), ('extintf', 'WAN LAN'), ('protocol', 'sctp'),
    ('extport', '0'), ('extport', '65536'), ('extport', '80-81'),
    ('mappedport', '-1'), ('mappedport', '４４３'), ('portforward', 'unknown')])
def test_nonliteral_or_unsupported_never_any(field, value):
    fields = '\n'.join('set ' + field + ' ' + value if line.startswith('set ' + field + ' ') else line
                       for line in VIP.splitlines())
    result = assess(table('firewall vip', entry(fields)))
    assert not result.resources[0].declaration_complete
    assert result.blocked


@pytest.mark.parametrize('field', ['type', 'extip', 'mappedip', 'extintf', 'portforward', 'protocol', 'extport', 'mappedport'])
def test_omissions_remain_unknown(field):
    fields = '\n'.join(line for line in VIP.splitlines() if not line.startswith('set ' + field + ' '))
    result = assess(table('firewall vip', entry(fields)))
    assert not result.resources[0].declaration_complete
    item = next(i for i in result.items if i.key == 'web')
    assert any(f.name == field and f.node is None and f.provenance == 'unknown' for f in item.fields)


@pytest.mark.parametrize('extra', ['set src-filter 192.0.2.0/24', 'set service HTTP',
    'set nat-source-vip enable', 'set nat46 enable', 'set unknown secret-operand',
    'unset extip', 'append extip 198.51.100.21', 'set extip 198.51.100.21',
    'config realservers\nedit 1\nset ip 10.0.0.21\nnext\nend'])
def test_fields_duplicates_and_mutations_block(extra):
    result = assess(table('firewall vip', entry(VIP + '\n' + extra)))
    assert not result.resources[0].declaration_complete
    assert all(f.disposition == 'blocked' for i in result.items if i.key == 'web' for f in i.fields)


@pytest.mark.parametrize('central,ngfw,declared', [('enable', 'profile-based', 'central'),
    ('disable', 'profile-based', 'policy'), ('enable', 'policy-based', None), ('disable', 'policy-based', None)])
def test_mode_facts_are_declared_not_effective(central, ngfw, declared):
    result = assess(table('system settings', f'set central-nat {central}\nset ngfw-mode {ngfw}'))
    assert result.mode.declared_mode == declared
    assert [f.value for f in result.mode.facts] == [central, ngfw]
    assert not result.mode.effective_resolved
    if ngfw == 'policy-based':
        assert result.mode.constraint == 'fortios_7_4_3_policy_based_implies_central'
        assert 'mode_release_applicability_unresolved' in codes(result)
        assert ('contradictory_mode_facts' in codes(result)) == (central == 'disable')


@pytest.mark.parametrize('extra', ['set central-nat disable', 'unset central-nat', 'append central-nat enable'])
def test_mode_duplicate_mutation_no_precedence(extra):
    result = assess(table('system settings', 'set central-nat enable\nset ngfw-mode profile-based\n' + extra))
    assert result.mode.declared_mode is None
    assert len(result.mode.facts) >= 2


def test_repeated_settings_and_other_vdom_are_isolated():
    settings = table('system settings', 'set central-nat enable\nset ngfw-mode profile-based')
    assert assess(settings + settings).mode.declared_mode is None
    parsed = parse_config(vdom(settings, 'red') + vdom(table('firewall vip', entry(VIP))))
    result = n.assess_nat(parsed, selected_scope=BLUE, scope=dict(version=1, kind='scope',
        selected=['nat'], approved_dependencies=[], excluded=[f for f in FEATURES if f != 'nat']))
    assert not result.mode.facts and result.mode.declared_mode is None
    assert 'missing_mode_settings' in codes(result)


def test_missing_mode_answer_binds_real_table_and_never_overrides():
    body = table('system settings', 'set ngfw-mode profile-based')
    first = assess(body)
    target = next(t for t in first.tables if t.path == ('system', 'settings'))
    answer = n.MissingModeDecision(target.table_id, 'central-nat', 'enable')
    decisions = n.NatDecisions(first.source.sha256, missing_modes=(answer,))
    result = assess(body, decisions)
    assert result.mode.declared_mode == 'central'
    assert result.mode.facts[-1].provenance == 'operator'
    for invalid in (n.NatDecisions('stale', missing_modes=(answer,)),
                    n.NatDecisions(first.source.sha256, missing_modes=(answer, answer)),
                    n.NatDecisions(first.source.sha256, missing_modes=(n.MissingModeDecision(target.table_id, 'ngfw-mode', 'policy-based'),)),
                    n.NatDecisions(first.source.sha256, missing_modes=(n.MissingModeDecision('unknown', 'central-nat', 'enable'),))):
        with pytest.raises(NormalizationError):
            assess(body, invalid)


def test_no_invented_settings_and_no_presence_inference():
    result = assess(table('firewall central-snat-map', entry('set nat disable', '20')))
    assert result.resources[0].source_translation == 'none'
    assert result.mode.declared_mode is None
    assert not any(t.path == ('system', 'settings') for t in result.tables)
    assert 'unsupported_nat_declaration' in codes(result)


def test_refs_exact_name_domain_duplicates_and_groups_not_flattened():
    body = table('system interface', entry('set vdom blue', 'WAN')) + table('firewall vip', entry(VIP))
    result = assess(body)
    ref = result.resources[0].references[0]
    assert ref.name == 'WAN' and ref.state == 'located' and len(ref.item_ids) == 1
    assert assess(body.replace('edit "WAN"', 'edit "wan"')).resources[0].references[0].state == 'missing'
    duplicate = table('system interface', entry('', 'WAN') + entry('', 'WAN'))
    assert assess(duplicate + table('firewall vip', entry(VIP))).resources[0].references[0].state == 'ambiguous'
    groups = assess(table('firewall vipgrp', entry('set member b', 'a') + entry('set member a', 'b')))
    assert [r.name for r in groups.resources] == ['a', 'b']
    assert all(not r.declaration_complete for r in groups.resources)
    assert all(r.references[0].state == 'located' for r in groups.resources)


def test_order_scope_binding_and_exclusion():
    body = table('firewall vip', entry(VIP, '20') + entry(VIP, '3'))
    assert [r.order for r in assess(body).resources] == [0, 1]
    excluded = assess(body, selected=False)
    assert not excluded.resources
    assert all(i.disposition == 'not_selected' for i in excluded.items if i.feature == 'nat')
    first = assess(body, wrapped=False)
    assert not first.resources
    bound = assess(body, n.NatDecisions(first.source.sha256, BLUE), wrapped=False)
    assert bound.resources[0].source_scope == SourceScope('unresolved')
    assert bound.resources[0].effective_scope == BLUE


@pytest.mark.parametrize('limit', ['MAX_REFERENCES', 'MAX_ISSUES', 'MAX_GENERATED_FIELDS'])
def test_preallocation_limits_are_owned_errors(monkeypatch, limit):
    monkeypatch.setattr(n, limit, 0)
    body = table('firewall vip', entry(VIP if limit != 'MAX_GENERATED_FIELDS' else ''))
    with pytest.raises(NormalizationError) as error:
        assess(body)
    assert error.value.code == 'assessment_limit'
    assert '198.51' not in str(error.value)


def test_source_private_repr_and_duplicate_names():
    result = assess(table('firewall vip', entry(VIP) + entry(VIP)))
    assert 'duplicate_name' in codes(result)
    for obj in (result, result.resources[0], result.resources[0].references[0], result.mode,
                n.FlowTuple('tcp', '192.0.2.10', 53000, '198.51.100.20', 8443)):
        assert all(raw not in repr(obj) for raw in ('198.51', '192.0.2', 'WAN', 'web', result.source.sha256))


@pytest.mark.parametrize('extra', ['purge', 'delete web', 'move web before other'])
def test_table_mutations_and_repeated_tables_do_not_certify(extra):
    body = table('firewall vip', entry(VIP) + extra)
    result = assess(body)
    assert not result.resources[0].declaration_complete
    target = next(t for t in result.tables if t.path == ('firewall', 'vip'))
    assert all(f.disposition == 'blocked' for f in target.fields)
    assert not any(r.declaration_complete for r in assess(body + body).resources)


def test_other_domain_interface_does_not_satisfy_reference():
    text = vdom(table('system interface', entry('', 'WAN')), 'red') + vdom(table('firewall vip', entry(VIP)))
    result = n.assess_nat(parse_config(text), selected_scope=BLUE, scope=dict(version=1, kind='scope',
        selected=['nat'], approved_dependencies=[], excluded=[f for f in FEATURES if f != 'nat']))
    assert result.resources[0].references[0].state == 'missing'
    assert result.resources[0].declaration_complete


def test_explicit_facts_and_answers_reject_stale_or_spoofed_hashes():
    class HashSpoof:
        def __eq__(self, other):
            return True
    for sha in (HashSpoof(), 42, None):
        with pytest.raises(NormalizationError) as error:
            assess(table('system settings', ''), n.NatDecisions(sha))
        assert error.value.code == 'invalid_decision'


def test_mode_answer_cannot_override_explicit_or_mutated_or_repeated_table():
    for fields in ('set central-nat enable', 'unset central-nat', 'append central-nat enable', 'purge'):
        body = table('system settings', fields)
        first = assess(body)
        target = next(t for t in first.tables if t.path == ('system', 'settings'))
        with pytest.raises(NormalizationError):
            assess(body, n.NatDecisions(first.source.sha256, missing_modes=(
                n.MissingModeDecision(target.table_id, 'central-nat', 'disable'),)))


def test_empty_unsupported_and_pool_declarations_remain_visible():
    result = assess(table('firewall vip6', '') + table('firewall ippool', entry('set type overload', 'pool')))
    assert 'unsupported_nat_table' in codes(result)
    assert result.resources[0].kind == 'ippool'
    assert not result.resources[0].declaration_complete


def test_root_mutation_blocks_literal_declaration():
    result = assess(table('firewall vip', entry(VIP)) + 'purge\n')
    assert not result.resources[0].declaration_complete
    assert 'ambiguous_scope_semantics' in codes(result)


def test_nested_settings_edits_cannot_be_answered_as_direct_fields():
    body = table('system settings', entry('set ngfw-mode profile-based'))
    first = assess(body)
    target = next(t for t in first.tables if t.path == ('system', 'settings'))
    with pytest.raises(NormalizationError):
        assess(body, n.NatDecisions(first.source.sha256, missing_modes=(
            n.MissingModeDecision(target.table_id, 'central-nat', 'enable'),)))
