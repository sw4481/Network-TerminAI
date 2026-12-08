"""Handwritten synthetic declarations, not directory/enforcement certification."""
from dataclasses import fields, is_dataclass
import pytest
from ccie_sidecar.firewall_migration import identity as m
from ccie_sidecar.firewall_migration.fortios import parse_config, Node, ParsedConfig
from ccie_sidecar.firewall_migration.normalize import SourceScope, InventoryItem, TableInventory, FieldAccounting

BLUE = SourceScope('vdom', 'blue')
FEATURES = ('network_objects', 'service_objects', 'interfaces_zones', 'static_routes',
            'access_policies', 'nat', 'identity', 'inspection')
SCOPE = dict(version=1, kind='scope', selected=['identity', 'access_policies'],
             approved_dependencies=[], excluded=[x for x in FEATURES if x not in ('identity', 'access_policies')])


def table(path, body, name='x'):
    return f'config {path}\nedit "{name}"\n{body}\nnext\nend\n'


def parsed(body):
    return parse_config(f'config vdom\nedit blue\n{body}next\nend\n')


def assess(body, decisions=None):
    return m.assess_identity(parsed(body), selected_scope=BLUE, scope=SCOPE, decisions=decisions)


LDAP = table('user ldap', 'set server 192.0.2.30\nset type regular\nset group-member-check group-object\nset cnid sAMAccountName\nset dn "DC=example,DC=test"', 'directory')
GROUP = table('user group', 'set group-type firewall\nset member directory', 'staff')
POLICY = table('firewall policy', 'set groups staff', '1')


def test_complete_literals_are_useful_but_not_target_or_enforcement_resolution():
    result = assess(LDAP + GROUP + POLICY)
    group = next(r for r in result.resources if r.kind == 'group')
    assert group.declaration_complete
    assert group.references[0].state == 'located'
    assert not result.source_mapping_blocked
    assert result.assessment_only and not result.effective_resolved and not result.target_binding_resolved
    assert result.requirements and all(r.policy_id for r in result.requirements)


def test_fsso_groups_original_ast_gap_and_separate_collector_relationships():
    body = (LDAP + table('user fsso', 'set server 192.0.2.10\nset ldap-server directory\nset user-info-server directory', 'collector')
            + table('user adgrp', 'set server-name collector\nset connector-source literal-connector\nset id 42', 'AD-staff')
            + table('firewall policy', 'set fsso-groups AD-staff', '7'))
    result = assess(body)
    policy = next(r for r in result.resources if r.kind == 'ipv4_policy')
    collector = next(r for r in result.resources if r.kind == 'fsso')
    assert policy.references[0].role == 'policy_fsso_group'
    assert policy.references[0].state == 'located'
    assert {r.role for r in collector.references} == {'collector_ldap_lookup', 'collector_user_info'}
    assert collector.user_ip_acquisition == 'configured_unverified'
    assert collector.enforcement == 'not_established'
    assert not result.source_mapping_blocked


def walk(value):
    """Inspect the ENTIRE returned graph, not a sanitized serialization."""
    todo = [value]
    while todo:
        obj = todo.pop()
        yield obj
        if is_dataclass(obj):
            todo.extend(getattr(obj, f.name) for f in fields(obj))
        elif isinstance(obj, (tuple, list)):
            todo.extend(obj)
        elif isinstance(obj, dict):
            todo.extend(obj.keys())
            todo.extend(obj.values())


def test_owned_graph_omits_secrets_unknown_names_and_all_unknown_operands():
    canaries = ('ENDPOINT_CANARY', 'BIND_CANARY', 'ENC_CANARY', 'PRIVATEKEY_CANARY',
                'UNKNOWN_FIELD_CANARY', 'UNKNOWN_OPERAND_CANARY', 'BAD_ENUM_CANARY')
    body = table('user ldap', '''set server ENDPOINT_CANARY
set username BIND_CANARY
set password ENC ENC_CANARY
set private-key PRIVATEKEY_CANARY
set UNKNOWN_FIELD_CANARY UNKNOWN_OPERAND_CANARY
set type BAD_ENUM_CANARY
set group-member-check group-object''', 'directory')
    result = assess(body)
    for obj in walk(result):
        assert not isinstance(obj, (Node, ParsedConfig, InventoryItem, TableInventory, FieldAccounting, bytes))
        if isinstance(obj, str):
            assert not any(c in obj for c in canaries)
    assert not any(c in repr(result) for c in canaries)
    assert result.source_mapping_blocked


