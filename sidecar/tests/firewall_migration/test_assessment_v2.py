"""Explicit semantic v2; v1 byte baseline captured before production edits."""
import copy
from dataclasses import replace
import hashlib
import json

import pytest

from ccie_sidecar.firewall_migration import assessment as a, analysis_protocol as p
from ccie_sidecar.firewall_migration import normalize as n, networking, policies
from ccie_sidecar.firewall_migration.fortios import parse_config

FEATURES = ['network_objects', 'service_objects', 'interfaces_zones', 'static_routes',
            'access_policies', 'nat', 'identity', 'inspection']
COMPONENTS = list(a._COMPONENTS) + ['networking', 'policies']
BLUE = n.SourceScope('vdom', 'blue')
EMPTY = b'config vdom\nedit blue\nnext\nend\n'


def scope(active=()):
    return dict(version=1, kind='scope', selected=list(active), approved_dependencies=[],
                excluded=[f for f in FEATURES if f not in active])


def inputs(version=2, source=EMPTY):
    return dict(version=version, kind='analysis_inputs', source_sha256=hashlib.sha256(source).hexdigest(),
                selected_context={'kind': 'vdom', 'vdom': 'blue'}, scope=scope(),
                component_decisions={name: None for name in (COMPONENTS if version == 2 else a._COMPONENTS)})


def test_v1_canonical_golden_and_default_stay_frozen():
    body = a.build_assessment(parse_config(EMPTY), selected_scope=BLUE, scope=scope())
    raw = a.canonical_assessment_bytes(body)
    assert body['version'] == 1 and len(body['components']) == 4
    assert len(raw) == 3105
    assert hashlib.sha256(raw).hexdigest() == '7898213f7d58490528eb91bfe57da0866bfec4fac505d448dce439486bc01f96'
    assert a.load_assessment(raw, original_source=parse_config(EMPTY)) == body


def v2_module():
    from ccie_sidecar.firewall_migration import assessment_v2
    return assessment_v2


def test_v2_has_six_fixed_readonly_components():
    try:
        builder = v2_module().build_assessment_v2
    except ImportError:
        builder = a.build_assessment
    body = builder(parse_config(EMPTY), selected_scope=BLUE, scope=scope())
    assert body['version'] == 2
    assert [c['name'] for c in body['components']] == COMPONENTS
    assert body['blocked_features'] == []
    assert all(c['assessment_only'] and not c['execution_admitted'] for c in body['components'])
    assert v2_module().load_assessment_v2(v2_module().canonical_assessment_v2_bytes(body),
                                        original_source=parse_config(EMPTY)) == body


def network_text():
    return ('config system interface\nedit private-port\nset type physical\nset mode static\n'
            'set status up\nset vdom blue\nset ip 192.0.2.1 255.255.255.0\nnext\nend\n')


def policy_text():
    return ('config firewall policy\nedit private-policy\nset action accept\nset status disable\n'
            'set srcintf private-port private-port\nset dstintf private-port\n'
            'set srcaddr private-unknown private-unknown\nset dstaddr private-unknown\n'
            'set service private-service\nset schedule private-schedule\n'
            'set users PRIVATE-IDENTITY-OPERAND\nset nat PRIVATE-NAT-OPERAND\n'
            'set utm-status PRIVATE-INSPECTION-OPERAND\nnext\nend\n')


def source():
    return ('config vdom\nedit blue\n' + network_text() + policy_text() +
            'config user local\nedit PRIVATE-USER-NAME\nset password PRIVATE-PASSWORD-OPERAND\nnext\nend\n'
            'config vpn unknown\nedit PRIVATE-VPN-NAME\nset secret PRIVATE-VPN-OPERAND\nnext\nend\n'
            'next\nend\n').encode()


def build(raw=None, active=FEATURES, **kwargs):
    return v2_module().build_assessment_v2(parse_config(source() if raw is None else raw),
                                          selected_scope=BLUE, scope=scope(active), **kwargs)


