"""Synthetic OFFLINE inspection facts; no target or live protection certification."""
from dataclasses import FrozenInstanceError, fields, is_dataclass

import pytest

from ccie_sidecar.firewall_migration import inspection as m
from ccie_sidecar.firewall_migration.fortios import Node, ParsedConfig, parse_config
from ccie_sidecar.firewall_migration.normalize import (
    FieldAccounting, InventoryItem, SourceScope, TableInventory,
)

BLUE = SourceScope('vdom', 'blue')
FEATURES = ('network_objects', 'service_objects', 'interfaces_zones', 'static_routes',
            'access_policies', 'nat', 'identity', 'inspection')
SCOPE = dict(version=1, kind='scope', selected=['inspection', 'access_policies'],
             approved_dependencies=[], excluded=[x for x in FEATURES if x not in ('inspection', 'access_policies')])
ROLES = (
    ('profile-group', 'firewall profile-group'),
    ('av-profile', 'antivirus profile'),
    ('ips-sensor', 'ips sensor'),
    ('webfilter-profile', 'webfilter profile'),
    ('dnsfilter-profile', 'dnsfilter profile'),
    ('application-list', 'application list'),
    ('ssl-ssh-profile', 'firewall ssl-ssh-profile'),
)
CONTROLS = 'set utm-status enable\nset inspection-mode flow\nset profile-type single'


def table(path, body='', name='p'):
    return f'config {path}\nedit "{name}"\n{body}\nnext\nend\n'


def parsed(body):
    return parse_config(f'config vdom\nedit blue\n{body}next\nend\n')


def assess(body, decisions=None, scope=SCOPE):
    return m.assess_inspection(parsed(body), selected_scope=BLUE, scope=scope, decisions=decisions)


def policy(result):
    return next(r for r in result.resources if r.kind == 'ipv4_policy')


def codes(result):
    return {i.code for i in result.issues}


def walk(value):
    yield value
    if is_dataclass(value):
        for f in fields(value):
            yield from walk(getattr(value, f.name))
    elif isinstance(value, (tuple, list)):
        for obj in value:
            yield from walk(obj)
    elif isinstance(value, dict):
        for key, obj in value.items():
            yield from walk(key)
            yield from walk(obj)


def test_single_all_observed_roles_complete_facts_not_equivalence():
    body = ''.join(table(path, name=role) for role, path in ROLES[1:])
    body += table('firewall policy', CONTROLS + '\n' + '\n'.join(f'set {r} {r}' for r, _ in ROLES[1:]), '1')
    result = assess(body)
    p = policy(result)
    assert p.declaration_complete and result.explicit_facts_complete
    assert {f.code: f.value for f in p.facts} == {
        'utm-status': 'enable', 'inspection-mode': 'flow', 'profile-type': 'single'}
    assert {r.role for r in p.references} == {r for r, _ in ROLES[1:]}
    assert all(r.state == 'located' and len(r.candidate_ids) == 1 for r in p.references)
    assert result.assessment_only
    assert not result.effective_protection_resolved and not result.target_equivalence_resolved
    assert all(not r.resolved for r in result.requirements)
    assert {'intrusion_actions_order_failure', 'file_malware_actions_order_failure',
            'application_actions_order_failure', 'url_dns_actions_order_failure',
            'tls_architecture_privacy_trust_failure_exclusions', 'residual_vendor_nonequivalence',
            'g4_positive_negative_encrypted_bypass_failure_live_evidence'} <= {r.code for r in result.requirements}
    with pytest.raises(FrozenInstanceError):
        result.explicit_facts_complete = False


def test_group_members_are_distinct_role_edges_not_union():
    body = table('antivirus profile', name='av') + table('ips sensor', name='ips')
    body += table('firewall profile-group', 'set av-profile av\nset ips-sensor ips', 'g')
    body += table('firewall policy', CONTROLS.replace('single', 'group') + '\nset profile-group g', '1')
    result = assess(body)
    group = next(r for r in result.resources if r.kind == 'profile-group')
    assert group.declaration_complete and policy(result).declaration_complete
    assert [(r.role, r.namespace, r.state) for r in group.references] == [
        ('av-profile', ('antivirus', 'profile'), 'located'), ('ips-sensor', ('ips', 'sensor'), 'located')]
    assert len(policy(result).references) == 1
    assert result.explicit_facts_complete and not result.effective_protection_resolved


def test_only_ips_does_not_invent_six_other_required_profiles():
    result = assess(table('ips sensor') + table('firewall policy', CONTROLS + '\nset ips-sensor p', '1'))
    assert result.explicit_facts_complete
    assert len(policy(result).references) == 1
    assert not result.questions
    assert not any('missing_required_profile' in c for c in codes(result))