def test_directory_attestation_is_operator_not_verification_and_dn_is_opaque():
    body = LDAP + GROUP + POLICY
    original = assess(body)
    ldap = next(r for r in original.resources if r.kind == 'ldap')
    assert ldap.directory_product == 'unknown'
    result = assess(body, m.IdentityDecisions(parsed(body).sha256,
        directory_attestations=(m.DirectoryAttestation(ldap.item_id, 'active_directory'),)))
    ldap = next(r for r in result.resources if r.kind == 'ldap')
    assert (ldap.directory_product, ldap.directory_provenance) == ('active_directory', 'OPERATOR')
    assert ldap.enforcement == 'not_established'
    assert ldap.search_authentication == 'configured_unverified'
    assert not result.target_binding_resolved


@pytest.mark.parametrize('member,extra,code', [
    ('staff', '', 'identity_reference_missing'),  # user groups are NOT recursive unions
    ('DIRECTORY', '', 'identity_reference_missing'),  # exact case only
    ('directory', table('user radius', 'set server 192.0.2.40', 'directory'), 'identity_reference_ambiguous'),
    ('alice', table('user local', 'set type password', 'alice'), 'unsupported_heterogeneous_identity_path'),
])
def test_heterogeneous_membership_no_recursive_union_or_ip_fallback(member, extra, code):
    result = assess(LDAP + table('user group', f'set group-type firewall\nset member {member}', 'staff') + extra + POLICY)
    assert code in {i.code for i in result.issues}
    assert result.source_mapping_blocked


def test_nested_match_structure_is_not_nested_directory_result():
    match = 'config match\nedit 1\nset server-name directory\nset group-name "CN=Team,OU=Odd\\,Name,DC=example,DC=test"\nnext\nend'
    result = assess(LDAP + table('user group', 'set group-type firewall\n' + match, 'staff') + POLICY)
    group = next(r for r in result.resources if r.kind == 'group')
    nested = next(r for r in result.resources if r.kind == 'group_match')
    assert group.references[0].role == 'match_structure'
    assert group.references[0].candidate_ids == (nested.item_id,)
    assert next(r for r in nested.references if r.role == 'opaque_directory_group').state == 'directory_unverified'
    assert nested.directory_membership == 'configured_unverified'
    assert nested.enforcement == 'not_established'


def test_wholly_absent_values_can_be_answered_with_frozen_provenance():
    body = table('user group', 'set member directory', 'staff') + LDAP
    first = assess(body)
    group = next(r for r in first.resources if r.kind == 'group')
    result = assess(body, m.IdentityDecisions(parsed(body).sha256,
        missing_values=(m.MissingValueDecision(group.item_id, 'group-type', 'firewall'),)))
    group = next(r for r in result.resources if r.kind == 'group')
    assert group.declaration_complete
    assert any(f.provenance == 'OPERATOR' for f in group.facts)
    assert not result.source_mapping_blocked


@pytest.mark.parametrize('declaration', ['set group-type firewall', 'unset group-type',
    'set group-type firewall\nset group-type firewall', 'set group-type rsso'])
def test_no_explicit_mutated_duplicate_or_unsupported_override(declaration):
    body = table('user group', declaration + '\nset member directory', 'staff') + LDAP
    group = next(r for r in assess(body).resources if r.kind == 'group')
    with pytest.raises(m.IdentityError, match='invalid_decision'):
        assess(body, m.IdentityDecisions(parsed(body).sha256,
            missing_values=(m.MissingValueDecision(group.item_id, 'group-type', 'firewall'),)))


