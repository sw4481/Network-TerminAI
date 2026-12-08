"""Review regressions at explicit-v2 representation trust boundaries."""
import json

import pytest

from ccie_sidecar.firewall_migration import assessment as a
from ccie_sidecar.firewall_migration.fortios import parse_config
from test_assessment_v2 import build, source, v2_module, policy_text, scope, BLUE, FEATURES


@pytest.mark.parametrize('entrypoint', ['load', 'validate', 'canonical'])
@pytest.mark.parametrize('mutation', ['policy_field_normalized', 'policy_field_pending', 'scope_declaration_target'])
def test_no_source_boundary_rejects_promoted_policy_fields_and_nonentry_targets(entrypoint, mutation):
    body = build()
    policy = next(r for r in body['resources'] if r['component'] == 'policies')
    item = next(i for i in body['inventory']['items'] if i['id'] == policy['item_id'])
    if mutation == 'scope_declaration_target':
        policy['item_id'] = next(i['id'] for i in body['inventory']['items'] if i['role'] == 'scope_declaration')
    else:
        field = next(f for f in item['views'][5]['fields'] if f['name'] == 'action')
        field['disposition'] = 'normalized' if mutation == 'policy_field_normalized' else 'pending'
    module = v2_module()
    with pytest.raises(a.AssessmentError) as error:
        if entrypoint == 'load':
            module.load_assessment_v2(json.dumps(body))
        elif entrypoint == 'validate':
            module.validate_assessment_v2(body)
        else:
            module.canonical_assessment_v2_bytes(body)
    assert str(error.value) == 'Invalid source assessment.'
    assert error.value.__context__ is None


@pytest.mark.parametrize('unresolved', [False, True])
def test_assessed_policy_table_and_item_accounting_stay_blocked(unresolved):
    text = policy_text().replace('config firewall policy\n', 'config firewall policy\nset status enable\n')
    raw = text.encode() if unresolved else ('config vdom\nedit blue\n' + text + 'next\nend\n').encode()
    body = build(raw)
    module = v2_module()
    module.validate_assessment_v2(body, original_source=parse_config(raw))
    for group in ('tables', 'items'):
        record = next(r for r in body['inventory'][group] if r['feature'] == 'access_policies')
        fields = record['views'][5]['fields']
        assert fields and all(f['disposition'] == 'blocked' for f in fields)
        fields[0]['disposition'] = 'normalized'
        with pytest.raises(a.AssessmentError):
            module.validate_assessment_v2(body)
        fields[0]['disposition'] = 'blocked'


@pytest.mark.parametrize('unselected', [False, True])
def test_unselected_or_out_of_domain_policy_fields_remain_pending(unselected):
    text = policy_text().replace('config firewall policy\n', 'config firewall policy\nset status enable\n')
    raw = ('config vdom\nedit red\n' + text + 'next\nedit blue\nnext\nend\n').encode()
    module = v2_module()
    body = module.build_assessment_v2(parse_config(raw), selected_scope=BLUE,
        scope=scope([] if unselected else FEATURES))
    for group in ('tables', 'items'):
        record = next(r for r in body['inventory'][group] if r['feature'] == 'access_policies')
        assert all(f['disposition'] == 'pending' for f in record['views'][5]['fields'])
    module.validate_assessment_v2(body, original_source=parse_config(raw))


@pytest.mark.parametrize('target', ['unknown', 'table', 'statement'])
def test_malformed_resource_targets_have_owned_errors(target):
    body = build()
    policy = next(r for r in body['resources'] if r['component'] == 'policies')
    policy['item_id'] = '0' * 64 if target == 'unknown' else body['inventory'][
        'tables' if target == 'table' else 'statements'][0]['id']
    module = v2_module()
    for check in (module.validate_assessment_v2, module.canonical_assessment_v2_bytes):
        with pytest.raises(a.AssessmentError) as error:
            check(body)
        assert error.value.__context__ is None
    with pytest.raises(a.AssessmentError):
        module.load_assessment_v2(json.dumps(body))


def test_review_guards_preserve_genuine_original_source_roundtrip():
    body = build()
    module = v2_module()
    module.validate_assessment_v2(body, original_source=parse_config(source()))
    assert module.load_assessment_v2(module.canonical_assessment_v2_bytes(body),
                                     original_source=parse_config(source())) == body