def test_networking_and_blocked_present_policy_projection_are_minimized():
    body = build()
    module = v2_module()
    encoded = module.canonical_assessment_v2_bytes(body)
    assert module.load_assessment_v2(encoded, original_source=parse_config(source())) == body
    definitions = {r['component']: r['definition'] for r in body['resources']}
    assert definitions['networking']['address'] == '192.0.2.1'
    policy = definitions['policies']
    assert policy['order'] == 0 and policy['status'] == 'disable'
    assert policy['references'][:2] == [policy['references'][0]] * 2
    assert policy['references'][0]['state'] == 'located'
    assert policy['references'][3]['state'] == 'missing'
    assert {i['category'] for i in policy['intents']} == {'identity', 'nat', 'inspection'}
    assert body['components'][5]['blocked'] is True
    assert body['components'][5]['blocked_features'] == ['access_policies', 'nat', 'identity', 'inspection']
    for secret in (b'private-port', b'private-policy', b'private-unknown', b'private-service',
                   b'private-schedule', b'PRIVATE-IDENTITY-OPERAND', b'PRIVATE-NAT-OPERAND',
                   b'PRIVATE-INSPECTION-OPERAND', b'PRIVATE-USER-NAME', b'PRIVATE-PASSWORD-OPERAND',
                   b'PRIVATE-VPN-NAME', b'PRIVATE-VPN-OPERAND'):
        assert secret not in encoded
    assert module.assessment_v2_digest(body) == hashlib.sha256(encoded).hexdigest()


@pytest.mark.parametrize('version', [0, 3, True, 2.0, '2', None])
def test_inputs_reject_unknown_or_inexact_versions(version):
    document = inputs()
    document['version'] = version
    with pytest.raises(p.ProtocolError):
        p.canonical_analysis_inputs(document)


@pytest.mark.parametrize('version,name,operation', [(1, 'networking', 'add'), (1, 'policies', 'add'),
    (2, 'networking', 'remove'), (2, 'policies', 'remove'), (2, 'ipv4_addresses', 'remove')])
def test_input_version_has_exact_four_or_six_decision_keys(version, name, operation):
    document = inputs(version)
    if operation == 'add':
        document['component_decisions'][name] = None
    else:
        del document['component_decisions'][name]
    with pytest.raises(p.ProtocolError):
        p.canonical_analysis_inputs(document)


@pytest.mark.parametrize('name,constructor,argument', [
    ('networking', networking.NetworkDecisions, 'networking_decisions'),
    ('policies', policies.PolicyDecisions, 'policy_decisions')])
def test_new_bindings_are_source_bound_typed_separate_and_provenanced(name, constructor, argument):
    raw = (network_text() + policy_text()).encode()
    parsed = parse_config(raw)
    body = build(raw, **{argument: constructor(parsed.sha256, BLUE)})
    component = next(c for c in body['components'] if c['name'] == name)
    assert component['decisions']['answers'][0]['answer'] == {
        'type': 'unscoped_binding', 'context': {'kind': 'vdom', 'vdom': 'blue'}}
    network_item = next(i for i in body['inventory']['items'] if i['feature'] == 'interfaces_zones')
    views = {v['component']: v for v in network_item['views']}
    assert views[name]['scope_provenance'] == 'operator'
    other = 'networking' if name == 'policies' else 'policies'
    assert views[other]['effective_context']['kind'] == 'unresolved'
    assert v2_module().load_assessment_v2(v2_module().canonical_assessment_v2_bytes(body), original_source=parsed) == body
    with pytest.raises(a.AssessmentError):
        build(raw, **{argument: constructor('0' * 64, BLUE)})
    wrong = policies.PolicyDecisions if name == 'networking' else networking.NetworkDecisions
    with pytest.raises(a.AssessmentError):
        build(raw, **{argument: wrong(parsed.sha256, BLUE)})
    document = inputs(source=raw)
    document['component_decisions'][name] = component['decisions']
    p.canonical_analysis_inputs(document)
    document['component_decisions'][other] = component['decisions']
    with pytest.raises(p.ProtocolError):
        p.canonical_analysis_inputs(document)  # answer identity includes component, not just source


