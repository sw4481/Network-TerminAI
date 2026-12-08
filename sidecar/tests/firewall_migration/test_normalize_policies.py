"""Synthetic ordered source facts, never forwarding or target proof."""
import pytest

from ccie_sidecar.firewall_migration.fortios import parse_config
from ccie_sidecar.firewall_migration.normalize import SourceScope, NormalizationError
from ccie_sidecar.firewall_migration import policies as p

BLUE = SourceScope('vdom', 'blue')
FEATURES = ('network_objects', 'service_objects', 'interfaces_zones', 'static_routes',
            'access_policies', 'nat', 'identity', 'inspection')


def scope(*active):
    return dict(version=1, kind='scope', selected=list(active), approved_dependencies=[],
                excluded=[f for f in FEATURES if f not in active])


def table(path, body):
    return f'config {path}\n{body}end\n'


def entry(name, fields):
    return f'edit "{name}"\n{fields}\nnext\n'


def vdom(body, name='blue'):
    return f'config vdom\nedit {name}\n{body}next\nend\n'


def fields(action='accept', status='enable'):
    return (f'set action {action}\nset status {status}\nset srcintf inside\nset dstintf outside\n'
            'set srcaddr source\nset dstaddr destination\nset service web\nset schedule office\n'
            'set logtraffic all\nset logtraffic-start disable\nset srcaddr-negate disable\n'
            'set dstaddr-negate disable\nset service-negate disable')


def assess(text, selection=None, decisions=None):
    return p.assess_policies(parse_config(text), selected_scope=BLUE,
        scope=scope(*FEATURES) if selection is None else selection, decisions=decisions)


def codes(result):
    return {i.code for i in result.issues}


def test_order_and_disabled_source_declarations_survive_deferred_semantics():
    result = assess(vdom(table('firewall policy', entry('20', fields('deny')) + entry('3', fields(status='disable')))))
    assert [(r.name, r.action, r.status) for r in result.resources] == [('20', 'deny', 'enable'), ('3', 'accept', 'disable')]
    assert [r.order for r in result.resources] == [0, 1]
    assert result.blocked and result.assessment_only and not result.effective_resolved
    assert 'dependency_semantics_unresolved' in codes(result)


def inventory(family=''):
    return (table('system interface', entry('inside', 'set vdom blue') + entry('outside', 'set vdom blue'))
        + table('firewall address' + family, entry('source', '') + entry('destination', ''))
        + table('firewall service custom', entry('web', ''))
        + table('firewall schedule recurring', entry('office', '')))


def test_fully_explicit_facts_are_located_not_effective_resources():
    result = assess(vdom(inventory() + table('firewall policy', entry('1', fields() + '\nset nat disable\nset utm-status disable'))))
    rule = result.resources[0]
    assert [(r.role, r.name, r.state) for r in rule.references] == [
        ('srcintf', 'inside', 'located'), ('dstintf', 'outside', 'located'),
        ('srcaddr', 'source', 'located'), ('dstaddr', 'destination', 'located'),
        ('service', 'web', 'located'), ('schedule', 'office', 'located')]
    assert rule.logging == 'all' and rule.logging_start == 'disable'
    assert result.blocked and not result.effective_resolved
    assert 'missing_material_field' not in codes(result)
    assert {'nat_semantics_unresolved', 'inspection_semantics_unresolved'} <= codes(result)


@pytest.mark.parametrize('name', ['action', 'status', 'srcintf', 'dstintf', 'srcaddr', 'dstaddr', 'service', 'schedule',
    'logtraffic', 'logtraffic-start', 'srcaddr-negate', 'dstaddr-negate', 'service-negate', 'nat', 'utm-status'])
