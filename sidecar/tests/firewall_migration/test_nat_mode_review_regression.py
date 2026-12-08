"""Review regression: ambiguous settings never select a last-wins conclusion."""
import pytest

from ccie_sidecar.firewall_migration.fortios import parse_config
from ccie_sidecar.firewall_migration.normalize import SourceScope, NormalizationError
from ccie_sidecar.firewall_migration import nat

BLUE = SourceScope('vdom', 'blue')
SCOPE = dict(version=1, kind='scope', selected=['nat'], approved_dependencies=[],
             excluded=['network_objects', 'service_objects', 'interfaces_zones',
                       'static_routes', 'access_policies', 'identity', 'inspection'])
INFERRED = {'mode_release_applicability_unresolved', 'contradictory_mode_facts'}


def settings(fields):
    return f'config system settings\n{fields}\nend\n'


def assess(body, decisions=None):
    parsed = parse_config(f'config vdom\nedit blue\n{body}next\nend\n')
    return nat.assess_nat(parsed, selected_scope=BLUE, scope=SCOPE, decisions=decisions)


def semantics(result):
    return (result.mode.declared_mode, result.mode.constraint,
            frozenset(issue.code for issue in result.issues))


def assert_ambiguous(result):
    assert result.blocked and not result.effective_resolved
    assert result.mode.declared_mode is None
    assert result.mode.constraint is None
    assert not INFERRED.intersection(issue.code for issue in result.issues)


@pytest.mark.parametrize('other_mode', ['profile-based', 'policy-based'])
def test_repeated_tables_never_infer_even_for_identical_values(other_mode):
    first = settings('set ngfw-mode policy-based\nset central-nat disable')
    second = settings(f'set ngfw-mode {other_mode}\nset central-nat disable')
    forward, reverse = assess(first + second), assess(second + first)
    assert semantics(forward) == semantics(reverse)
    assert_ambiguous(forward)
    assert_ambiguous(reverse)
    assert [(f.field_name, f.value, f.provenance) for f in forward.mode.facts] == [
        ('ngfw-mode', 'policy-based', 'explicit'), ('central-nat', 'disable', 'explicit'),
        ('ngfw-mode', other_mode, 'explicit'), ('central-nat', 'disable', 'explicit')]
    assert [f.value for f in reverse.mode.facts] == [other_mode, 'disable', 'policy-based', 'disable']
    assert len({f.table_id for f in forward.mode.facts}) == 2


@pytest.mark.parametrize('field,first,second,other', [
    ('ngfw-mode', 'policy-based', 'profile-based', 'set central-nat disable'),
    ('ngfw-mode', 'policy-based', 'policy-based', 'set central-nat disable'),
    ('central-nat', 'enable', 'disable', 'set ngfw-mode policy-based'),
    ('central-nat', 'disable', 'disable', 'set ngfw-mode policy-based'),
])
def test_within_table_duplicate_order_cannot_select_constraints(field, first, second, other):
    forward = assess(settings(f'set {field} {first}\nset {field} {second}\n{other}'))
    reverse = assess(settings(f'set {field} {second}\nset {field} {first}\n{other}'))
    assert semantics(forward) == semantics(reverse)
    assert_ambiguous(forward)
    assert_ambiguous(reverse)
    assert [f.value for f in forward.mode.facts[:2]] == [first, second]
    assert [f.value for f in reverse.mode.facts[:2]] == [second, first]
    assert 'duplicate_mode_field' in {i.code for i in forward.issues}


@pytest.mark.parametrize('mutation', ['unset ngfw-mode', 'append ngfw-mode profile-based', 'purge'])
def test_mutation_order_never_produces_an_inferred_constraint(mutation):
    explicit = 'set ngfw-mode policy-based\nset central-nat disable'
    forward = assess(settings(explicit + '\n' + mutation))
    reverse = assess(settings(mutation + '\n' + explicit))
    assert semantics(forward) == semantics(reverse)
    assert_ambiguous(forward)
    assert_ambiguous(reverse)
    assert [f.value for f in forward.mode.facts] == ['policy-based', 'disable']


def test_duplicate_explicit_fact_plus_missing_mode_answer_does_not_infer():
    body = settings('set ngfw-mode policy-based\nset ngfw-mode policy-based')
    original = assess(body)
    target = next(t for t in original.tables if t.path == ('system', 'settings'))
    decisions = nat.NatDecisions(original.source.sha256, missing_modes=(
        nat.MissingModeDecision(target.table_id, 'central-nat', 'disable'),))
    result = assess(body, decisions)
    assert_ambiguous(result)
    assert [(f.value, f.provenance) for f in result.mode.facts] == [
        ('policy-based', 'explicit'), ('policy-based', 'explicit'), ('disable', 'operator')]


def test_conflicting_operator_answers_cannot_overwrite_each_other_or_explicit_facts():
    for fields, field_name, values in (
        ('set ngfw-mode profile-based', 'central-nat', ('enable', 'disable')),
        ('set central-nat disable', 'ngfw-mode', ('profile-based', 'policy-based')),
    ):
        body = settings(fields)
        original = assess(body)
        target = next(t for t in original.tables if t.path == ('system', 'settings'))
        for order in (values, values[::-1]):
            answers = tuple(nat.MissingModeDecision(target.table_id, field_name, value) for value in order)
            with pytest.raises(NormalizationError) as error:
                assess(body, nat.NatDecisions(original.source.sha256, missing_modes=answers))
            assert error.value.code == 'invalid_decision'
        explicit_name = 'ngfw-mode' if field_name == 'central-nat' else 'central-nat'
        explicit_value = 'policy-based' if explicit_name == 'ngfw-mode' else 'enable'
        with pytest.raises(NormalizationError) as error:
            assess(body, nat.NatDecisions(original.source.sha256, missing_modes=(
                nat.MissingModeDecision(target.table_id, explicit_name, explicit_value),)))
        assert error.value.code == 'invalid_decision'


def test_unambiguous_operator_facts_retain_constraint_and_contradiction():
    body = settings('set central-nat disable')
    original = assess(body)
    target = next(t for t in original.tables if t.path == ('system', 'settings'))
    result = assess(body, nat.NatDecisions(original.source.sha256, missing_modes=(
        nat.MissingModeDecision(target.table_id, 'ngfw-mode', 'policy-based'),)))
    assert result.mode.declared_mode is None
    assert result.mode.constraint == 'fortios_7_4_3_policy_based_implies_central'
    assert INFERRED.issubset(i.code for i in result.issues)
    assert [(f.value, f.provenance) for f in result.mode.facts] == [
        ('disable', 'explicit'), ('policy-based', 'operator')]