def test_global_wrapper_assignment_is_not_global_location_or_policy_resolution():
    raw = ('config global\n' + network_text() + 'end\nconfig vdom\nedit blue\n' + policy_text() + 'next\nend\n').encode()
    body = build(raw)
    assert v2_module().load_assessment_v2(v2_module().canonical_assessment_v2_bytes(body), original_source=parse_config(raw)) == body
    interface = next(i for i in body['inventory']['items'] if i['feature'] == 'interfaces_zones')
    views = {v['component']: v for v in interface['views']}
    assert interface['source_context']['kind'] == 'global'
    assert views['networking']['effective_context'] == {'kind': 'vdom', 'vdom': 'blue'}
    assert views['policies']['effective_context']['kind'] == 'global'
    policy = next(r['definition'] for r in body['resources'] if r['component'] == 'policies')
    assert policy['references'][0]['state'] == 'missing'


def test_no_source_is_representation_only_but_owned_original_reprojects_all_six():
    module = v2_module()
    body = build()
    network = next(r['definition'] for r in body['resources'] if r['component'] == 'networking')
    network['address'] = '192.0.2.2'  # coherent literal; not source authentication
    encoded = module.canonical_assessment_v2_bytes(body)
    assert module.load_assessment_v2(encoded) == body
    with pytest.raises(a.AssessmentError):
        module.load_assessment_v2(encoded, original_source=parse_config(source()))
    forged = replace(parse_config(source()), nodes=(), version='fabricated', build='999')
    assert module.build_assessment_v2(forged, selected_scope=BLUE, scope=scope(FEATURES)) == build()
    with pytest.raises(a.AssessmentError):
        module.load_assessment_v2(module.canonical_assessment_v2_bytes(build()),
                                  original_source=replace(forged, source=b'changed'))


@pytest.mark.parametrize('path', ['root', 'component', 'resource'])
@pytest.mark.parametrize('flag,value', [('assessment_only', False), ('execution_admitted', True),
                                      ('effective_resolved', True), ('absolute_resolved', True)])
def test_every_v2_layer_rejects_readonly_promotion(path, flag, value):
    body = build()
    target = body if path == 'root' else body['components'][5] if path == 'component' else body['resources'][-1]
    target[flag] = value
    with pytest.raises(a.AssessmentError):
        v2_module().canonical_assessment_v2_bytes(body)


@pytest.mark.parametrize('mutation', ['root_blockers', 'component_blockers', 'blocked', 'policy_normalized',
    'policy_omitted', 'policy_pending', 'wrong_order', 'wrong_family', 'wrong_candidate_namespace',
    'wrong_reference_state', 'wrong_assignment', 'unknown_definition', 'six_view_loss', 'decision_hash'])
def test_v2_rejects_forged_internal_relations(mutation):
    body = build()
    policy = next(r for r in body['resources'] if r['component'] == 'policies')
    network = next(r for r in body['resources'] if r['component'] == 'networking')
    item = next(i for i in body['inventory']['items'] if i['id'] == policy['item_id'])
    view = item['views'][5]
    if mutation == 'root_blockers':
        body['blocked_features'] = []
    elif mutation == 'component_blockers':
        body['components'][5]['blocked_features'] = []
    elif mutation == 'blocked':
        body['components'][5]['blocked'] = False
    elif mutation == 'policy_normalized':
        view['disposition'] = 'normalized'
    elif mutation == 'policy_pending':
        view['disposition'] = 'pending'
        body['resources'].remove(policy)
    elif mutation == 'policy_omitted':
        body['resources'].remove(policy)
    elif mutation == 'wrong_order':
        policy['definition']['order'] = 1
    elif mutation == 'wrong_family':
        policy['definition']['family'] = 'ipv6'
    elif mutation == 'wrong_candidate_namespace':
        policy['definition']['references'][0]['candidate_ids'] = [policy['item_id']]
    elif mutation == 'wrong_reference_state':
        policy['definition']['references'][0]['state'] = 'missing'
    elif mutation == 'wrong_assignment':
        network['definition']['assigned_context']['vdom'] = 'other'
    elif mutation == 'unknown_definition':
        policy['definition']['operands'] = ['PRIVATE-OPERAND']
    elif mutation == 'six_view_loss':
        item['views'].pop()
    elif mutation == 'decision_hash':
        body['components'][5]['decisions'] = {'source_sha256': '0' * 64, 'answers': []}
    with pytest.raises(a.AssessmentError):
        v2_module().canonical_assessment_v2_bytes(body)


