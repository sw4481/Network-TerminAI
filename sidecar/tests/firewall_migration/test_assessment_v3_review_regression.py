"""Review regressions: inventory-derived missing facts and empty dependency namespaces."""
from copy import deepcopy
import hashlib

import pytest

from ccie_sidecar.firewall_migration import assessment as a, identity, inspection
from ccie_sidecar.firewall_migration.fortios import parse_config
from test_assessment_v3 import BLUE, FEATURES, module, project, scope, source, wrap


def repair_summaries(body):
    for component in body['components']:
        name = component['name']
        issues = [q for q in body['issues'] if q['component'] == name]
        component['issue_ids'] = [q['id'] for q in issues]
        component['blocked'] = any(q['blocking'] for q in issues)
        if not component['blocked']:
            component['blocked_features'] = []
        if name in ('nat', 'identity', 'inspection'):
            component['question_ids'] = [q['id'] for q in body['questions'] if q['component'] == name]
        if name == 'inspection':
            component['explicit_facts_complete'] = not issues
    body['blocked'] = any(c['blocked'] for c in body['components'])
    body['blocked_features'] = [f for f in FEATURES if any(f in c['blocked_features'] for c in body['components'])]


@pytest.mark.parametrize('name', ['inspection', 'identity'])
def test_retained_inventory_requires_missing_questions_fields_and_diagnostics(name):
    raw = (wrap('config firewall policy\nedit p\nset action accept\nnext\nend\n')
           if name == 'inspection' else wrap('config user ldap\nedit ldap\nset type regular\n'
               'set group-member-check group-object\nset server ENDPOINT-CANARY\nset cnid uid\nset dn DN-CANARY\nnext\nend\n'
               'config user group\nedit g\nset member ldap\nnext\nend\n'))
    original = project(raw, (name,))
    component = next(c for c in original['components'] if c['name'] == name)
    assert component['blocked']
    body = deepcopy(original)
    missing_code = 'missing_material_control' if name == 'inspection' else 'missing_identity_value'
    body['questions'] = [q for q in body['questions'] if not (q['component'] == name and q['code'] == missing_code)]
    body['issues'] = [q for q in body['issues'] if not (q['component'] == name and q['code'] == missing_code)]
    for r in body['resources']:
        if r['component'] == name:
            d = r['definition']
            d['fields'] = [f for f in d['fields'] if f['provenance'] not in ('UNKNOWN', 'OPERATOR')]
            d['declaration_complete'] = True
    repair_summaries(body)
    assert next(c for c in body['components'] if c['name'] == name)['blocked'] is False
    # The retained source inventory is unchanged: missing material cannot vanish
    # merely because every generated representation and summary was removed.
    assert body['inventory'] == original['inventory']
    with pytest.raises(a.AssessmentError):
        module().validate_assessment_v3(body)


@pytest.mark.parametrize('fragment', [
    'set action accept\n',
    'unset inspection-mode\n',
    'append inspection-mode flow\n',
    'delete inspection-mode\n',
    'config inspection-mode\nend\n',
    'set utm-status disable\nset inspection-mode flow\nset profile-type single\n',
])
def test_inspection_absence_is_not_confused_with_node_mutation_or_explicit_presence(fragment):
    raw = wrap('config firewall policy\nedit p\n' + fragment + 'next\nend\n')
    body = project(raw, ('inspection',))
    encoded = module().canonical_assessment_v3_bytes(body)
    assert module().load_assessment_v3(encoded, original_source=parse_config(raw)) == body
    missing = {q['field_name'] for q in body['questions'] if q['component'] == 'inspection'
               and q['code'] == 'missing_material_control'}
    if fragment.startswith(('unset ', 'append ', 'delete ')):
        assert missing == {'utm-status', 'profile-type'}
    elif fragment.startswith('config '):
        assert missing == {'utm-status', 'inspection-mode', 'profile-type'}
    elif fragment.startswith('set utm-status'):
        assert missing == set()
    else:
        assert missing == {'utm-status', 'inspection-mode', 'profile-type'}


@pytest.mark.parametrize('material', ['', 'unset group-type\n', 'delete group-type\n',
    'config group-type\nend\n', 'set group-type firewall\n'])
def test_identity_enum_absence_node_mutation_and_explicit_presence_remain_valid(material):
    raw = source().replace(b'set group-type firewall\n', material.encode())
    body = project(raw, ('identity',))
    encoded = module().canonical_assessment_v3_bytes(body)
    assert module().load_assessment_v3(encoded, original_source=parse_config(raw)) == body
    questions = [q for q in body['questions'] if q['component'] == 'identity'
                 and q['code'] == 'missing_identity_value' and q['field_name'] == 'group-type']
    assert bool(questions) == (not material or material.startswith('config '))


