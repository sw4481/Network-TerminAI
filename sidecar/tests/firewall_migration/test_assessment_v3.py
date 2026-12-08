"""Explicit v3 admission; frozen pre-edit v1/v2 bytes and synthetic source only."""
import copy
import hashlib
import importlib
import json

import pytest

from ccie_sidecar.firewall_migration import assessment as a, assessment_v2 as v2
from ccie_sidecar.firewall_migration import analysis_protocol as protocol, normalize as n
from ccie_sidecar.firewall_migration.fortios import parse_config

FEATURES = ['network_objects', 'service_objects', 'interfaces_zones', 'static_routes',
            'access_policies', 'nat', 'identity', 'inspection']
COMPONENTS = list(v2._COMPONENTS) + ['nat', 'identity', 'inspection']
BLUE = n.SourceScope('vdom', 'blue')
EMPTY = b'config vdom\nedit blue\nnext\nend\n'


def scope(active=FEATURES):
    return dict(version=1, kind='scope', selected=list(active), approved_dependencies=[],
                excluded=[f for f in FEATURES if f not in active])


def module():
    return importlib.import_module('ccie_sidecar.firewall_migration.assessment_v3')


def source():
    return b'''#config-version=FGT-7.6.4-FW-build3596-250627:opmode=0:vdom=1:user=admin
config vdom
edit blue
config system settings
set central-nat disable
set ngfw-mode profile-based
end
config firewall vip
edit VIP-LABEL-CANARY
set type static-nat
set extip 192.0.2.10
set mappedip 10.0.0.10
set extintf PORT-LABEL-CANARY
set portforward enable
set protocol tcp
set extport 443
set mappedport 8443
next
end
config user ldap
edit LDAP-LABEL-CANARY
set type regular
set group-member-check group-object
set server PRIVATE-ENDPOINT-CANARY
set cnid sAMAccountName
set dn DN-CANARY
set username CREDENTIAL-CANARY
set password PASSWORD-CANARY
next
end
config user group
edit GROUP-LABEL-CANARY
set group-type firewall
set member LDAP-LABEL-CANARY
next
end
config antivirus profile
edit AV-LABEL-CANARY
set feature-set flow
set unknown-field UNKNOWN-OPERAND-CANARY
next
end
config firewall profile-group
edit PROFILE-GROUP-CANARY
set av-profile AV-LABEL-CANARY
next
end
config firewall policy
edit POLICY-LABEL-CANARY
set action accept
set status enable
set groups GROUP-LABEL-CANARY
set utm-status enable
set inspection-mode flow
set profile-type group
set profile-group PROFILE-GROUP-CANARY
next
end
next
end
'''


def build(raw=None, **kwargs):
    return module().build_assessment_v3(parse_config(source() if raw is None else raw),
                                      selected_scope=BLUE, scope=scope(), **kwargs)


def test_preedit_v1_v2_goldens():
    for builder, canonical, size, digest in (
        (a.build_assessment, a.canonical_assessment_bytes, 3105,
         '7898213f7d58490528eb91bfe57da0866bfec4fac505d448dce439486bc01f96'),
        (v2.build_assessment_v2, v2.canonical_assessment_v2_bytes, 3895,
         '40f7dddf797581de349ca82e3370767d9db57d8bbe9e2526440429b2268b2ff6'),
    ):
        raw = canonical(builder(parse_config(EMPTY), selected_scope=BLUE, scope=scope(())))
        assert len(raw) == size
        assert hashlib.sha256(raw).hexdigest() == digest


def test_nine_components_partial_coverage_behavioral_red():
    # The previous implementation produces a valid draft but lacks the behavior.
    try:
        builder = module().build_assessment_v3
    except ModuleNotFoundError:
        builder = v2.build_assessment_v2
    body = builder(parse_config(EMPTY), selected_scope=BLUE, scope=scope(()))
    assert body['version'] == 3
    assert [c['name'] for c in body['components']] == COMPONENTS
    assert body['source_coverage_complete'] is False
    assert set(body) == set(v2.build_assessment_v2(parse_config(EMPTY), selected_scope=BLUE,
                                                scope=scope(()))) | {
        'source_coverage_complete', 'questions', 'requirements'}


