"""Material intent survives mutations and duplicates without effective claims."""
import pytest

from ccie_sidecar.firewall_migration.fortios import parse_config
from ccie_sidecar.firewall_migration.normalize import SourceScope
from ccie_sidecar.firewall_migration.policies import assess_policies


def assess(commands):
    source = f'config vdom\nedit blue\nconfig firewall policy\nedit 1\n{commands}\nnext\nend\nnext\nend\n'
    return assess_policies(parse_config(source), selected_scope=SourceScope('vdom', 'blue'),
        scope=dict(version=1, kind='scope', selected=['access_policies'], approved_dependencies=[],
            excluded=['network_objects', 'service_objects', 'interfaces_zones', 'static_routes',
                      'nat', 'identity', 'inspection']))


@pytest.mark.parametrize('command,field_name,category,operands', [
    ('append groups synthetic-group', 'groups', 'identity', ('synthetic-group',)),
    ('unset groups', 'groups', 'identity', ()),
    ('unselect users synthetic-user', 'users', 'identity', ('synthetic-user',)),
    ('unset nat', 'nat', 'nat', ()),
    ('append poolname synthetic-pool', 'poolname', 'nat', ('synthetic-pool',)),
    ('unselect poolname synthetic-pool', 'poolname', 'nat', ('synthetic-pool',)),
    ('unset utm-status', 'utm-status', 'inspection', ()),
    ('append ips-sensor synthetic-profile', 'ips-sensor', 'inspection', ('synthetic-profile',)),
    ('unselect ssl-ssh-profile synthetic-profile', 'ssl-ssh-profile', 'inspection', ('synthetic-profile',)),
])
def test_non_set_material_intent_remains_typed_blocked_and_private(command, field_name, category, operands):
    result = assess(command)
    codes = {issue.code for issue in result.issues}
    assert category + '_semantics_unresolved' in codes
    assert 'unselected_feature_dependency' in codes
    assert 'ambiguous_field_semantics' in codes
    assert [(i.category, i.field_name, i.operands) for i in result.resources[0].intents] == [(category, field_name, operands)]
    assert result.blocked and result.assessment_only and not result.effective_resolved
    assert result.resources[0].action is None and result.resources[0].status is None
    assert all(f.disposition == 'blocked' for f in result.items[0].fields)
    assert 'synthetic-' not in repr(result) + repr(result.resources[0]) + ''.join(map(repr, result.resources[0].intents))


@pytest.mark.parametrize('field_name,category', [('groups', 'identity'), ('poolname', 'nat'), ('ips-sensor', 'inspection')])
def test_each_duplicate_material_declaration_retains_its_typed_evidence(field_name, category):
    result = assess(f'set {field_name} synthetic-first\nset {field_name} synthetic-second')
    assert [(i.category, i.field_name, i.operands) for i in result.resources[0].intents] == [
        (category, field_name, ('synthetic-first',)), (category, field_name, ('synthetic-second',))]
    assert 'duplicate_field' in {issue.code for issue in result.issues}
    assert result.blocked and not result.effective_resolved