def test_stale_wrong_kind_unknown_duplicate_and_nonexistent_answers_rejected():
    body = LDAP + GROUP
    ldap = next(r for r in assess(body).resources if r.kind == 'ldap')
    group = next(r for r in assess(body).resources if r.kind == 'group')
    for decisions in (
        m.IdentityDecisions('0' * 64),
        m.IdentityDecisions(parsed(body).sha256, directory_attestations=(m.DirectoryAttestation(group.item_id, 'active_directory'),)),
        m.IdentityDecisions(parsed(body).sha256, directory_attestations=(m.DirectoryAttestation('unknown', 'active_directory'),)),
        m.IdentityDecisions(parsed(body).sha256, directory_attestations=(m.DirectoryAttestation(ldap.item_id, 'unknown'),) * 2),
        m.IdentityDecisions(parsed(body).sha256, relationships=(m.RelationshipDecision('nonexistent', ldap.item_id),)),
    ):
        with pytest.raises(m.IdentityError) as caught:
            assess(body, decisions)
        assert 'directory' not in str(caught.value)


def test_relationship_questions_do_not_authorize_retargeting_or_duplicates():
    body = GROUP + LDAP + table('user radius', 'set server ignored', 'directory')
    first = assess(body)
    q = next(q for q in first.questions if q.code == 'relationship_requires_reimport')
    assert q.requires_reimport
    for candidate in (q.candidate_ids[0], 'invented'):
        with pytest.raises(m.IdentityError):
            assess(body, m.IdentityDecisions(parsed(body).sha256,
                relationships=(m.RelationshipDecision(q.question_id, candidate),)))


def test_exact_scope_no_global_root_fallback_and_unscoped_binding_only_explicit():
    body = 'config global\n' + LDAP + 'end\n' + 'config vdom\nedit blue\n' + GROUP + 'next\nend\n'
    result = m.assess_identity(parse_config(body), selected_scope=BLUE, scope=SCOPE)
    assert result.resources[0].references[0].state == 'missing'
    root = parse_config(LDAP + GROUP)
    unresolved = m.assess_identity(root, selected_scope=BLUE, scope=SCOPE)
    assert unresolved.source_mapping_blocked
    bound = m.assess_identity(root, selected_scope=BLUE, scope=SCOPE,
        decisions=m.IdentityDecisions(root.sha256, unscoped_binding=BLUE))
    assert not bound.source_mapping_blocked
    assert all(r.source_scope.kind == 'unresolved' and r.effective_scope == BLUE for r in bound.resources)


@pytest.mark.parametrize('body,code', [
    (table('user group', 'set group-type guest\nset member alice'), 'unsupported_group_identity_mode'),
    (table('firewall policy', 'set users alice'), 'unsupported_individual_or_ntlm_path'),
    (table('firewall policy', 'set rsso enable'), 'unsupported_policy_identity_selector'),
    (table('firewall policy6', 'set groups staff'), 'unverified_policy6_identity_applicability'),
    (table('user ldap', 'set type regular\nappend group-member-check group-object'), 'identity_field_mutation'),
    (table('user ldap', 'set type regular\nset type simple'), 'duplicate_identity_field'),
])
def test_unsupported_and_mutated_source_stays_visible(body, code):
    result = assess(body)
    assert code in {i.code for i in result.issues}
    assert result.source_mapping_blocked
    assert not result.resources[0].declaration_complete


def test_small_budget_guards_before_output_allocation(monkeypatch):
    monkeypatch.setattr(m, 'MAX_REFERENCES', 1)
    with pytest.raises(m.IdentityError, match='reference_limit'):
        assess(LDAP + GROUP)  # one operand + one candidate edge


def test_combined_question_issue_virtual_and_decision_caps(monkeypatch):
    monkeypatch.setattr(m, 'MAX_ISSUES', 1)
    with pytest.raises(m.IdentityError, match='issue_limit'):
        assess(table('user group', ''))
    monkeypatch.setattr(m, 'MAX_ISSUES', 100_000)
    monkeypatch.setattr(m, 'MAX_DECISIONS', 0)
    root = parse_config(LDAP)
    with pytest.raises(m.IdentityError, match='decision_limit'):
        m.assess_identity(root, selected_scope=BLUE, scope=SCOPE,
            decisions=m.IdentityDecisions(root.sha256, unscoped_binding=BLUE))