def test_full_synthetic_projection_and_privacy():
    body = build()
    raw = module().canonical_assessment_v3_bytes(body)
    assert module().load_assessment_v3(raw, original_source=parse_config(source())) == body
    assert module().assessment_v3_digest(body) == hashlib.sha256(raw).hexdigest()
    for value in (b'VIP-LABEL-CANARY', b'PORT-LABEL-CANARY', b'LDAP-LABEL-CANARY',
                  b'PRIVATE-ENDPOINT-CANARY', b'DN-CANARY', b'CREDENTIAL-CANARY',
                  b'PASSWORD-CANARY', b'GROUP-LABEL-CANARY', b'AV-LABEL-CANARY',
                  b'UNKNOWN-OPERAND-CANARY', b'PROFILE-GROUP-CANARY', b'POLICY-LABEL-CANARY'):
        assert value not in raw
    nat = next(c for c in body['components'] if c['name'] == 'nat')
    assert nat['mode']['declared_mode'] == 'policy'
    vip = next(r['definition'] for r in body['resources'] if r['component'] == 'nat')
    assert (vip['external_ip'], vip['mapped_ip'], vip['external_port'], vip['mapped_port']) == (
        '192.0.2.10', '10.0.0.10', 443, 8443)
    assert body['requirements']
    assert all(r['resolved'] is False for r in body['requirements'])
    assert all(c['assessment_only'] and not c['effective_resolved'] and not c['execution_admitted']
               for c in body['components'])


@pytest.mark.parametrize('change', [
    lambda b: b.update(source_coverage_complete=True),
    lambda b: b.update(version=True),
    lambda b: b.update(version=3.0),
    lambda b: b.update(unknown=[]),
    lambda b: b['components'].reverse(),
    lambda b: b['components'][-1].update(target_equivalence_resolved=True),
    lambda b: b['requirements'].clear(),
    lambda b: b['components'][-1].update(blocked=False),
])
def test_forged_body_rejected(change):
    body = build()
    change(body)
    with pytest.raises(a.AssessmentError):
        module().canonical_assessment_v3_bytes(body)


def test_old_loaders_reject_v3_and_added_keys():
    for version, builder, loader, canonical in (
        (1, a.build_assessment, a.load_assessment, a.canonical_assessment_bytes),
        (2, v2.build_assessment_v2, v2.load_assessment_v2, v2.canonical_assessment_v2_bytes),
    ):
        body = builder(parse_config(EMPTY), selected_scope=BLUE, scope=scope(()))
        for key, value in [('source_coverage_complete', False), ('questions', []), ('requirements', [])]:
            forged = dict(body, **{key: value})
            with pytest.raises(a.AssessmentError):
                loader(json.dumps(forged))
        body['version'] = 3
        with pytest.raises(a.AssessmentError):
            canonical(body)


@pytest.mark.parametrize('case', ['kind', 'field_promotion', 'scope', 'order', 'candidate_scope',
                                  'question_id', 'question_answer', 'field_suppression'])
def test_internal_relational_tampering(case):
    body = build()
    owned = next(r for r in body['resources'] if r['component'] == 'identity' and r['definition']['kind'] == 'ldap')
    d = owned['definition']
    if case == 'kind':
        d['kind'] = 'fsso'
    elif case == 'field_promotion':
        d['fields'][0]['disposition'] = 'literal'
    elif case == 'scope':
        d['effective_context'] = dict(kind='vdom', vdom='red')
    elif case == 'order':
        d['order'] = 99
    elif case == 'candidate_scope':
        ref = next(r for r in body['resources'] if r['component'] == 'identity' and r['definition']['kind'] == 'group')['definition']['references'][0]
        ref['candidate_ids'] = [next(r['item_id'] for r in body['resources'] if r['component'] == 'inspection')]
    elif case == 'question_id':
        q = body['questions'][0]
        old = q['id']
        q['id'] = '0' * 64
        next(c for c in body['components'] if c['name'] == q['component'])['question_ids'] = [
            q['id'] if value == old else value for value in next(c for c in body['components'] if c['name'] == q['component'])['question_ids']]
    elif case == 'question_answer':
        body['questions'][0]['answered'] = True
    else:
        d['fields'].pop()
    with pytest.raises(a.AssessmentError):
        module().canonical_assessment_v3_bytes(body)


