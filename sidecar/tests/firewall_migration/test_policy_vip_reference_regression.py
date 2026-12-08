"""Synthetic source location only; no DNAT or target admission."""
import copy

import pytest

from ccie_sidecar.firewall_migration import assessment_v2 as v2, policies as p
from ccie_sidecar.firewall_migration.fortios import parse_config
from ccie_sidecar.firewall_migration.normalize import SourceScope

BLUE = SourceScope('vdom', 'blue')
FEATURES = ('network_objects', 'service_objects', 'interfaces_zones', 'static_routes',
            'access_policies', 'nat', 'identity', 'inspection')


def scope(nat=True):
    active = list(FEATURES if nat else [f for f in FEATURES if f != 'nat'])
    return dict(version=1, kind='scope', selected=active, approved_dependencies=[],
                excluded=[] if nat else ['nat'])


def table(path, name='PRIVATE-VIP', fields='set mystery PRIVATE-OPERAND'):
    return f'config {path}\nedit {name}\n{fields}\nnext\nend\n'


def vdom(text, name='blue'):
    return f'config vdom\nedit {name}\n{text}next\nend\n'


def policy(role='dstaddr', family='', name='PRIVATE-VIP'):
    return table('firewall policy' + family, 'PRIVATE-POLICY',
                 f'set {role} {name}\nset action accept\nset status disable\n'
                 'set logtraffic all\nset dstaddr-negate enable\n'
                 'set users PRIVATE-USER\n' + ('' if role == 'schedule' else 'set schedule PRIVATE-SCHEDULE'))


def assess(text, nat=True):
    return p.assess_policies(parse_config(text), selected_scope=BLUE, scope=scope(nat))


def build(text, nat=True):
    return v2.build_assessment_v2(parse_config(text), selected_scope=BLUE, scope=scope(nat))


def definition(body):
    return next(r['definition'] for r in body['resources'] if r['component'] == 'policies')


def test_existing_vip_is_located_without_admitting_nat_or_erasing_policy_facts():
    text = vdom(table('firewall vip') + policy())
    result = assess(text, nat=False)
    rule = result.resources[0]
    reference = next(r for r in rule.references if r.role == 'dstaddr')
    vip = next(i for i in result.items if i.key == 'PRIVATE-VIP')
    assert reference.state == 'located'
    assert reference.item_ids == (vip.item_id,)
    assert reference.namespaces == (('firewall', 'address'), ('firewall', 'addrgrp'), ('firewall', 'vip'))
    assert {'nat_semantics_unresolved', 'unselected_feature_dependency'} <= {i.code for i in result.issues}
    assert rule.status == 'disable' and rule.action == 'accept' and rule.logging == 'all'
    assert rule.negations == (('dstaddr-negate', 'enable'),)
    assert rule.intents[0].operands == ('PRIVATE-USER',)
    assert result.blocked and not result.effective_resolved
    body = build(text, nat=False)
    encoded = v2.canonical_assessment_v2_bytes(body)
    assert v2.load_assessment_v2(encoded, original_source=parse_config(text)) == body
    assert body['scope'] == scope(False) and 'access_policies' in body['blocked_features']
    assert 'nat' not in body['blocked_features']
    assert all(r['component'] != 'nat' for r in body['resources'])
    assert definition(body)['references'][0]['candidate_ids'] == [vip.item_id]
    for private in ('PRIVATE-VIP', 'PRIVATE-OPERAND', 'PRIVATE-USER', 'PRIVATE-SCHEDULE'):
        assert private.encode() not in encoded


@pytest.mark.parametrize('role,family', [('srcaddr', ''), ('service', ''), ('schedule', ''),
                                        ('srcintf', ''), ('dstintf', ''), ('dstaddr', '6')])