@pytest.mark.parametrize('declarations,operand,state', [
    ('', 'p', 'missing'),
    (table('ips sensor') + table('ips sensor'), 'p', 'ambiguous'),
    (table('ips sensor', name='P'), 'p', 'missing'),
    (table('antivirus profile'), 'p', 'missing'),
    (table('ips sensor'), 'builtin-default', 'missing'),
])
def test_exact_namespace_case_no_builtin_or_last_wins(declarations, operand, state):
    result = assess(declarations + table('firewall policy', CONTROLS + f'\nset ips-sensor {operand}', '1'))
    assert policy(result).references[0].state == state
    assert not result.explicit_facts_complete
    assert result.questions
    assert all(q.requires_reimport for q in result.questions)


def test_no_global_or_other_vdom_fallback():
    src = ('config global\n' + table('ips sensor') + 'end\nconfig vdom\nedit red\n'
           + table('ips sensor') + 'next\nedit blue\n' + table('firewall policy', CONTROLS + '\nset ips-sensor p', '1')
           + 'next\nend\n')
    result = m.assess_inspection(parse_config(src), selected_scope=BLUE, scope=SCOPE)
    assert policy(result).references[0].state == 'missing'


@pytest.mark.parametrize('body,code', [
    ('set ips-sensor p', 'missing_material_control'),
    ('unset utm-status\nset ips-sensor p', 'unresolved_field_mutation'),
    (CONTROLS + '\nset utm-status disable', 'duplicate_field'),
    (CONTROLS.replace(' flow', ' INVALID_ENUM_CANARY'), 'invalid_literal'),
    (CONTROLS + '\nset profile-group p\nset ips-sensor p', 'contradictory_profile_architecture'),
])
def test_controls_absence_mutations_conflicts_no_defaults(body, code):
    result = assess(table('firewall policy', body, '1'))
    assert code in codes(result)
    assert not result.explicit_facts_complete
    assert 'INVALID_ENUM_CANARY' not in repr(tuple(walk(result)))


def test_selected_inspection_empty_policy_does_not_assume_utm_disabled():
    result = assess(table('firewall policy', 'set action accept', '1'))
    p = policy(result)
    assert not p.facts and not p.references and not p.declaration_complete
    assert {q.field_code for q in result.questions} == {'utm-status', 'inspection-mode', 'profile-type'}
    assert p.fields[0].disposition == 'other_slice'


def test_disabled_policy_and_utm_disabled_keep_references():
    result = assess(table('ips sensor') + table('firewall policy',
        CONTROLS.replace('utm-status enable', 'utm-status disable') + '\nset status disable\nset ips-sensor p', '1'))
    assert policy(result).references[0].state == 'located'
    assert {f.code: f.value for f in policy(result).facts}['status'] == 'disable'
    assert result.explicit_facts_complete


def test_unknown_nested_material_and_secret_canaries_absent_entire_owned_graph():
    canaries = ('SECRET_CANARY', 'FIELD_CANARY', 'ENDPOINT_CANARY', 'CERT_CANARY', 'KEY_CANARY', 'LABEL_CANARY')
    body = table('ips sensor', '''set password SECRET_CANARY
set FIELD_CANARY ENDPOINT_CANARY
config entries
edit 1
set certificate CERT_CANARY
set private-key KEY_CANARY
next
end''', 'LABEL_CANARY')
    body += table('firewall policy', CONTROLS + '\nset ips-sensor LABEL_CANARY', '1')
    result = assess(body)
    assert {'unsupported_material_field', 'unsupported_nested_material'} <= codes(result)
    assert not result.explicit_facts_complete
    for obj in walk(result):
        assert not isinstance(obj, (Node, ParsedConfig, InventoryItem, TableInventory, FieldAccounting, bytes, dict, list))
        assert not any(c in repr(obj) for c in canaries)
    profile = next(r for r in result.resources if r.kind == 'ips-sensor')
    assert len(profile.fields) == 3
    assert profile.fields[-1].disposition == 'unsupported_subtree'
    assert all(f.code is None for f in profile.fields)


@pytest.mark.parametrize('extra', ['profile-protocol-options', 'videofilter-profile', 'video-filter-profile',
                                    'voip-profile', 'file-filter-profile', 'cifs-profile', 'ips-voip-filter'])
def test_extra_group_roles_are_material_not_ignored(extra):
    result = assess(table('firewall profile-group', f'set {extra} PRIVATE_EXTRA_CANARY', 'g'))
    assert 'unsupported_protection_role' in codes(result)
    assert not result.explicit_facts_complete
    assert 'PRIVATE_EXTRA_CANARY' not in repr(tuple(walk(result)))