@pytest.mark.parametrize('active,expected', [(['interfaces_zones'], ['interfaces_zones']),
    (['static_routes'], ['static_routes']), (['access_policies'], ['access_policies'])])
def test_blocked_features_never_select_excluded_dependencies(active, expected):
    raw = ('config vdom\nedit blue\nconfig system interface\nedit bad\nnext\nend\n'
           'config router static\nedit bad\nnext\nend\n' + policy_text() + 'next\nend\n').encode()
    body = build(raw, active=active)
    assert body['blocked_features'] == expected
    assert body['scope'] == scope(active)


def test_v1_and_v2_loaders_never_implicitly_upgrade_or_downgrade():
    v1 = a.build_assessment(parse_config(EMPTY), selected_scope=BLUE, scope=scope())
    v2 = build(EMPTY, active=[])
    with pytest.raises(a.AssessmentError):
        a.load_assessment(json.dumps(v2))
    with pytest.raises(a.AssessmentError):
        v2_module().load_assessment_v2(json.dumps(v1))
    for version in (1, 3, True, 2.0):
        invalid = copy.deepcopy(v2)
        invalid['version'] = version
        with pytest.raises(a.AssessmentError):
            v2_module().load_assessment_v2(json.dumps(invalid))


@pytest.mark.parametrize('name', ['networking', 'policies'])
@pytest.mark.parametrize('mutation', ['stale', 'wrong_type', 'item_target', 'duplicate_binding', 'extra_field'])
def test_new_input_buckets_only_accept_exact_source_bound_binding(name, mutation):
    document = inputs()
    answer = dict(item_id=None, answer=dict(type='unscoped_binding', context=document['selected_context']))
    record = dict(id=a._id('source_answer', [document['source_sha256'], name, answer]), **answer)
    bucket = dict(source_sha256=document['source_sha256'], answers=[record])
    document['component_decisions'][name] = bucket
    if mutation == 'stale':
        bucket['source_sha256'] = '0' * 64
    elif mutation == 'wrong_type':
        record['answer'] = {'type': 'address_type', 'value': 'ipmask'}
    elif mutation == 'item_target':
        record['item_id'] = '0' * 64
    elif mutation == 'duplicate_binding':
        bucket['answers'].append(copy.deepcopy(record))
    else:
        bucket['extra'] = None
    # Rebind IDs where applicable: failure must be the typed restriction, not a stale digest.
    for item in bucket['answers']:
        item['id'] = a._id('source_answer', [document['source_sha256'], name,
                                           {'item_id': item['item_id'], 'answer': item['answer']}])
    with pytest.raises(p.ProtocolError):
        p.canonical_analysis_inputs(document)


def test_policy_namespace_per_table_order_and_duplicate_references_survive():
    objects = ('config firewall address\nedit shared\nset type ipmask\nset subnet 192.0.2.1 255.255.255.255\nnext\nend\n'
               'config firewall address6\nedit shared\nset type ipprefix\nset ip6 2001:db8::1/128\nnext\nend\n')
    policy4 = policy_text().replace('private-unknown', 'shared')
    repeated = policy4.replace('next\nend\n', 'next\nedit second\nset srcaddr shared shared\nnext\nend\n')
    raw = ('config vdom\nedit blue\n' + objects + repeated + policy4 +
           policy4.replace('config firewall policy\n', 'config firewall policy6\n') + 'next\nend\n').encode()
    body = build(raw)
    definitions = [r['definition'] for r in body['resources'] if r['component'] == 'policies']
    assert [d['order'] for d in definitions] == [0, 1, 0, 0]
    assert len({d['table_id'] for d in definitions}) == 3
    ids = {r['component']: r['item_id'] for r in body['resources'] if r['component'] in a._COMPONENTS[:2]}
    for definition in definitions:
        references = [r for r in definition['references'] if r['role'] == 'srcaddr']
        assert references == [references[0], references[0]]
        assert references[0]['candidate_ids'] == [ids['ipv4_addresses' if definition['family'] == 'ipv4' else 'ipv6_addresses']]
    assert v2_module().load_assessment_v2(v2_module().canonical_assessment_v2_bytes(body), original_source=parse_config(raw)) == body