def wrap(fragment):
    return ('config vdom\nedit blue\n' + fragment + 'next\nend\n').encode()


def project(raw, active=FEATURES, **kwargs):
    return module().build_assessment_v3(parse_config(raw), selected_scope=BLUE, scope=scope(active), **kwargs)


def test_nat_missing_mode_typed_answers_and_no_bidirectional_rewrite_claim():
    from ccie_sidecar.firewall_migration import nat
    raw = wrap('config system settings\nend\n')
    initial = project(raw)
    component = initial['components'][6]
    tid = component['tables'][0]['table_id']
    questions = [q for q in initial['questions'] if q['component'] == 'nat']
    assert [(q['field_name'], q['choices']) for q in questions] == [
        ('central-nat', ['enable', 'disable']), ('ngfw-mode', ['profile-based', 'policy-based'])]
    decision = nat.NatDecisions(hashlib.sha256(raw).hexdigest(), missing_modes=(
        nat.MissingModeDecision(tid, 'central-nat', 'disable'),
        nat.MissingModeDecision(tid, 'ngfw-mode', 'profile-based')))
    body = project(raw, nat_decisions=decision)
    assert body['components'][6]['mode']['declared_mode'] == 'policy'
    assert body['components'][6]['mode']['effective_resolved'] is False
    encoded = module().canonical_assessment_v3_bytes(body)
    assert b'bidirectional' not in encoded and b'reverse_rule' not in encoded
    assert module().load_assessment_v3(encoded, original_source=parse_config(raw)) == body


def test_operator_ad_attestation_is_not_verified_and_keeps_nonblocking_issue():
    from ccie_sidecar.firewall_migration import identity
    raw = source()
    first = project(raw)
    ldap = next(r for r in first['resources'] if r['component'] == 'identity' and r['definition']['kind'] == 'ldap')
    decision = identity.IdentityDecisions(hashlib.sha256(raw).hexdigest(), directory_attestations=(
        identity.DirectoryAttestation(ldap['item_id'], 'active_directory'),))
    body = project(raw, identity_decisions=decision)
    d = next(r['definition'] for r in body['resources'] if r['component'] == 'identity' and r['definition']['kind'] == 'ldap')
    assert (d['directory_product'], d['directory_provenance']) == ('active_directory', 'OPERATOR')
    assert d['directory_membership'] == 'configured_unverified' and not d['target_binding_resolved']
    issue = next(q for q in body['issues'] if q['component'] == 'identity' and q['code'] == 'directory_product_not_verified')
    assert issue['blocking'] is False
    assert module().load_assessment_v3(module().canonical_assessment_v3_bytes(body), original_source=parse_config(raw)) == body


def test_identity_nonblocking_diagnostic_does_not_block_summary():
    raw = wrap('config user fsso\nedit collector\nset server ENDPOINT-CANARY\nnext\nend\n')
    body = project(raw, ('identity',))
    component = body['components'][7]
    assert component['issue_ids'] and component['blocked'] is False
    assert component['blocked_features'] == []
    assert next(r['definition'] for r in body['resources'] if r['component'] == 'identity')['declaration_complete']


@pytest.mark.parametrize('path', ['proxy-policy', 'local-in-policy'])
@pytest.mark.parametrize('material', ['', 'set action accept\n', 'set av-profile SECRET-PROFILE-CANARY\n'])
def test_unsupported_policy_empty_action_only_and_role_presence_are_not_clear(path, material):
    raw = wrap('config firewall ' + path + '\nedit POLICY-CANARY\n' + material + 'next\nend\n')
    body = project(raw)
    component = body['components'][8]
    resource = next(r for r in body['resources'] if r['component'] == 'inspection')
    assert component['blocked'] and not component['explicit_facts_complete']
    assert resource['definition']['kind'] == 'unsupported_policy'
    assert resource['definition']['references'] == []
    assert any(r['source_id'] == resource['item_id'] and r['family'] == 'inspection' for r in body['requirements'])
    assert b'CANARY' not in module().canonical_assessment_v3_bytes(body)
    assert module().load_assessment_v3(module().canonical_assessment_v3_bytes(body), original_source=parse_config(raw)) == body


