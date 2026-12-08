"""Independent review regressions: synthetic source only, no target authority."""
from dataclasses import fields, is_dataclass

import pytest

from ccie_sidecar.firewall_migration import identity as m
from ccie_sidecar.firewall_migration.fortios import Node, ParsedConfig, parse_config
from ccie_sidecar.firewall_migration.normalize import (
    FieldAccounting, InventoryItem, SourceScope, TableInventory,
)

BLUE = SourceScope('vdom', 'blue')
RED = SourceScope('vdom', 'red')
SCOPE = dict(version=1, kind='scope', selected=['identity', 'access_policies'],
             excluded=['network_objects', 'service_objects', 'interfaces_zones',
                       'static_routes', 'nat', 'inspection'], approved_dependencies=[])
LDAP = '''config user ldap
edit directory
set server 192.0.2.1
set cnid cn
set dn dc=example
set type regular
set group-member-check group-object
next
end
'''
GROUP = '''config user group
edit staff
set group-type firewall
set member directory
next
end
'''
POLICY = '''config firewall policy
edit 1
set groups staff
next
end
'''


def wrapped(body, name='blue'):
    return f'config vdom\nedit {name}\n{body}next\nend\n'


def assess(source, decisions=None):
    return m.assess_identity(source, selected_scope=BLUE, scope=SCOPE, decisions=decisions)


def walk(value):
    todo = [value]
    while todo:
        value = todo.pop()
        yield value
        if is_dataclass(value):
            todo.extend(getattr(value, f.name) for f in fields(value))
        elif type(value) in (tuple, list):
            todo.extend(value)
        elif type(value) is dict:
            todo.extend(value.keys())
            todo.extend(value.values())


def test_mismatched_unscoped_binding_cannot_erase_identity_source():
    source = parse_config(LDAP + GROUP + POLICY)
    with pytest.raises(m.IdentityError, match='invalid_decision'):
        assess(source, m.IdentityDecisions(source.sha256, unscoped_binding=RED))


@pytest.mark.parametrize('path', ['proxy-policy', 'local-in-policy'])
def test_recognized_unsupported_access_policy_keeps_identity_accounting(path):
    source = parse_config(wrapped(f'config firewall {path}\nedit 1\nset groups staff\nnext\nend\n'))
    result = assess(source)
    assert result.source_mapping_blocked
    policy = result.resources[0]
    assert policy.kind == 'unsupported_policy'
    assert not policy.declaration_complete
    assert any(f.name == 'groups' for f in policy.fields)
    assert result.requirements and all(r.policy_id == policy.item_id for r in result.requirements)
    assert 'unsupported_policy_kind' in {i.code for i in result.issues}
    assert not policy.references  # unsupported grammar is not interpreted
    assert result.assessment_only and not result.effective_resolved and not result.target_binding_resolved


@pytest.mark.parametrize('answer_kind', ['missing', 'relationship', 'directory'])
def test_mismatched_binding_with_answers_is_rejected_by_owned_error(answer_kind):
    source = parse_config(LDAP + GROUP + POLICY)
    kwargs = {
        'missing': dict(missing_values=(m.MissingValueDecision('PRIVATE_ID', 'PRIVATE_FIELD', 'PRIVATE_VALUE'),)),
        'relationship': dict(relationships=(m.RelationshipDecision('PRIVATE_QUESTION', 'PRIVATE_CANDIDATE'),)),
        'directory': dict(directory_attestations=(m.DirectoryAttestation('PRIVATE_ID', 'active_directory'),)),
    }[answer_kind]
    with pytest.raises(m.IdentityError) as caught:
        assess(source, m.IdentityDecisions(source.sha256, unscoped_binding=RED, **kwargs))
    assert caught.value.args == ('Invalid identity assessment (invalid_decision).',)
    assert caught.value.__context__ is None and caught.value.__cause__ is None
    assert 'PRIVATE_' not in repr(caught.value)


def test_matching_binding_remains_explicit_and_useful():
    source = parse_config(LDAP + GROUP + POLICY)
    result = assess(source, m.IdentityDecisions(source.sha256, unscoped_binding=BLUE))
    assert not result.source_mapping_blocked
    assert all(r.source_scope.kind == 'unresolved' and r.effective_scope == BLUE for r in result.resources)
    assert result.requirements