def test_tls_label_is_not_certificate_or_decryption_proof():
    result = assess(table('firewall ssl-ssh-profile', name='deep-inspection')
                    + table('firewall policy', CONTROLS + '\nset ssl-ssh-profile deep-inspection', '1')
                    + table('vpn certificate ca', 'set ca CERTIFICATE_BODY_CANARY', 'ca'))
    assert policy(result).references[0].state == 'located'
    assert not result.effective_protection_resolved
    assert 'tls_architecture_privacy_trust_failure_exclusions' in {r.code for r in result.requirements}
    assert 'CERTIFICATE_BODY_CANARY' not in repr(tuple(walk(result)))
    assert 'deep-inspection' not in repr(tuple(walk(result)))


def test_missing_answers_are_source_bound_typed_and_never_override():
    body = table('firewall policy', 'set ips-sensor p', '1') + table('ips sensor')
    source = parsed(body)
    initial = assess(body)
    owner = policy(initial).item_id
    answers = tuple(m.MissingInspectionValue(owner, k, v) for k, v in (
        ('utm-status', 'enable'), ('inspection-mode', 'proxy'), ('profile-type', 'single')))
    decisions = m.InspectionDecisions(source.sha256, missing_values=answers)
    result = assess(body, decisions)
    assert result.explicit_facts_complete and all(q.answered for q in result.questions)
    assert all(f.provenance == 'OPERATOR' for f in policy(result).facts)
    with pytest.raises(m.InspectionError, match='stale_decision'):
        assess(body + '\n', decisions)
    with pytest.raises(m.InspectionError, match='invalid_decision'):
        assess(body, m.InspectionDecisions(source.sha256, missing_values=(answers[0], answers[0])))
    explicit = table('firewall policy', CONTROLS, '1')
    explicit_source = parsed(explicit)
    owner = policy(assess(explicit)).item_id
    with pytest.raises(m.InspectionError, match='unused_decision'):
        assess(explicit, m.InspectionDecisions(explicit_source.sha256, missing_values=(
            m.MissingInspectionValue(owner, 'utm-status', 'disable'),)))


@pytest.mark.parametrize('control', ['unset utm-status', 'set utm-status enable\nset utm-status disable'])
def test_answers_cannot_repair_explicit_mutations_or_duplicates(control):
    body = table('firewall policy', control + '\nset ips-sensor p', '1')
    src = parsed(body)
    owner = policy(assess(body)).item_id
    with pytest.raises(m.InspectionError, match='unused_decision'):
        assess(body, m.InspectionDecisions(src.sha256, missing_values=(
            m.MissingInspectionValue(owner, 'utm-status', 'enable'),)))


def test_dependency_exclusion_does_not_autoselect_or_block_unrelated_features():
    scoped = dict(SCOPE, selected=['access_policies'], excluded=[x for x in FEATURES if x != 'access_policies'])
    body = table('firewall policy', CONTROLS + '\nset ips-sensor p', '1') + table('ips sensor')
    result = assess(body, scope=scoped)
    assert 'unselected_inspection_dependency' in codes(result)
    assert not result.explicit_facts_complete
    assert policy(result).references[0].state == 'located'
    unrelated = dict(SCOPE, selected=['network_objects'], excluded=[x for x in FEATURES if x != 'network_objects'])
    assert not assess(body, scope=unrelated).issues
    approved = dict(scoped, approved_dependencies=['inspection'], excluded=[x for x in FEATURES if x not in ('access_policies', 'inspection')])
    assert assess(body, scope=approved).explicit_facts_complete
    assert 'unselected_inspection_dependency' not in codes(assess(table('firewall policy', 'set action accept', '1'), scope=scoped))


@pytest.mark.parametrize('budget', ['MAX_REFERENCES', 'MAX_GENERATED', 'MAX_OUTPUT_FACTS', 'MAX_ACCOUNTING', 'MAX_OUTPUT_RECORDS'])
def test_budgets_fail_closed_without_partial_result(monkeypatch, budget):
    monkeypatch.setattr(m, budget, 0)
    with pytest.raises(m.InspectionError, match='assessment_limit'):
        assess(table('ips sensor', 'set unmodeled value') + table('firewall policy', CONTROLS + '\nset ips-sensor p', '1'))


def test_candidate_edges_are_charged_before_allocation(monkeypatch):
    monkeypatch.setattr(m, 'MAX_REFERENCES', 2)
    with pytest.raises(m.InspectionError, match='assessment_limit'):
        assess(table('ips sensor') * 2 + table('firewall policy', CONTROLS + '\nset ips-sensor p', '1'))