def test_known_credentials_are_omitted_without_blocking_otherwise_complete_declaration():
    body = LDAP.replace('set type regular', 'set username BIND_SECRET\nset password ENC PASSWORD_SECRET\nset type regular')
    result = assess(body + GROUP)
    assert not result.source_mapping_blocked
    assert next(r for r in result.resources if r.kind == 'ldap').declaration_complete
    assert not any(isinstance(v, str) and ('BIND_SECRET' in v or 'PASSWORD_SECRET' in v) for v in walk(result))


def test_empty_required_ldap_presence_and_incomplete_nested_match_are_not_complete():
    result = assess(LDAP.replace('set server 192.0.2.30', 'set server'))
    assert result.source_mapping_blocked
    assert not result.resources[0].declaration_complete
    result = assess(LDAP + table('user group', 'set group-type firewall\nconfig match\nedit 1\nset server-name directory\nnext\nend', 'staff'))
    assert result.source_mapping_blocked
    assert not next(r for r in result.resources if r.kind == 'group').declaration_complete


def test_safe_table_accounting_retains_no_unknown_spelling_or_operand():
    body = 'config user ldap\nset UNKNOWN_TABLE_FIELD UNKNOWN_TABLE_VALUE\nend\n'
    result = assess(body)
    assert result.tables[0].fields[0].name is None
    assert result.tables[0].fields[0].disposition == 'omitted_unknown'
    assert not any(isinstance(v, str) and 'UNKNOWN_TABLE_' in v for v in walk(result))


def test_same_match_edit_keys_in_distinct_groups_do_not_collide():
    match = 'config match\nedit 1\nset server-name directory\nset group-name "CN=One,DC=example"\nnext\nend'
    body = LDAP + 'config user group\n' + ''.join(f'edit {name}\nset group-type firewall\n{match}\nnext\n' for name in ('g1', 'g2')) + 'end\n'
    result = assess(body)
    assert not result.source_mapping_blocked
    assert all(r.declaration_complete for r in result.resources)


def test_unsupported_enum_cannot_be_completed_by_missing_value_answer():
    body = table('user ldap', 'set server 192.0.2.30\nset cnid cn\nset dn dc=example\nset type UNSUPPORTED', 'directory')
    ldap = assess(body).resources[0]
    with pytest.raises(m.IdentityError, match='invalid_decision'):
        assess(body, m.IdentityDecisions(parsed(body).sha256,
            missing_values=(m.MissingValueDecision(ldap.item_id, 'group-member-check', 'group-object'),)))


@pytest.mark.parametrize('field', ['server-name', 'group-name'])
def test_match_scalar_fields_do_not_accept_multiple_operands(field):
    match = 'config match\nedit 1\nset server-name directory\nset group-name "CN=One"\nnext\nend'
    match = match.replace('set ' + field, 'set ' + field + ' EXTRA')
    result = assess(LDAP + table('user group', 'set group-type firewall\n' + match))
    assert result.source_mapping_blocked


def test_policy_nested_identity_selector_still_creates_destination_requirements():
    result = assess(table('firewall policy', 'config identity-based-policy\nedit 1\nset groups staff\nnext\nend'))
    assert result.source_mapping_blocked
    policy = next(r for r in result.resources if r.kind == 'ipv4_policy')
    assert any(req.policy_id == policy.item_id for req in result.requirements)


def test_existing_adgrp_can_answer_only_emitted_missing_fsso_relationship():
    body = (table('user fsso', 'set server 192.0.2.10', 'collector')
            + table('user adgrp', 'set connector-source source-label', 'AD-staff'))
    first = assess(body)
    q = next(q for q in first.questions if q.code == 'missing_identity_relationship')
    collector = next(r for r in first.resources if r.kind == 'fsso')
    assert q.candidate_ids == (collector.item_id,) and not q.requires_reimport
    result = assess(body, m.IdentityDecisions(parsed(body).sha256,
        relationships=(m.RelationshipDecision(q.question_id, collector.item_id),)))
    adgrp = next(r for r in result.resources if r.kind == 'adgrp')
    assert adgrp.declaration_complete
    assert adgrp.references[0].candidate_ids == (collector.item_id,)
    assert adgrp.references[0].provenance == 'OPERATOR'
    assert not result.source_mapping_blocked
    assert not result.target_binding_resolved


