"""Bounded generated output, exact hash types and table accounting regressions."""
import pytest

from ccie_sidecar.firewall_migration.fortios import parse_config
from ccie_sidecar.firewall_migration import normalize as n, networking, policies as p

BLUE = n.SourceScope('vdom', 'blue')


def scope(*active):
    features = ('network_objects', 'service_objects', 'interfaces_zones', 'static_routes',
                'access_policies', 'nat', 'identity', 'inspection')
    return dict(version=1, kind='scope', selected=list(active), approved_dependencies=[],
                excluded=[f for f in features if f not in active])


def text(body='edit 1\nnext\n', name='blue'):
    return f'config vdom\nedit {name}\nconfig firewall policy\n{body}end\nnext\nend\n'


def assess(source=None, selection=None, decisions=None):
    return p.assess_policies(parse_config(text() if source is None else source), selected_scope=BLUE,
        scope=scope('access_policies') if selection is None else selection, decisions=decisions)


def test_generated_omission_accounting_is_bounded_before_expansion(monkeypatch):
    # Baseline needs 15 virtual fields; no large source or output is allocated.
    monkeypatch.setattr(p, 'MAX_GENERATED_FIELDS', 14, raising=False)
    with pytest.raises(n.NormalizationError, match='assessment_limit'):
        assess()
    monkeypatch.setattr(p, 'MAX_GENERATED_FIELDS', 15)
    result = assess()
    assert sum(f.node is None for i in result.items for f in i.fields) == 15
    with pytest.raises(n.NormalizationError, match='assessment_limit'):
        assess(text('edit 1\nnext\nedit 2\nnext\n'))


def test_issue_output_is_bounded_at_exact_boundary(monkeypatch):
    # One table blocker + 15 omissions + one dependency blocker.
    monkeypatch.setattr(p, 'MAX_ISSUES', 16, raising=False)
    with pytest.raises(n.NormalizationError, match='assessment_limit'):
        assess()
    monkeypatch.setattr(p, 'MAX_ISSUES', 17)
    assert len(assess().issues) == 17


def test_root_mutation_issues_obey_same_budget(monkeypatch):
    monkeypatch.setattr(p, 'MAX_ISSUES', 0, raising=False)
    with pytest.raises(n.NormalizationError, match='assessment_limit'):
        assess('purge\n' + text(''))


class SpoofEqTrue:
    def __eq__(self, other):
        return True


class HashSubclass(str):
    pass


@pytest.mark.parametrize('entrypoint', ['shared', 'policy', 'network'])
@pytest.mark.parametrize('invalid_hash', [SpoofEqTrue(), HashSubclass(''), None, 17])
def test_source_hash_must_be_exact_string_before_comparison(entrypoint, invalid_hash):
    parsed = parse_config(text())
    if isinstance(invalid_hash, HashSubclass):
        invalid_hash = HashSubclass(parsed.sha256)
    with pytest.raises(n.NormalizationError) as error:
        if entrypoint == 'shared':
            n._inputs(parsed, BLUE, scope('access_policies'), n.SourceDecisions(invalid_hash))
        elif entrypoint == 'policy':
            p.assess_policies(parsed, selected_scope=BLUE, scope=scope('access_policies'),
                decisions=p.PolicyDecisions(invalid_hash))
        else:
            networking.assess_networking(parsed, selected_scope=BLUE, scope=scope('interfaces_zones'),
                decisions=networking.NetworkDecisions(invalid_hash))
    assert error.value.code == 'invalid_decision'
    assert 'SpoofEqTrue' not in str(error.value)


def test_selected_table_mutation_accounting_is_blocked_not_pending():
    result = assess(text('purge\n'))
    table = next(t for t in result.tables if t.path == ('firewall', 'policy'))
    assert [f.disposition for f in table.fields] == ['blocked']
    assert 'ambiguous_table_semantics' in {i.code for i in result.issues}
    assert result.blocked


@pytest.mark.parametrize('source,selection', [
    (text('purge\n'), scope('network_objects')),
    (text('purge\n', 'red'), scope('access_policies')),
])
def test_unselected_or_other_domain_table_accounting_is_not_changed(source, selection):
    table = next(t for t in assess(source, selection).tables if t.path == ('firewall', 'policy'))
    assert [f.disposition for f in table.fields] == ['pending']