def test_av_feature_set_is_exact_release_path_arity_enum_gated_not_default():
    header = '#config-version=FGTTEST-7.6.4-FW-build9999-test\n'
    body = table('antivirus profile', 'set feature-set proxy')
    result = m.assess_inspection(parse_config(header + 'config vdom\nedit blue\n' + body + 'next\nend\n'),
                                 selected_scope=BLUE, scope=SCOPE)
    av = result.resources[0]
    assert [(f.code, f.value, f.provenance) for f in av.facts] == [
        ('feature-set', 'proxy', 'EXPLICIT_FORTIOS_7_6_4_CLI')]
    assert av.declaration_complete and not result.effective_protection_resolved
    assert not assess(table('antivirus profile')).resources[0].facts
    assert 'unsupported_material_field' in codes(assess(body))
    wrong_path = table('ips sensor', 'set feature-set proxy')
    wrong = m.assess_inspection(parse_config(header + 'config vdom\nedit blue\n' + wrong_path + 'next\nend\n'),
                                selected_scope=BLUE, scope=SCOPE)
    assert not wrong.resources[0].facts
    assert 'unsupported_material_field' in codes(wrong)
    for value in ('BAD_FEATURE_CANARY', 'proxy flow'):
        invalid_body = table('antivirus profile', 'set feature-set ' + value)
        invalid = m.assess_inspection(parse_config(header + 'config vdom\nedit blue\n' + invalid_body + 'next\nend\n'),
                                      selected_scope=BLUE, scope=SCOPE)
        assert not invalid.resources[0].facts and not invalid.explicit_facts_complete
        assert 'BAD_FEATURE_CANARY' not in repr(tuple(walk(invalid)))


def test_group_recursive_dependency_is_unsupported_not_walked():
    result = assess(table('firewall profile-group', 'set profile-group p'))
    assert 'unsupported_protection_role' in codes(result)
    assert not result.resources[0].references


def test_unscoped_requires_binding_and_preserves_both_contexts():
    src = parse_config(table('ips sensor') + table('firewall policy', CONTROLS + '\nset ips-sensor p', '1'))
    unresolved = m.assess_inspection(src, selected_scope=BLUE, scope=SCOPE)
    assert not unresolved.explicit_facts_complete
    assert policy(unresolved).references[0].state == 'unresolved'
    resolved = m.assess_inspection(src, selected_scope=BLUE, scope=SCOPE,
                                  decisions=m.InspectionDecisions(src.sha256, unscoped_binding=BLUE))
    assert resolved.explicit_facts_complete
    assert policy(resolved).source_scope == SourceScope('unresolved')
    assert policy(resolved).effective_scope == BLUE
    assert policy(resolved).scope_provenance == 'operator'


def test_invalid_inputs_and_answers_have_fixed_private_errors(monkeypatch):
    src = parsed(table('ips sensor'))
    for kwargs in ({'selected_scope': 'CONTEXT_CANARY', 'scope': SCOPE},
                   {'selected_scope': BLUE, 'scope': {'SECRET_FIELD_CANARY': 'SECRET_OPERAND_CANARY'}}):
        with pytest.raises(m.InspectionError) as exc:
            m.assess_inspection(src, **kwargs)
        assert 'CANARY' not in repr(exc.value)
    for answer in (m.MissingInspectionValue('owner', 'SECRET_FIELD_CANARY', 'SECRET_OPERAND_CANARY'),
                   m.MissingInspectionValue('owner', 'utm-status', True)):
        with pytest.raises(m.InspectionError, match='invalid_decision'):
            m.assess_inspection(src, selected_scope=BLUE, scope=SCOPE,
                                decisions=m.InspectionDecisions(src.sha256, missing_values=(answer,)))
    monkeypatch.setattr(m, 'MAX_DECISIONS', 0)
    with pytest.raises(m.InspectionError, match='invalid_decision'):
        m.assess_inspection(src, selected_scope=BLUE, scope=SCOPE, decisions=m.InspectionDecisions(
            src.sha256, missing_values=(m.MissingInspectionValue('owner', 'utm-status', 'enable'),)))


def test_shared_inventory_item_ceiling_is_not_bypassed(monkeypatch):
    from ccie_sidecar.firewall_migration import normalize
    monkeypatch.setattr(normalize, 'MAX_ITEMS', 0)
    with pytest.raises(m.InspectionError, match='assessment_limit'):
        assess(table('ips sensor'))


def test_ipv6_and_same_scope_cross_namespace_profiles_remain_independent():
    body = table('ips sensor') + table('antivirus profile')
    body += table('firewall policy6', CONTROLS + '\nset ips-sensor p\nset av-profile p', '1')
    result = assess(body)
    p = next(r for r in result.resources if r.kind == 'ipv6_policy')
    assert result.explicit_facts_complete
    assert p.references[0].candidate_ids != p.references[1].candidate_ids
    assert {r.state for r in p.references} == {'located'}


def test_mutation_invalidates_reference_location_without_last_wins():
    result = assess(table('ips sensor', 'set comment harmless\n')
                    + 'config ips sensor\ndelete p\nend\n'
                    + table('firewall policy', CONTROLS + '\nset ips-sensor p', '1'))
    assert policy(result).references[0].state == 'unresolved'
    assert not result.explicit_facts_complete
