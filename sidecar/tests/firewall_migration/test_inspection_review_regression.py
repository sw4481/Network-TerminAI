"""Review reproductions; original 42 inspection tests remain unchanged."""
from dataclasses import fields, is_dataclass

import pytest

from ccie_sidecar.firewall_migration import inspection as m
from ccie_sidecar.firewall_migration.fortios import parse_config
from ccie_sidecar.firewall_migration.normalize import SourceScope

BLUE = SourceScope('vdom', 'blue')
RED = SourceScope('vdom', 'red')
FEATURES = ('network_objects', 'service_objects', 'interfaces_zones', 'static_routes',
            'access_policies', 'nat', 'identity', 'inspection')
SCOPE = dict(version=1, kind='scope', selected=['inspection', 'access_policies'],
             approved_dependencies=[], excluded=[x for x in FEATURES if x not in ('inspection', 'access_policies')])
ACCESS_ONLY = dict(SCOPE, selected=['access_policies'], excluded=[x for x in FEATURES if x != 'access_policies'])
CONTROLS = 'set utm-status enable\nset inspection-mode flow\nset profile-type single'
HEADER = '#config-version=FGTTEST-7.6.4-FW-build9999-test\n'


def table(path, body='', name='p'):
    return f'config {path}\nedit "{name}"\n{body}\nnext\nend\n'


def parsed(body, header=''):
    return parse_config(header + f'config vdom\nedit blue\n{body}next\nend\n')


def assess(body, *, scope=SCOPE, header='', decisions=None):
    return m.assess_inspection(parsed(body, header), selected_scope=BLUE, scope=scope, decisions=decisions)


def codes(result):
    return {i.code for i in result.issues}


def policy(result):
    return next(r for r in result.resources if r.kind == 'ipv4_policy')


def walk(value):
    yield value
    if is_dataclass(value):
        for f in fields(value):
            yield from walk(getattr(value, f.name))
    elif isinstance(value, tuple):
        for obj in value:
            yield from walk(obj)


@pytest.mark.parametrize('unrelated', [
    table('antivirus profile', 'set UNKNOWN_FIELD_CANARY SECRET_OPERAND_CANARY', 'unrelated'),
    table('ips sensor', 'set UNKNOWN_FIELD_CANARY SECRET_OPERAND_CANARY', 'unrelated'),
    table('firewall profile-group', 'set av-profile missing', 'unrelated'),
])
def test_dependency_only_observation_ignores_unreferenced_profiles(unrelated):
    sensor = table('ips sensor', name='s')
    retained = table('firewall policy', CONTROLS + '\nset ips-sensor s', '1')
    baseline = assess(sensor + retained, scope=ACCESS_ONLY)
    # An unrelated sibling edit must not be confused with repeated table context.
    body = (sensor.removesuffix('end\n') + unrelated.removeprefix('config ips sensor\n')
            if unrelated.startswith('config ips sensor\n') else sensor + unrelated)
    result = assess(body + retained, scope=ACCESS_ONLY)
    assert codes(result) == codes(baseline) == {'unselected_inspection_dependency'}
    assert len(result.resources) == len(baseline.resources) == 2
    assert {r.kind for r in result.resources} == {'ipv4_policy', 'ips-sensor'}
    assert all('CANARY' not in obj for obj in walk(result) if isinstance(obj, str))


@pytest.mark.parametrize('field', ['internet-service', 'internet-service-name',
                                    'srcaddr-negate', 'dstaddr-negate', 'service-negate'])
def test_known_matching_fields_are_presence_only_outside_inspection(field):
    body = table('firewall policy', CONTROLS + f'\nset {field} PRIVATE_MATCH_CANARY', '1')
    result = assess(body)
    assert result.explicit_facts_complete and not result.issues
    assert len(policy(result).fields) == 4
    assert policy(result).fields[-1].code is None
    assert policy(result).fields[-1].disposition == 'other_slice'
    assert all('PRIVATE_MATCH_CANARY' not in obj for obj in walk(result) if isinstance(obj, str))
    unknown = assess(table('firewall policy', CONTROLS + '\nset internet-service-FUTURE_CANARY UNKNOWN_CANARY', '1'))
    assert 'unsupported_material_field' in codes(unknown)
    assert not unknown.explicit_facts_complete


@pytest.mark.parametrize('grouped', [False, True])
def test_explicit_av_policy_mode_mismatch_is_source_relation_blocker(grouped):
    body = table('antivirus profile', 'set feature-set proxy', 'av')
    if grouped:
        body += table('firewall profile-group', 'set av-profile av', 'g')
        controls = CONTROLS.replace('single', 'group') + '\nset profile-group g'
    else:
        controls = CONTROLS + '\nset av-profile av'
    body += table('firewall policy', controls, '1')
    result = assess(body, header=HEADER)
    assert 'inspection_architecture_mismatch' in codes(result)
    assert not result.explicit_facts_complete and not policy(result).declaration_complete
    relation = [q for q in result.questions if q.code == 'inspection_architecture_mismatch']
    assert len(relation) == 1 and relation[0].item_id == policy(result).item_id
    assert relation[0].requires_reimport and not relation[0].choices
    assert {f.code: f.value for f in policy(result).facts}['inspection-mode'] == 'flow'
    av = next(r for r in result.resources if r.kind == 'av-profile')
    assert {f.code: f.value for f in av.facts} == {'feature-set': 'proxy'}
    assert not result.effective_protection_resolved and not result.target_equivalence_resolved