def test_material_omissions_never_receive_defaults(name):
    text = fields() + '\nset nat disable\nset utm-status disable'
    text = '\n'.join(line for line in text.splitlines() if not line.startswith('set ' + name + ' '))
    result = assess(vdom(table('firewall policy', entry('1', text))))
    assert 'missing_material_field' in codes(result)
    item = next(i for i in result.items if i.key == '1')
    assert any(f.name == name and f.node is None and f.provenance == 'unknown' for f in item.fields)
    assert item.disposition == 'blocked' and item.omitted_defaults == 'unknown'
    if name in ('action', 'status'):
        assert getattr(result.resources[0], name) is None


def test_negation_remains_explicit_and_symbolic():
    result = assess(vdom(table('firewall policy', entry('1', fields().replace('negate disable', 'negate enable')))))
    assert result.resources[0].negations == (('srcaddr-negate', 'enable'), ('dstaddr-negate', 'enable'), ('service-negate', 'enable'))


@pytest.mark.parametrize('family', ['', '6'])
def test_family_case_and_domains_are_not_interchangeable(family):
    body = inventory('6' if not family else '')
    body += table('firewall address' + family, entry('Source', ''))
    body += table('firewall policy' + family, entry('1', fields()))
    result = assess(vdom(body) + vdom(inventory(family), 'red'))
    rule = result.resources[0]
    assert rule.family == ('ipv6' if family else 'ipv4')
    assert next(r for r in rule.references if r.role == 'srcaddr').state == 'missing'
    assert 'missing_reference' in codes(result)


def test_same_names_in_another_domain_do_not_collide():
    result = assess(vdom(inventory() + table('firewall policy', entry('1', fields()))) + vdom(inventory(), 'red'))
    assert all(r.state == 'located' for r in result.resources[0].references)


def test_group_only_located_not_flattened_and_dependency_choice_required():
    body = table('firewall addrgrp', entry('source', 'set member missing')) + table('firewall policy', entry('1', fields()))
    result = assess(vdom(body), scope('access_policies'))
    ref = next(r for r in result.resources[0].references if r.role == 'srcaddr')
    assert ref.state == 'located' and len(ref.item_ids) == 1
    assert 'unselected_feature_dependency' in codes(result)
    assert 'dependency_semantics_unresolved' in codes(result)
    assert result.blocked  # group member semantics are deliberately NOT resolved


@pytest.mark.parametrize('extra,code', [
    ('set mystery private-unknown', 'unsupported_field'),
    ('set action deny', 'duplicate_field'),
    ('unset action', 'ambiguous_field_semantics'),
    ('append srcaddr other', 'ambiguous_field_semantics'),
    ('set status mystery', 'duplicate_field'),
])
def test_unknown_duplicate_and_mutated_fields_block_and_remain_accounted(extra, code):
    result = assess(vdom(table('firewall policy', entry('1', fields() + '\n' + extra))))
    assert code in codes(result) and result.blocked
    assert all(f.disposition == 'blocked' for f in result.items[0].fields)
    if extra.startswith('set action'):
        assert result.resources[0].action is None


@pytest.mark.parametrize('body,code', [
    (table('firewall policy', entry('1', fields()) + entry('1', fields())), 'duplicate_name'),
    (table('firewall policy', entry('1', fields())) * 2, 'uncertain_policy_precedence'),
    (table('firewall policy', 'purge\n' + entry('1', fields())), 'ambiguous_table_semantics'),
    (table('firewall proxy-policy', entry('1', fields())), 'unsupported_policy_table'),
])
def test_ambiguous_policy_tables_never_merge_or_gain_readiness(body, code):
    result = assess(vdom(body))
    assert code in codes(result) and result.blocked
    assert not result.effective_resolved


@pytest.mark.parametrize('field_name,category', [
    ('groups', 'identity'), ('users', 'identity'), ('fsso', 'identity'),
    ('poolname', 'nat'), ('nat', 'nat'), ('nat64', 'nat'),
    ('utm-status', 'inspection'), ('ips-sensor', 'inspection'), ('ssl-ssh-profile', 'inspection'),
])
def test_identity_nat_inspection_intent_never_disappears(field_name, category):
    result = assess(vdom(table('firewall policy', entry('1', fields() + f'\nset {field_name} private-profile'))), scope('access_policies'))
    assert (category + '_semantics_unresolved') in codes(result)
    assert 'unselected_feature_dependency' in codes(result)
    intent = result.resources[0].intents[0]
    assert (intent.category, intent.field_name, intent.operands) == (category, field_name, ('private-profile',))
    assert 'private-profile' not in repr(intent) + repr(result.resources[0]) + repr(result)