def test_vip_is_not_a_candidate_for_other_roles_or_families(role, family):
    text = vdom(table('firewall vip') + policy(role, family))
    result = assess(text)
    assert result.resources[0].references[0].state == 'missing'
    body = build(text)
    assert v2.load_assessment_v2(v2.canonical_assessment_v2_bytes(body), original_source=parse_config(text)) == body
    vip_id = next(i['id'] for i in body['inventory']['items'] if i['feature'] == 'nat')
    reference = definition(body)['references'][0]
    reference.update(state='located', candidate_ids=[vip_id])
    with pytest.raises(v2.AssessmentError):
        v2.canonical_assessment_v2_bytes(body)


@pytest.mark.parametrize('placement', ['case', 'other_vdom', 'global'])
def test_exact_case_and_scope_are_required_and_forged_candidates_reject(placement):
    vip = table('firewall vip', 'private-vip' if placement == 'case' else 'PRIVATE-VIP')
    text = (vdom(vip + policy()) if placement == 'case' else
            vdom(policy()) + (vdom(vip, 'red') if placement == 'other_vdom' else f'config global\n{vip}end\n'))
    assert assess(text).resources[0].references[0].state == 'missing'
    body = build(text)
    assert v2.load_assessment_v2(v2.canonical_assessment_v2_bytes(body), original_source=parse_config(text)) == body
    forged = copy.deepcopy(body)
    vip_id = next(i['id'] for i in body['inventory']['items'] if i['feature'] == 'nat')
    definition(forged)['references'][0].update(state='located', candidate_ids=[vip_id])
    # Without source, withheld selector names cannot be authenticated; exact reprojection can.
    with pytest.raises(v2.AssessmentError):
        v2.validate_assessment_v2(forged, original_source=parse_config(text))
    if placement != 'case':
        with pytest.raises(v2.AssessmentError):
            v2.canonical_assessment_v2_bytes(forged)


@pytest.mark.parametrize('code', ['nat_semantics_unresolved', 'unselected_feature_dependency'])
def test_v2_cannot_drop_vip_dependency_blockers(code):
    text = vdom(table('firewall vip') + policy())
    body = build(text, nat=False)
    body['issues'] = [q for q in body['issues'] if not (q['component'] == 'policies' and q['code'] == code)]
    component = next(c for c in body['components'] if c['name'] == 'policies')
    component['issue_ids'] = [q['id'] for q in body['issues'] if q['component'] == 'policies']
    with pytest.raises(v2.AssessmentError):
        v2.canonical_assessment_v2_bytes(body)


def test_selected_nat_is_blocked_without_new_component_or_nat_resource():
    text = vdom(table('firewall vip') + policy(name='PRIVATE-VIP PRIVATE-VIP'))
    result = assess(text)
    refs = result.resources[0].references
    assert refs[0] == refs[1] and refs[0].state == 'located'
    body = build(text)
    assert len(body['components']) == 6
    assert all(r['component'] != 'nat' for r in body['resources'])
    assert {'access_policies', 'nat'} <= set(body['blocked_features'])
    assert v2.load_assessment_v2(v2.canonical_assessment_v2_bytes(body), original_source=parse_config(text)) == body


def test_address_vip_collision_preserves_namespace_order_and_all_candidates():
    text = vdom(table('firewall vip') + table('firewall address') + table('firewall addrgrp') + policy())
    result = assess(text)
    reference = result.resources[0].references[0]
    by_table = {t.table_id: t.path for t in result.tables}
    by_id = {i.item_id: i for i in result.items}
    assert reference.state == 'ambiguous'
    assert [by_table[by_id[i].table_id] for i in reference.item_ids] == [
        ('firewall', 'address'), ('firewall', 'addrgrp'), ('firewall', 'vip')]
    body = build(text)
    assert v2.load_assessment_v2(v2.canonical_assessment_v2_bytes(body), original_source=parse_config(text)) == body
    definition(body)['references'][0].update(state='located', candidate_ids=[reference.item_ids[-1]])
    with pytest.raises(v2.AssessmentError):
        v2.canonical_assessment_v2_bytes(body)