def test_explicit_other_scope_unsupported_policy_is_not_a_false_positive():
    foreign = 'config firewall proxy-policy\nedit 9\nset groups staff\nnext\nend\n'
    source = parse_config(wrapped(LDAP + GROUP + POLICY) + wrapped(foreign, 'red'))
    result = assess(source)
    assert not result.source_mapping_blocked
    assert all(r.effective_scope == BLUE for r in result.resources)
    assert not any(r.kind == 'unsupported_policy' for r in result.resources)
    assert len({r.policy_id for r in result.requirements}) == 1


@pytest.mark.parametrize('selector', ['groups', 'users', 'fsso-groups', 'fsso-agent-for-ntlm'])
def test_unsupported_policy_selectors_are_opaque_without_ast_or_operand_leaks(selector):
    canaries = ('PRIVATE_POLICY_NAME', 'PRIVATE_KNOWN_OPERAND', 'PRIVATE_UNKNOWN_FIELD',
                'PRIVATE_UNKNOWN_OPERAND', 'PRIVATE_BIND_NAME', 'PRIVATE_ENC_VALUE', 'PRIVATE_KEY_VALUE')
    body = f'''config firewall proxy-policy
edit PRIVATE_POLICY_NAME
set {selector} PRIVATE_KNOWN_OPERAND
set PRIVATE_UNKNOWN_FIELD PRIVATE_UNKNOWN_OPERAND
set username PRIVATE_BIND_NAME
set password ENC PRIVATE_ENC_VALUE
set private-key PRIVATE_KEY_VALUE
next
end
'''
    result = assess(parse_config(wrapped(body)))
    assert result.source_mapping_blocked and result.requirements
    assert not result.resources[0].references
    for value in walk(result):
        assert not isinstance(value, (Node, ParsedConfig, InventoryItem, TableInventory, FieldAccounting, bytes))
        if isinstance(value, str):
            assert not any(c in value for c in canaries)
    assert not any(c in repr(result) for c in canaries)


def test_unsupported_policy_cannot_be_repaired_with_freeform_input_answers():
    source = parse_config(wrapped('config firewall proxy-policy\nedit 1\nset groups staff\nnext\nend\n'))
    first = assess(source)
    policy = first.resources[0]
    for kwargs in (
        dict(missing_values=(m.MissingValueDecision(policy.item_id, 'groups', 'PRIVATE_OVERRIDE'),)),
        dict(relationships=(m.RelationshipDecision(policy.item_id + ':q:groups', 'PRIVATE_OVERRIDE'),)),
        dict(directory_attestations=(m.DirectoryAttestation(policy.item_id, 'active_directory'),)),
    ):
        with pytest.raises(m.IdentityError, match='invalid_decision'):
            assess(source, m.IdentityDecisions(source.sha256, **kwargs))


def test_recognized_unsupported_policy_reference_operands_are_still_budgeted(monkeypatch):
    source = parse_config(wrapped('config firewall proxy-policy\nedit 1\nset groups staff\nnext\nend\n'))
    monkeypatch.setattr(m, 'MAX_REFERENCES', 0)
    with pytest.raises(m.IdentityError, match='reference_limit'):
        assess(source)


def test_unsupported_policy_issues_and_requirements_remain_bounded(monkeypatch):
    source = parse_config(wrapped('config firewall proxy-policy\nedit 1\nset groups staff\nnext\nend\n'))
    monkeypatch.setattr(m, 'MAX_ISSUES', 1)
    with pytest.raises(m.IdentityError, match='issue_limit'):
        assess(source)


def test_global_ldap_is_not_used_to_explain_blue_unsupported_policy():
    source = parse_config('config global\n' + LDAP + 'end\n' + wrapped(
        'config firewall proxy-policy\nedit 1\nset groups directory\nnext\nend\n'))
    result = assess(source)
    assert result.source_mapping_blocked
    assert len(result.resources) == 1 and result.resources[0].kind == 'unsupported_policy'
    assert not result.resources[0].references and result.requirements