def test_operator_missing_answers_still_satisfy_inventory_derived_accounting():
    raw = wrap('config firewall policy\nedit p\nset action accept\nnext\nend\n')
    initial = project(raw, ('inspection',))
    owner = next(r['item_id'] for r in initial['resources'] if r['component'] == 'inspection')
    decision = inspection.InspectionDecisions(hashlib.sha256(raw).hexdigest(), missing_values=tuple(
        inspection.MissingInspectionValue(owner, code, value) for code, value in (
            ('utm-status', 'disable'), ('inspection-mode', 'flow'), ('profile-type', 'single'))))
    body = project(raw, ('inspection',), inspection_decisions=decision)
    assert all(q['answered'] for q in body['questions'] if q['component'] == 'inspection')
    assert module().load_assessment_v3(module().canonical_assessment_v3_bytes(body), original_source=parse_config(raw)) == body
    raw = source().replace(b'set group-type firewall\n', b'')
    initial = project(raw, ('identity',))
    owner = next(r['item_id'] for r in initial['resources'] if r['component'] == 'identity' and r['definition']['kind'] == 'group')
    decision = identity.IdentityDecisions(hashlib.sha256(raw).hexdigest(), missing_values=(
        identity.MissingValueDecision(owner, 'group-type', 'firewall'),))
    body = project(raw, ('identity',), identity_decisions=decision)
    assert any(q['answered'] and q['code'] == 'missing_identity_value' for q in body['questions'])
    assert module().load_assessment_v3(module().canonical_assessment_v3_bytes(body), original_source=parse_config(raw)) == body


@pytest.mark.parametrize('mode', ['single', 'group'])
@pytest.mark.parametrize('mutation', ['set', 'append'])
def test_empty_referenced_inspection_namespace_is_observed_without_autoselection(mode, mutation):
    profiles = ('config antivirus profile\nend\n'
                'config ips sensor\nset unknown-field UNRELATED-OPERAND-CANARY\nend\n')
    if mode == 'group':
        profiles += ('config firewall profile-group\nedit GROUP-LABEL-CANARY\n'
                     + mutation + ' av-profile MISSING-LABEL-CANARY\nnext\nend\n')
        selected_role = 'set profile-group GROUP-LABEL-CANARY\n'
    else:
        selected_role = mutation + ' av-profile MISSING-LABEL-CANARY\n'
    raw = wrap(profiles + 'config firewall policy\nedit p\nset action accept\nset utm-status enable\n'
               'set inspection-mode flow\nset profile-type ' + mode + '\n' + selected_role + 'next\nend\n')
    body = project(raw, ('access_policies',))
    component = body['components'][8]
    assert {t['kind'] for t in component['tables']} == ({'ipv4_policy', 'av-profile', 'profile-group'}
                                                      if mode == 'group' else {'ipv4_policy', 'av-profile'})
    assert body['scope'] == scope(('access_policies',))
    assert set(component['blocked_features']) <= {'access_policies'}
    assert 'inspection' not in body['scope']['approved_dependencies']
    assert all(r['definition']['kind'] != 'ips-sensor' for r in body['resources'] if r['component'] == 'inspection')
    encoded = module().canonical_assessment_v3_bytes(body)
    assert b'CANARY' not in encoded
    assert module().load_assessment_v3(encoded, original_source=parse_config(raw)) == body


@pytest.mark.parametrize('name', ['inspection', 'identity'])
def test_retained_source_mutation_cannot_be_reclassified_as_other_slice(name):
    raw = (wrap('config firewall policy\nedit p\nset action accept\nset utm-status enable\n'
                'unset inspection-mode\nset profile-type single\nnext\nend\n') if name == 'inspection' else
           wrap('config user ldap\nedit l\nunset type\nset group-member-check group-object\n'
                'set server ENDPOINT-CANARY\nset cnid uid\nset dn DN-CANARY\nnext\nend\n'))
    body = project(raw, (name,))
    field = 'inspection-mode' if name == 'inspection' else 'type'
    for resource in body['resources']:
        if resource['component'] == name:
            resource['definition']['declaration_complete'] = True
            for f in resource['definition']['fields']:
                if f['code'] == field:
                    f.update(code=None, disposition='other_slice' if name == 'inspection' else 'separate_slice')
    body['issues'] = [q for q in body['issues'] if q['component'] != name or not q['blocking']]
    repair_summaries(body)
    assert next(c for c in body['components'] if c['name'] == name)['blocked'] is False
    with pytest.raises(a.AssessmentError):
        module().validate_assessment_v3(body)


@pytest.mark.parametrize('case', ['unknown_source', 'unknown_table', 'malformed_span'])
def test_review_paths_keep_malformed_lookups_owned(case):
    body = project(wrap('config firewall policy\nedit p\nset action accept\nnext\nend\n'), ('inspection',))
    if case == 'unknown_source':
        body['questions'][0]['source_id'] = '0' * 64
    elif case == 'unknown_table':
        next(r for r in body['resources'] if r['component'] == 'inspection')['definition']['table_id'] = '0' * 64
    else:
        del body['questions'][0]['span']['byte_start']
    with pytest.raises(a.AssessmentError) as error:
        module().validate_assessment_v3(body)
    assert str(error.value) == 'Invalid source assessment.'
    assert error.value.__context__ is None