def test_direct_inspection_profile_and_optional_roles_do_not_autoselect_features():
    raw = source().replace(b'set profile-type group\nset profile-group PROFILE-GROUP-CANARY',
                           b'set profile-type single\nset av-profile AV-LABEL-CANARY')
    body = project(raw, ('access_policies',))
    assert body['scope'] == scope(('access_policies',))
    assert set(body['blocked_features']) <= {'access_policies'}
    profiles = [r['definition']['kind'] for r in body['resources'] if r['component'] == 'inspection']
    assert 'av-profile' in profiles and 'ips-sensor' not in profiles and 'profile-group' not in profiles
    assert all(r['definition']['disposition'] == 'dependency_observation_only'
               for r in body['resources'] if r['component'] == 'inspection')


@pytest.mark.parametrize('component', ['nat', 'identity', 'inspection'])
def test_unscoped_matching_binding_and_wrong_binding(component):
    from ccie_sidecar.firewall_migration import nat, identity, inspection
    raw = dict(nat=b'config system settings\nset central-nat disable\nset ngfw-mode profile-based\nend\n',
        identity=b'config user fsso\nedit c\nset server ENDPOINT-CANARY\nnext\nend\n',
        inspection=b'config firewall policy\nedit p\nset action accept\nnext\nend\n')[component]
    cls = dict(nat=nat.NatDecisions, identity=identity.IdentityDecisions, inspection=inspection.InspectionDecisions)[component]
    decision = cls(hashlib.sha256(raw).hexdigest(), BLUE)
    body = project(raw, **{component + '_decisions': decision})
    assert module().load_assessment_v3(module().canonical_assessment_v3_bytes(body), original_source=parse_config(raw)) == body
    with pytest.raises(a.AssessmentError):
        project(raw, **{component + '_decisions': cls(hashlib.sha256(raw).hexdigest(), n.SourceScope('vdom', 'red'))})


@pytest.mark.parametrize('component', ['nat', 'identity', 'inspection'])
def test_stale_decisions_rejected(component):
    from ccie_sidecar.firewall_migration import nat, identity, inspection
    cls = dict(nat=nat.NatDecisions, identity=identity.IdentityDecisions, inspection=inspection.InspectionDecisions)[component]
    with pytest.raises(a.AssessmentError):
        build(**{component + '_decisions': cls('0' * 64)})


def test_owned_source_reparse_ignores_fabricated_ast_and_reprojection_rejects_value_tamper():
    from dataclasses import replace
    parsed = parse_config(source())
    forged = replace(parsed, nodes=())
    expected = project(source())
    assert module().build_assessment_v3(forged, selected_scope=BLUE, scope=scope()) == expected
    d = next(r['definition'] for r in expected['resources'] if r['component'] == 'nat')
    d['external_ip'] = '192.0.2.99'
    # Coherent literal values without the original are representation, not authenticity.
    module().validate_assessment_v3(expected)
    with pytest.raises(a.AssessmentError):
        module().validate_assessment_v3(expected, original_source=parsed)


def test_suppressed_policy_resource_cannot_be_hidden_by_updating_component_lists():
    body = project(source())
    body['resources'] = [r for r in body['resources'] if not (
        r['component'] == 'inspection' and r['definition']['kind'] == 'ipv4_policy')]
    with pytest.raises(a.AssessmentError):
        module().validate_assessment_v3(body)


@pytest.mark.parametrize('version', [True, 3.0, '3', 0, 4, None])
def test_exact_semantic_input_version(version):
    doc = dict(version=version, kind='analysis_inputs', source_sha256=hashlib.sha256(EMPTY).hexdigest(),
        selected_context=dict(kind='vdom', vdom='blue'), scope=scope(()),
        component_decisions={name: None for name in COMPONENTS})
    with pytest.raises(protocol.ProtocolError):
        protocol.canonical_analysis_inputs(doc)


