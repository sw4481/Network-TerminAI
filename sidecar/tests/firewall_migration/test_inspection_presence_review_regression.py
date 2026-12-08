"""Unsupported policy presence must not clear selected inspection assessment."""
from dataclasses import fields, is_dataclass

import pytest

from ccie_sidecar.firewall_migration import inspection as m
from ccie_sidecar.firewall_migration.fortios import Node, ParsedConfig, parse_config
from ccie_sidecar.firewall_migration.normalize import (
    FieldAccounting, InventoryItem, SourceScope, TableInventory,
)

BLUE = SourceScope('vdom', 'blue')
FEATURES = ('network_objects', 'service_objects', 'interfaces_zones', 'static_routes',
            'access_policies', 'nat', 'identity', 'inspection')
SELECTED = dict(version=1, kind='scope', selected=['inspection', 'access_policies'],
                approved_dependencies=[], excluded=[x for x in FEATURES if x not in ('inspection', 'access_policies')])
EXCLUDED = dict(SELECTED, selected=['access_policies'], excluded=[x for x in FEATURES if x != 'access_policies'])


def table(path, body):
    return f'config {path}\nedit POLICY_LABEL_CANARY\n{body}\nnext\nend\n'


def assess(path, body, *, scope=SELECTED, vdom='blue'):
    source = parse_config(f'config vdom\nedit {vdom}\n{table(path, body)}next\nend\n')
    return m.assess_inspection(source, selected_scope=BLUE, scope=scope)


def walk(value):
    yield value
    if is_dataclass(value):
        for f in fields(value):
            yield from walk(getattr(value, f.name))
    elif isinstance(value, tuple):
        for obj in value:
            yield from walk(obj)


@pytest.mark.parametrize('path', ['firewall proxy-policy', 'firewall local-in-policy'])
@pytest.mark.parametrize('body', ['', 'set action accept', 'set ips-sensor PROFILE_LABEL_CANARY'])
def test_selected_unsupported_edits_always_have_opaque_presence_blocker(path, body):
    result = assess(path, body)
    assert len(result.resources) == 1 and len(result.tables) == 1
    resource = result.resources[0]
    assert resource.kind == 'unsupported_policy' and not resource.declaration_complete
    assert not resource.facts and not resource.references
    assert not result.explicit_facts_complete
    assert any(i.code == 'unsupported_policy_inspection_semantics' for i in result.issues)
    assert any(q.code == 'unsupported_policy_inspection_semantics' and q.requires_reimport
               and not q.choices for q in result.questions)
    assert result.requirements and all(not r.resolved for r in result.requirements)
    assert result.assessment_only and not result.effective_protection_resolved and not result.target_equivalence_resolved


@pytest.mark.parametrize('path', ['firewall proxy-policy', 'firewall local-in-policy'])
@pytest.mark.parametrize('body', ['', 'set action accept'])
def test_excluded_inspection_without_observed_intent_does_not_block_unrelated_access(path, body):
    result = assess(path, body, scope=EXCLUDED)
    assert not result.resources and not result.tables and not result.issues and not result.questions
    assert not result.requirements


@pytest.mark.parametrize('path', ['firewall proxy-policy', 'firewall local-in-policy'])
def test_excluded_but_observed_inspection_still_requires_dependency_approval(path):
    result = assess(path, 'set ips-sensor PROFILE_LABEL_CANARY', scope=EXCLUDED)
    assert len(result.resources) == 1
    assert {'unsupported_policy_inspection_semantics', 'unselected_inspection_dependency'} <= {i.code for i in result.issues}
    assert not result.explicit_facts_complete
    assert result.resources[0].disposition == 'dependency_observation_only'


@pytest.mark.parametrize('path', ['firewall proxy-policy', 'firewall local-in-policy'])
@pytest.mark.parametrize('scope', [SELECTED, EXCLUDED])
def test_out_of_scope_unsupported_presence_is_not_selected_or_blocked(path, scope):
    result = assess(path, 'set ips-sensor PROFILE_LABEL_CANARY', scope=scope, vdom='red')
    assert not result.resources and not result.tables and not result.issues and not result.questions
    assert not result.requirements


@pytest.mark.parametrize('path', ['firewall proxy-policy', 'firewall local-in-policy'])
def test_opaque_unsupported_presence_retains_no_unknown_or_secret_payload(path):
    result = assess(path, '''set action accept
set FIELD_CANARY ENDPOINT_CANARY
set password PASSWORD_CANARY
set private-key KEY_CANARY
config FUTURE_TABLE_CANARY
edit CHILD_LABEL_CANARY
set certificate CERT_CANARY
next
end''')
    assert len(result.resources) == 1 and len(result.resources[0].fields) == 5
    assert result.resources[0].fields[-1].disposition == 'unsupported_subtree'
    for obj in walk(result):
        assert not isinstance(obj, (ParsedConfig, Node, InventoryItem, TableInventory, FieldAccounting, bytes, dict, list))
        assert 'CANARY' not in repr(obj)


@pytest.mark.parametrize('path', ['firewall proxy-policy', 'firewall local-in-policy'])
@pytest.mark.parametrize('budget', ['MAX_GENERATED', 'MAX_ACCOUNTING', 'MAX_OUTPUT_RECORDS'])
def test_selected_unsupported_presence_is_bounded(path, budget, monkeypatch):
    monkeypatch.setattr(m, budget, 0)
    with pytest.raises(m.InspectionError, match='assessment_limit'):
        assess(path, 'set action accept')
