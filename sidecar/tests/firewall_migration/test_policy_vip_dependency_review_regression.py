"""Review regression: a located VIP is not a network-object dependency."""
import copy

import pytest

from ccie_sidecar.firewall_migration import assessment_v2 as v2, policies
from ccie_sidecar.firewall_migration.fortios import parse_config
from ccie_sidecar.firewall_migration.normalize import SourceScope

FEATURES = ('network_objects', 'service_objects', 'interfaces_zones', 'static_routes',
            'access_policies', 'nat', 'identity', 'inspection')
BLUE = SourceScope('vdom', 'blue')


def scope(*active):
    return dict(version=1, kind='scope', selected=list(active), approved_dependencies=[],
                excluded=[f for f in FEATURES if f not in active])


def source(*paths):
    declarations = ''.join(f'config firewall {path}\nedit PRIVATE-DESTINATION\n'
                           'set mystery PRIVATE-OPERAND\nnext\nend\n' for path in paths)
    return ('config vdom\nedit blue\n' + declarations +
            'config firewall policy\nedit 1\nset dstaddr PRIVATE-DESTINATION\n'
            'set schedule PRIVATE-SCHEDULE\nnext\nend\nnext\nend\n')


def assess(text, selection):
    return policies.assess_policies(parse_config(text), selected_scope=BLUE, scope=selection)


def build(text, selection):
    return v2.build_assessment_v2(parse_config(text), selected_scope=BLUE, scope=selection)


def test_vip_only_nat_selected_network_excluded_has_no_unselected_dependency():
    text = source('vip')
    selection = scope('access_policies', 'nat')
    result = assess(text, selection)
    assert result.resources[0].references[0].state == 'located'
    codes = [i.code for i in result.issues]
    assert 'nat_semantics_unresolved' in codes
    assert 'unselected_feature_dependency' not in codes
    body = build(text, selection)
    assert body['scope'] == selection
    assert set(body['blocked_features']) == {'access_policies', 'nat'}
    assert v2.load_assessment_v2(v2.canonical_assessment_v2_bytes(body), original_source=parse_config(text)) == body


@pytest.mark.parametrize('paths,active,expected', [
    (('vip',), ('network_objects',), 1),
    (('address',), ('nat',), 1),
    (('addrgrp',), ('nat',), 1),
    (('address',), ('network_objects',), 0),
    (('address', 'vip'), ('nat',), 1),
    (('address', 'vip'), ('network_objects',), 1),
    (('address', 'vip'), (), 2),
    (('address', 'vip'), ('nat', 'network_objects'), 0),
    ((), ('nat',), 1),
])
def test_located_namespaces_determine_dependencies_and_missing_does_not_infer_vip(paths, active, expected):
    text = source(*paths)
    selection = scope('access_policies', *active)
    result = assess(text, selection)
    codes = [i.code for i in result.issues]
    assert codes.count('unselected_feature_dependency') == expected
    assert ('nat_semantics_unresolved' in codes) == ('vip' in paths)
    reference = result.resources[0].references[0]
    assert reference.state == ('missing' if not paths else 'located' if len(paths) == 1 else 'ambiguous')
    assert result.blocked and not result.effective_resolved
    body = build(text, selection)
    assert body['scope'] == selection
    assert set(body['blocked_features']) <= set(selection['selected'])
    encoded = v2.canonical_assessment_v2_bytes(body)
    assert v2.load_assessment_v2(encoded, original_source=parse_config(text)) == body
    assert b'PRIVATE-OPERAND' not in encoded
    if not ({'address', 'addrgrp'} & set(paths)) or 'network_objects' not in active:
        assert b'PRIVATE-DESTINATION' not in encoded
    if expected:
        forged = copy.deepcopy(body)
        forged['issues'] = [q for q in forged['issues'] if q['code'] != 'unselected_feature_dependency']
        component = next(c for c in forged['components'] if c['name'] == 'policies')
        component['issue_ids'] = [q['id'] for q in forged['issues'] if q['component'] == 'policies']
        with pytest.raises(v2.AssessmentError):
            v2.canonical_assessment_v2_bytes(forged)
        with pytest.raises(v2.AssessmentError):
            v2.validate_assessment_v2(forged, original_source=parse_config(text))