def test_missing_identity_and_inspection_typed_decisions_roundtrip():
    from ccie_sidecar.firewall_migration import identity, inspection
    raw = wrap('config user group\nedit g\nnext\nend\n')
    # Missing relationship prevents an enum answer repairing a blocked declaration.
    initial = project(raw)
    owner = next(r['item_id'] for r in initial['resources'] if r['component'] == 'identity')
    with pytest.raises(a.AssessmentError):
        project(raw, identity_decisions=identity.IdentityDecisions(hashlib.sha256(raw).hexdigest(), missing_values=(
            identity.MissingValueDecision(owner, 'group-type', 'firewall'),)))
    raw = source().replace(b'set group-type firewall\n', b'')
    first = project(raw)
    owner = next(r['item_id'] for r in first['resources'] if r['component'] == 'identity' and r['definition']['kind'] == 'group')
    decision = identity.IdentityDecisions(hashlib.sha256(raw).hexdigest(), missing_values=(
        identity.MissingValueDecision(owner, 'group-type', 'firewall'),))
    body = project(raw, identity_decisions=decision)
    assert any(q['component'] == 'identity' and q['code'] == 'missing_identity_value' and q['answered'] for q in body['questions'])
    assert module().load_assessment_v3(module().canonical_assessment_v3_bytes(body), original_source=parse_config(raw)) == body
    raw = wrap('config firewall policy\nedit p\nset action accept\nnext\nend\n')
    first = project(raw)
    owner = next(r['item_id'] for r in first['resources'] if r['component'] == 'inspection')
    decision = inspection.InspectionDecisions(hashlib.sha256(raw).hexdigest(), missing_values=tuple(
        inspection.MissingInspectionValue(owner, code, value) for code, value in (
            ('utm-status', 'disable'), ('inspection-mode', 'flow'), ('profile-type', 'single'))))
    body = project(raw, inspection_decisions=decision)
    assert all(q['answered'] for q in body['questions'] if q['component'] == 'inspection')
    assert body['components'][8]['explicit_facts_complete']
    assert not body['components'][8]['effective_protection_resolved']
    assert module().load_assessment_v3(module().canonical_assessment_v3_bytes(body), original_source=parse_config(raw)) == body


def test_identity_relationship_answer_exact_question_and_candidate():
    from ccie_sidecar.firewall_migration import identity
    raw = wrap('config user fsso\nedit c\nset server ENDPOINT-CANARY\nnext\nend\n'
               'config user adgrp\nedit g\nnext\nend\n')
    assessed = identity.assess_identity(parse_config(raw), selected_scope=BLUE, scope=scope())
    q = next(q for q in assessed.questions if q.code == 'missing_identity_relationship')
    decision = identity.IdentityDecisions(hashlib.sha256(raw).hexdigest(), relationships=(
        identity.RelationshipDecision(q.question_id, q.candidate_ids[0]),))
    body = project(raw, identity_decisions=decision)
    assert any(q['component'] == 'identity' and q['code'] == 'missing_identity_relationship' and q['answered'] for q in body['questions'])
    assert module().load_assessment_v3(module().canonical_assessment_v3_bytes(body), original_source=parse_config(raw)) == body
    for qid, cid in [(q.question_id + 'bad', q.candidate_ids[0]), (q.question_id, '0' * 64)]:
        with pytest.raises(a.AssessmentError):
            project(raw, identity_decisions=identity.IdentityDecisions(hashlib.sha256(raw).hexdigest(), relationships=(
                identity.RelationshipDecision(qid, cid),)))


@pytest.mark.parametrize('name', ['nat', 'identity', 'inspection'])
@pytest.mark.parametrize('case', ['unknown', 'explicit_override', 'wrong_kind'])
def test_unused_override_and_wrong_kind_decisions(name, case):
    from ccie_sidecar.firewall_migration import nat, identity, inspection
    raw = source()
    first = project(raw)
    owner = next(r['item_id'] for r in first['resources'] if r['component'] == name)
    if case == 'unknown':
        owner = '0' * 64
    digest = hashlib.sha256(raw).hexdigest()
    decision = {
        'nat': lambda: nat.NatDecisions(digest, missing_modes=(nat.MissingModeDecision(
            owner, 'central-nat' if case != 'wrong_kind' else 'status', 'disable'),)),
        'identity': lambda: identity.IdentityDecisions(digest, missing_values=(identity.MissingValueDecision(
            owner, 'type' if case != 'wrong_kind' else 'status', 'regular'),)),
        'inspection': lambda: inspection.InspectionDecisions(digest, missing_values=(inspection.MissingInspectionValue(
            owner, 'utm-status' if case != 'wrong_kind' else 'status', 'enable'),)),
    }[name]()
    with pytest.raises(a.AssessmentError):
        project(raw, **{name + '_decisions': decision})