def test_missing_relationship_cannot_choose_wrong_kind_scope_or_duplicate_facts():
    body = (LDAP + table('user fsso', 'set server 192.0.2.10', 'collector')
            + table('user adgrp', 'set connector-source source-label', 'AD-staff'))
    first = assess(body)
    q = next(q for q in first.questions if q.code == 'missing_identity_relationship')
    ldap = next(r for r in first.resources if r.kind == 'ldap')
    with pytest.raises(m.IdentityError):
        assess(body, m.IdentityDecisions(parsed(body).sha256,
            relationships=(m.RelationshipDecision(q.question_id, ldap.item_id),)))
    duplicated = body.replace('set server 192.0.2.10', 'set server 192.0.2.10\nset server 192.0.2.11')
    result = assess(duplicated)
    q = next(q for q in result.questions if q.code == 'missing_identity_relationship')
    assert not q.candidate_ids and q.requires_reimport


def test_virtual_field_budget_and_combined_inventory_accounting(monkeypatch):
    body = table('user group', 'set member directory', 'staff') + LDAP
    first = assess(body)
    group = next(r for r in first.resources if r.kind == 'group')
    decisions = m.IdentityDecisions(parsed(body).sha256,
        missing_values=(m.MissingValueDecision(group.item_id, 'group-type', 'firewall'),))
    monkeypatch.setattr(m, 'MAX_GENERATED_FIELDS', 0)
    with pytest.raises(m.IdentityError, match='accounting_limit'):
        assess(body, decisions)
    monkeypatch.setattr(m, 'MAX_GENERATED_FIELDS', 100_000)
    # One foreign field still consumes shared inventory accounting.
    body += table('firewall address', 'set subnet 192.0.2.1 255.255.255.255')
    monkeypatch.setattr(m, 'MAX_ACCOUNTING', 6)  # 1 group + 5 LDAP + 1 unrelated = 7
    with pytest.raises(m.IdentityError, match='accounting_limit'):
        assess(body)


def test_missing_enum_answer_does_not_repair_unsupported_local_member_path():
    body = table('user local', 'set type password', 'alice') + table('user group', 'set member alice', 'staff')
    group = next(r for r in assess(body).resources if r.kind == 'group')
    with pytest.raises(m.IdentityError, match='invalid_decision'):
        assess(body, m.IdentityDecisions(parsed(body).sha256,
            missing_values=(m.MissingValueDecision(group.item_id, 'group-type', 'firewall'),)))


def test_reference_grammar_does_not_invent_nested_search_type_or_fsso_transport_fields():
    result = assess(LDAP.replace('set type regular', 'set type regular\nset search-type nested'))
    assert result.source_mapping_blocked
    assert not any(isinstance(v, str) and v == 'nested' for v in walk(result))
    result = assess(table('user fsso', 'set server 192.0.2.10\nset poll enable\nset transport tcp'))
    assert result.source_mapping_blocked
    assert not any(f.name in ('poll', 'transport') for r in result.resources for f in r.fields)


def test_documented_ldap_poll_and_ssl_are_literal_configuration_not_live_maps():
    result = assess(table('user fsso', 'set server 192.0.2.10\nset ldap-poll enable\nset ssl enable\nset ssl-server-host-ip-check enable'))
    assert not result.source_mapping_blocked
    collector = result.resources[0]
    assert collector.user_ip_acquisition == 'configured_unverified'
    assert collector.enforcement == 'not_established'


def test_duplicate_names_remain_multiple_candidates_not_last_wins():
    body = ('config user ldap\nedit directory\nset server 192.0.2.1\nset cnid cn\nset dn dc=one\nset type regular\nset group-member-check group-object\nnext\n'
            'edit directory\nset server 192.0.2.2\nset cnid cn\nset dn dc=two\nset type anonymous\nset group-member-check user-attr\nnext\nend\n') + GROUP
    result = assess(body)
    group = next(r for r in result.resources if r.kind == 'group')
    assert group.references[0].state == 'ambiguous'
    assert len(group.references[0].candidate_ids) == 2
    assert result.source_mapping_blocked