@pytest.mark.parametrize('scope', [SCOPE, ACCESS_ONLY])
def test_unsupported_proxy_policy_retains_only_opaque_inspection_presence(scope):
    body = table('firewall proxy-policy', CONTROLS + '\nset ips-sensor PROFILE_LABEL_CANARY\nset password SECRET_CANARY', '1')
    result = assess(body, scope=scope)
    assert 'unsupported_policy_inspection_semantics' in codes(result)
    assert not result.explicit_facts_complete and len(result.resources) == 1
    resource = result.resources[0]
    assert resource.kind == 'unsupported_policy' and not resource.declaration_complete
    assert not resource.facts and not resource.references
    assert len(resource.fields) == 5
    assert any(r.code == 'intrusion_actions_order_failure' for r in result.requirements)
    assert all(not r.resolved for r in result.requirements)
    assert any(q.code == 'unsupported_policy_inspection_semantics' and q.requires_reimport for q in result.questions)
    assert all('CANARY' not in obj for obj in walk(result) if isinstance(obj, str))
    if scope == ACCESS_ONLY:
        assert 'unselected_inspection_dependency' in codes(result)


def test_unstable_missing_questions_do_not_advertise_unusable_answers():
    body = table('firewall policy', 'set ips-sensor p', '1') + table('firewall policy', 'set ips-sensor p', '2')
    result = assess(body)
    questions = [q for q in result.questions if q.code == 'missing_material_control']
    assert len(questions) == 6
    assert all(q.requires_reimport and not q.choices and not q.answered for q in questions)
    src = parsed(body)
    with pytest.raises(m.InspectionError, match='unused_decision'):
        assess(body, decisions=m.InspectionDecisions(src.sha256, missing_values=(
            m.MissingInspectionValue(questions[0].item_id, questions[0].field_code, 'enable'),)))


def test_group_dependency_observation_is_finite_closure_not_all_profiles(monkeypatch):
    body = (table('antivirus profile', name='av')
            + table('firewall profile-group', 'set av-profile av', 'g')
            + table('ips sensor', 'set UNKNOWN_FIELD_CANARY SECRET_CANARY', 'unused')
            + table('firewall policy', CONTROLS.replace('single', 'group') + '\nset profile-group g', '1'))
    monkeypatch.setattr(m, 'MAX_REFERENCES', 4)
    result = assess(body, scope=ACCESS_ONLY)
    assert codes(result) == {'unselected_inspection_dependency'}
    assert len(result.resources) == 3
    assert {r.kind for r in result.resources} == {'ipv4_policy', 'profile-group', 'av-profile'}
    assert all(ref.state == 'located' for r in result.resources for ref in r.references)
    assert all('CANARY' not in obj for obj in walk(result) if isinstance(obj, str))
    monkeypatch.setattr(m, 'MAX_REFERENCES', 3)
    with pytest.raises(m.InspectionError, match='assessment_limit'):
        assess(body, scope=ACCESS_ONLY)


@pytest.mark.parametrize('mode', ['flow', 'proxy'])
@pytest.mark.parametrize('grouped', [False, True])
def test_equal_explicit_av_mode_is_not_mismatch_or_effective_proof(mode, grouped):
    body = table('antivirus profile', f'set feature-set {mode}', 'av')
    if grouped:
        body += table('firewall profile-group', 'set av-profile av', 'g')
        controls = CONTROLS.replace('single', 'group') + '\nset profile-group g'
    else:
        controls = CONTROLS + '\nset av-profile av'
    body += table('firewall policy', controls.replace('inspection-mode flow', f'inspection-mode {mode}'), '1')
    result = assess(body, header=HEADER)
    assert result.explicit_facts_complete and not result.issues
    assert not result.effective_protection_resolved and not result.target_equivalence_resolved


def test_explicit_architecture_mismatch_is_not_silently_repaired_by_answer():
    body = (table('antivirus profile', 'set feature-set proxy', 'av')
            + table('firewall policy', CONTROLS + '\nset av-profile av', '1'))
    src = parsed(body, HEADER)
    result = assess(body, header=HEADER)
    with pytest.raises(m.InspectionError, match='unused_decision'):
        assess(body, header=HEADER, decisions=m.InspectionDecisions(src.sha256, missing_values=(
            m.MissingInspectionValue(policy(result).item_id, 'inspection-mode', 'proxy'),)))


@pytest.mark.parametrize('budget', ['MAX_REFERENCES', 'MAX_GENERATED', 'MAX_ACCOUNTING', 'MAX_OUTPUT_RECORDS'])
def test_unsupported_policy_presence_obeys_output_and_reference_budgets(monkeypatch, budget):
    monkeypatch.setattr(m, budget, 0)
    body = table('firewall proxy-policy', 'set ips-sensor SECRET_CANARY', '1')
    with pytest.raises(m.InspectionError, match='assessment_limit'):
        assess(body)


def test_mismatched_unscoped_binding_rejected_not_vacuously_complete():
    src = parse_config(table('ips sensor') + table('firewall policy', CONTROLS + '\nset ips-sensor p', '1'))
    with pytest.raises(m.InspectionError, match='invalid_decision'):
        m.assess_inspection(src, selected_scope=BLUE, scope=SCOPE,
                            decisions=m.InspectionDecisions(src.sha256, unscoped_binding=RED))