def test_finite_question_choices_and_requirement_suppression_with_repaired_lists():
    body = project(source())
    body['requirements'] = []
    for c in body['components'][6:]:
        c['requirement_ids'] = []
    with pytest.raises(a.AssessmentError):
        module().validate_assessment_v3(body)
    raw = wrap('config system settings\nend\n')
    body = project(raw)
    body['questions'][0]['choices'].reverse()
    with pytest.raises(a.AssessmentError):
        module().validate_assessment_v3(body)


def test_reference_ambiguity_candidate_order_and_wrong_scope():
    raw = wrap('config user ldap\nedit x\nnext\nedit x\nnext\nend\n'
               'config user group\nedit g\nset group-type firewall\nset member x\nnext\nend\n')
    body = project(raw)
    ref = next(r for r in body['resources'] if r['component'] == 'identity' and r['definition']['kind'] == 'group')['definition']['references'][0]
    assert ref['state'] == 'ambiguous' and len(ref['candidate_ids']) == 2
    ref['candidate_ids'].reverse()
    with pytest.raises(a.AssessmentError):
        module().validate_assessment_v3(body)
    raw = source() + b'config vdom\nedit red\nconfig user ldap\nedit redldap\nnext\nend\nnext\nend\n'
    body = project(raw)
    # Select the LDAP entry, not the containing VDOM scope declaration.
    red = next(r['id'] for r in body['inventory']['items'] if r['source_context'] == dict(kind='vdom', vdom='red') and r['role'] == 'entry')
    ref = next(r for r in body['resources'] if r['component'] == 'identity' and r['definition']['kind'] == 'group')['definition']['references'][0]
    ref['candidate_ids'] = [red]
    with pytest.raises(a.AssessmentError):
        module().validate_assessment_v3(body)


@pytest.mark.parametrize('case', ['source_span', 'table', 'excluded_blocker', 'reference_state', 'required_table'])
def test_geometry_and_feature_claims(case):
    body = project(source())
    r = next(r for r in body['resources'] if r['component'] == 'inspection' and r['definition']['kind'] == 'ipv4_policy')
    if case == 'source_span':
        r['definition']['span']['byte_start'] += 1
    elif case == 'table':
        r['definition']['table_id'] = '0' * 64
    elif case == 'excluded_blocker':
        body = project(source(), ('access_policies',))
        body['components'][8]['blocked_features'].append('inspection')
    elif case == 'reference_state':
        r['definition']['references'][0]['state'] = 'missing'
    else:
        body['components'][6]['tables'].clear()
        body['components'][6]['mode']['facts'].clear()
        body['components'][6]['mode']['declared_mode'] = None
    with pytest.raises(a.AssessmentError):
        module().validate_assessment_v3(body)


def test_fixed_byte_and_depth_budget_before_canonicalization(monkeypatch):
    m = module()
    assert m.MAX_BYTES == 128 * 1024 * 1024
    body = project(EMPTY)
    monkeypatch.setattr(m, 'MAX_BYTES', 64)
    monkeypatch.setattr(a, '_canonical', lambda value: pytest.fail('canonicalization preceded the byte guard'))
    with pytest.raises(a.AssessmentError):
        m.canonical_assessment_v3_bytes(body)


def test_v3_input_exact_root_keys_nine_buckets_and_closed_answers():
    from test_analysis_worker_v3 import inputs
    doc = inputs()
    assert set(doc) == {'version', 'kind', 'source_sha256', 'selected_context', 'scope', 'component_decisions'}
    assert list(doc['component_decisions']) == COMPONENTS
    assert protocol.load_analysis_inputs(protocol.canonical_analysis_inputs(doc), expected_source_sha256=doc['source_sha256']) == doc
    for key in COMPONENTS:
        altered = copy.deepcopy(doc)
        del altered['component_decisions'][key]
        with pytest.raises(protocol.ProtocolError):
            protocol.canonical_analysis_inputs(altered)
    for key in ('questions', 'source_coverage_complete', 'requirements'):
        altered = dict(doc, **{key: []})
        with pytest.raises(protocol.ProtocolError):
            protocol.canonical_analysis_inputs(altered)