def test_both_policy_families_remain_separate_ordered_tables():
    result = assess(vdom(table('firewall policy', entry('4', fields())) + table('firewall policy6', entry('4', fields()))))
    assert [(r.family, r.order) for r in result.resources] == [('ipv4', 0), ('ipv6', 0)]
    assert 'duplicate_name' not in codes(result)


def test_ambiguous_address_group_namespace_does_not_choose_one():
    result = assess(vdom(inventory() + table('firewall addrgrp', entry('source', 'set member x')) + table('firewall policy', entry('1', fields()))))
    ref = next(r for r in result.resources[0].references if r.role == 'srcaddr')
    assert ref.state == 'ambiguous' and len(ref.item_ids) == 2
    assert 'ambiguous_reference' in codes(result)


def test_binding_must_be_source_bound_and_never_automatic():
    text = table('firewall policy', entry('1', fields()))
    parsed = parse_config(text)
    assert assess(text).resources == ()
    bound = assess(text, decisions=p.PolicyDecisions(parsed.sha256, BLUE))
    assert len(bound.resources) == 1
    assert bound.resources[0].source_scope == SourceScope('unresolved')
    assert bound.resources[0].effective_scope == BLUE
    with pytest.raises(NormalizationError, match='stale_decision'):
        assess(text, decisions=p.PolicyDecisions('private-stale', BLUE))
    with pytest.raises(NormalizationError, match='invalid_decision'):
        assess(text, decisions=object())


def test_unselected_access_is_inventory_only():
    result = assess(vdom(table('firewall policy', entry('1', fields()))), scope('network_objects'))
    assert not result.resources and not result.issues
    assert result.items[0].disposition == 'not_selected'
    assert result.assessment_only and not result.effective_resolved


def test_reduced_item_and_reference_limits_are_owned_private_errors(monkeypatch):
    from ccie_sidecar.firewall_migration import normalize
    text = vdom(table('firewall policy', entry('private-rule', fields())))
    monkeypatch.setattr(p, 'MAX_REFERENCES', 2)
    with pytest.raises(NormalizationError) as error:
        assess(text)
    assert error.value.code == 'assessment_limit' and 'private-rule' not in str(error.value)
    monkeypatch.setattr(normalize, 'MAX_ITEMS', 0)
    with pytest.raises(NormalizationError, match='assessment_limit'):
        assess(text)


def test_source_labels_unknown_operands_and_logging_are_private_in_reprs():
    text = vdom(table('firewall policy', entry('private-rule', fields() + '\nset secret-field private-unknown')))
    result = assess(text)
    display = repr(result) + repr(result.resources[0]) + ''.join(map(repr, result.items)) + ''.join(map(repr, result.issues))
    display += ''.join(map(repr, result.resources[0].references))
    assert all(value not in display for value in ('private-rule', 'private-unknown', 'secret-field', 'inside', 'office'))


def test_reference_budget_includes_ambiguous_candidate_edges(monkeypatch):
    monkeypatch.setattr(p, 'MAX_REFERENCES', 8)
    text = vdom(table('firewall address', entry('source', '') * 5) + table('firewall policy', entry('1', fields())))
    with pytest.raises(NormalizationError, match='assessment_limit'):
        assess(text)


def test_nested_identity_intent_is_classified_not_merely_unknown():
    identity = table('identity-based-policy', entry('1', 'set groups private-group'))
    result = assess(vdom(table('firewall policy', entry('1', fields() + '\n' + identity))), scope('access_policies'))
    assert 'identity_semantics_unresolved' in codes(result)
    assert any(i.category == 'identity' for i in result.resources[0].intents)
    assert result.blocked