def test_network_host_vlan_zone_route_source_refs_and_approved_dependency():
    vlan = ('config system interface\nedit vlan-private\nset type vlan\nset mode static\nset status down\n'
            'set vdom blue\nset ip 198.51.100.17 255.255.255.0\nset vlanid 100\nset interface private-port\nnext\nend\n')
    zone = 'config system zone\nedit zone-private\nset interface private-port vlan-private\nnext\nend\n'
    route = ('config router static\nedit route-private\nset dst 203.0.113.0 255.255.255.0\n'
             'set gateway 192.0.2.2\nset device private-port\nset status enable\nnext\nend\n')
    raw = ('config vdom\nedit blue\n' + network_text() + vlan + zone + route + 'next\nend\n').encode()
    body = build(raw)
    definitions = {r['definition']['kind']: (r['item_id'], r['definition']) for r in body['resources'] if r['component'] == 'networking'}
    host_id = definitions['physical'][0]
    assert definitions['vlan'][1]['parent_id'] == host_id
    assert definitions['zone'][1]['member_ids'] == [host_id, definitions['vlan'][0]]
    assert definitions['static_route'][1]['device_id'] == host_id
    assert definitions['static_route'][1]['destination'] == '203.0.113.0/24'
    assert v2_module().load_assessment_v2(v2_module().canonical_assessment_v2_bytes(body), original_source=parse_config(raw)) == body
    selection = scope(['static_routes'])
    selection['excluded'].remove('interfaces_zones')
    selection['approved_dependencies'] = ['interfaces_zones']
    approved = v2_module().build_assessment_v2(parse_config(raw), selected_scope=BLUE, scope=selection)
    assert len(approved['resources']) == 4 and approved['scope'] == selection
    excluded = build(raw, active=['static_routes'])
    assert not excluded['resources'] and excluded['blocked_features'] == ['static_routes']


@pytest.mark.parametrize('raw', [b'{"version":2,"version":2}', b'NaN', b'\\xff', b'{}', b'[]'])
def test_v2_strict_json_failures_have_owned_safe_error(raw):
    with pytest.raises(a.AssessmentError) as error:
        v2_module().load_assessment_v2(raw)
    assert str(error.value) == 'Invalid source assessment.' and error.value.__context__ is None


def test_policy_candidates_cannot_hide_duplicate_namespace_evidence():
    address = 'config firewall address\nedit shared\nset type ipmask\nset subnet 192.0.2.1 255.255.255.255\nnext\nend\n'
    raw = ('config vdom\nedit blue\n' + address + address + policy_text().replace('private-unknown', 'shared') + 'next\nend\n').encode()
    body = build(raw)
    policy = next(r['definition'] for r in body['resources'] if r['component'] == 'policies')
    reference = next(r for r in policy['references'] if r['role'] == 'srcaddr')
    assert reference['state'] == 'ambiguous' and len(reference['candidate_ids']) == 2
    reference['candidate_ids'].pop()
    reference['state'] = 'located'
    with pytest.raises(a.AssessmentError):
        v2_module().canonical_assessment_v2_bytes(body)


def test_input_nonobject_rejects_at_safe_boundary():
    with pytest.raises(p.ProtocolError):
        p.canonical_analysis_inputs([])


def test_explicit_v2_inputs_accept_six_components_without_upgrading_v1():
    document = inputs()
    raw = p.canonical_analysis_inputs(document)
    assert p.load_analysis_inputs(raw, expected_source_sha256=document['source_sha256']) == document
    assert p.load_analysis_inputs(p.canonical_analysis_inputs(inputs(1)),
                                  expected_source_sha256=document['source_sha256'])['version'] == 1