def test_directory_attestation_cannot_target_another_vdom():
    source = parse_config('config vdom\nedit blue\n' + LDAP + 'next\nedit red\n' + LDAP + 'next\nend\n')
    red = m.assess_identity(source, selected_scope=SourceScope('vdom', 'red'), scope=SCOPE)
    with pytest.raises(m.IdentityError, match='invalid_decision'):
        m.assess_identity(source, selected_scope=BLUE, scope=SCOPE,
            decisions=m.IdentityDecisions(source.sha256,
                directory_attestations=(m.DirectoryAttestation(red.resources[0].item_id, 'active_directory'),)))


def test_absent_ldap_methods_only_receive_bounded_operator_values():
    body = table('user ldap', 'set server 192.0.2.10\nset cnid cn\nset dn dc=example')
    first = assess(body)
    assert {q.field_name for q in first.questions} == {'type', 'group-member-check'}
    ldap = first.resources[0]
    result = assess(body, m.IdentityDecisions(parsed(body).sha256, missing_values=(
        m.MissingValueDecision(ldap.item_id, 'type', 'regular'),
        m.MissingValueDecision(ldap.item_id, 'group-member-check', 'group-object'))))
    assert result.resources[0].declaration_complete
    assert all(f.provenance == 'OPERATOR' for f in result.resources[0].facts)
    assert result.resources[0].directory_product == 'unknown'


@pytest.mark.parametrize('decisions', [
    {'source_sha256': 'unused'},
    m.IdentityDecisions('unused', missing_values=[]),
    m.IdentityDecisions('unused', relationships=[]),
    m.IdentityDecisions('unused', directory_attestations=[]),
])
def test_decisions_require_exact_frozen_types_and_tuples(decisions):
    with pytest.raises(m.IdentityError):
        assess(LDAP, decisions)


def test_absent_policy_selectors_are_not_freeform_answers():
    body = table('firewall policy', 'set action accept')
    first = assess(body)
    assert not first.questions and not first.requirements
    policy = first.resources[0]
    with pytest.raises(m.IdentityError):
        assess(body, m.IdentityDecisions(parsed(body).sha256, missing_values=(
            m.MissingValueDecision(policy.item_id, 'groups', 'staff'),)))


def test_mutated_context_and_missing_source_canaries_use_owned_errors():
    body = 'rename PRIVATE_ERROR_CANARY to OTHER_PRIVATE_CANARY\n' + LDAP + GROUP
    result = assess(body)
    assert result.source_mapping_blocked
    assert not any(isinstance(v, str) and 'PRIVATE_' in v for v in walk(result))
    bad = m.IdentityDecisions(parsed(body).sha256,
        missing_values=(m.MissingValueDecision('PRIVATE_ERROR_CANARY', 'PRIVATE_FIELD_CANARY', 'PRIVATE_VALUE_CANARY'),))
    with pytest.raises(m.IdentityError) as caught:
        assess(body, bad)
    assert caught.value.args == ('Invalid identity assessment (invalid_decision).',)
    assert caught.value.__cause__ is None and caught.value.__context__ is None


def test_empty_match_structure_does_not_satisfy_group_relationship():
    result = assess(table('user group', 'set group-type firewall\nconfig match\nend'))
    assert result.source_mapping_blocked
    assert not result.resources[0].declaration_complete
    assert any(i.code == 'missing_group_relationship' for i in result.issues)


def test_empty_collector_endpoint_is_not_an_answer_candidate():
    result = assess(table('user fsso', 'set server', 'collector')
                    + table('user adgrp', 'set connector-source source-label', 'group'))
    collector = next(r for r in result.resources if r.kind == 'fsso')
    question = next(q for q in result.questions if q.code == 'missing_identity_relationship')
    assert not collector.declaration_complete
    assert not question.candidate_ids and question.requires_reimport


def test_long_group_chain_is_iterative_not_expanded():
    body = ''.join(table('user group', f'set group-type firewall\nset member g{i+1}', f'g{i}') for i in range(1500))
    result = assess(body)
    assert len(result.resources) == 1500
    assert all(r.references[0].state == 'missing' for r in result.resources)