@pytest.mark.parametrize('value', ['plain', 'é漢😀', '\\"\\\\\\b\\f\\n\\r\\t\\u0000', ['x', None, True, False, 123, -9]])
def test_exact_escaped_utf8_budget(value, monkeypatch):
    m = module()
    expected = len(json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(',', ':')).encode())
    monkeypatch.setattr(m, 'MAX_BYTES', expected)
    m._bounded(value)
    monkeypatch.setattr(m, 'MAX_BYTES', expected - 1)
    with pytest.raises(a.AssessmentError):
        m._bounded(value)


@pytest.mark.parametrize('subtype', ['simple', 'anonymous', 'regular'])
def test_identity_subtypes_and_opaque_nested_group_names(subtype):
    raw = wrap('config user ldap\nedit DIRECTORY-LABEL-CANARY\nset type ' + subtype +
        '\nset group-member-check group-object\nset server ENDPOINT-CANARY\nset cnid uid\nset dn DN-CANARY\nnext\nend\n'
        'config user group\nedit GROUP-CANARY\nset group-type firewall\nconfig match\nedit 1\n'
        'set server-name DIRECTORY-LABEL-CANARY\nset group-name GROUP-DN-CANARY\nnext\nend\nnext\nend\n')
    body = project(raw)
    resources = [r for r in body['resources'] if r['component'] == 'identity']
    ldap = next(r['definition'] for r in resources if r['definition']['kind'] == 'ldap')
    assert any(f['code'] == 'type' and f['value'] == subtype for f in ldap['facts'])
    match = next(r['definition'] for r in resources if r['definition']['kind'] == 'group_match')
    opaque = next(r for r in match['references'] if r['role'] == 'opaque_directory_group')
    assert opaque['state'] == 'directory_unverified' and opaque['candidate_ids'] == []
    encoded = module().canonical_assessment_v3_bytes(body)
    assert b'CANARY' not in encoded
    assert module().load_assessment_v3(encoded, original_source=parse_config(raw)) == body


def test_approved_dependency_is_active_without_changing_selected_or_excluded():
    raw = source()
    configured = scope(('access_policies',))
    configured['approved_dependencies'] = ['inspection']
    configured['excluded'].remove('inspection')
    body = module().build_assessment_v3(parse_config(raw), selected_scope=BLUE, scope=configured)
    assert body['scope'] == configured
    assert set(body['blocked_features']) <= {'access_policies', 'inspection'}
    assert all(r['definition']['disposition'] == 'selected' for r in body['resources'] if r['component'] == 'inspection')


def test_record_budget_checked_before_projection_canonicalization(monkeypatch):
    m = module()
    body = project(EMPTY)
    monkeypatch.setattr(a, 'MAX_SOURCE_RECORDS', 1)
    monkeypatch.setattr(a, '_canonical', lambda value: pytest.fail('canonicalization preceded the record guard'))
    with pytest.raises(a.AssessmentError):
        m.canonical_assessment_v3_bytes(body)


@pytest.mark.parametrize('name,fragment', [
    ('nat', 'config system settings\nset central-nat disable\nset ngfw-mode profile-based\nend\n'),
    ('identity', 'config user radius\nedit r\nnext\nend\n'),
    ('inspection', 'config firewall proxy-policy\nedit p\nnext\nend\n'),
])
def test_false_clear_with_repaired_flags_and_component_lists_is_rejected(name, fragment):
    body = project(wrap(fragment), (name,))
    c = next(c for c in body['components'] if c['name'] == name)
    body['issues'] = [q for q in body['issues'] if q['component'] != name]
    body['questions'] = [q for q in body['questions'] if q['component'] != name]
    c.update(issue_ids=[], question_ids=[], blocked=False, blocked_features=[])
    if name == 'inspection':
        c['explicit_facts_complete'] = True
    for r in body['resources']:
        if r['component'] == name:
            r['definition']['declaration_complete'] = True
    body['blocked'] = any(c['blocked'] for c in body['components'])
    body['blocked_features'] = [f for f in FEATURES if any(f in c['blocked_features'] for c in body['components'])]
    with pytest.raises(a.AssessmentError):
        module().validate_assessment_v3(body)


def test_duplicate_and_nesting_rejected():
    with pytest.raises(a.AssessmentError):
        module().load_assessment_v3('{"version":3,"version":3}')
    with pytest.raises(a.AssessmentError):
        module().load_assessment_v3('[' * 33 + '0' + ']' * 33)
