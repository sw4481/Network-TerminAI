"""Synthetic interface placement is distinct from its assigned VDOM."""
from copy import deepcopy
import hashlib
import json

import pytest

from ccie_sidecar.firewall_migration import analysis_protocol as p, analysis_worker, assessment_v3 as v3, review_worker
from ccie_sidecar.firewall_migration.fortios import parse_config

GLOBAL = {'kind': 'global', 'vdom': None}
BLUE = {'kind': 'vdom', 'vdom': 'blue'}
UNRESOLVED = {'kind': 'unresolved', 'vdom': None}


def prepare(*, wrapped=False, assigned=True, context=GLOBAL, bind=True):
    source = (b'config system interface\n edit "synthetic-port"\n'
              + (b'  set vdom "blue"\n' if assigned else b'') + b' next\nend\n')
    if wrapped:
        source = b'config global\n' + source + b'end\n'
    parsed = parse_config(source)
    encoded = review_worker.execute('prepare_initial_inputs', {
        'context': context, 'selected': ['interfaces_zones'], 'bindUnwrapped': True,
    }, [source])
    if not bind:
        unbound = json.loads(encoded)
        unbound['component_decisions'] = dict.fromkeys(unbound['component_decisions'])
        encoded = json.dumps(unbound).encode()
    inputs = p.load_analysis_inputs(encoded, expected_source_sha256=parsed.sha256)
    return source, parsed, inputs


def interface(body):
    item = next(i for i in body['inventory']['items'] if i['key_digest'] == hashlib.sha256(b'synthetic-port').hexdigest())
    return item, next(v for v in item['views'] if v['component'] == 'networking')


@pytest.mark.parametrize('wrapped', [False, True])
@pytest.mark.parametrize('assigned', [False, True])
def test_global_interface_placement_runtime(wrapped, assigned):
    source, parsed, inputs = prepare(wrapped=wrapped, assigned=assigned)
    body = analysis_worker._analysis(parsed, inputs)
    item, view = interface(body)
    assert parsed.source == source
    assert body['source_sha256'] == parsed.sha256 == hashlib.sha256(source).hexdigest()
    assert item['source_context'] == (GLOBAL if wrapped else UNRESOLVED)
    table = next(t for t in body['inventory']['tables'] if t['id'] == item['table_id'])
    placement = next(v for v in table['views'] if v['component'] == 'networking')
    assert placement['effective_context'] == GLOBAL
    assert placement['scope_provenance'] == ('explicit' if wrapped else 'operator')
    assert view['effective_context'] == (BLUE if assigned else UNRESOLVED)
    assert view['scope_provenance'] == ('explicit' if assigned else 'unknown')
    assert view['disposition'] == ('out_of_scope' if assigned else 'unresolved_scope')
    v3.validate_assessment_v3(body, original_source=parsed, expected_source_sha256=parsed.sha256)


@pytest.mark.parametrize('assigned', [False, True])
@pytest.mark.parametrize('bind', [False, True])
def test_explicit_vdom_binding_and_unbound_controls(assigned, bind):
    source, parsed, inputs = prepare(assigned=assigned, context=BLUE, bind=bind)
    body = analysis_worker._analysis(parsed, inputs)
    item, view = interface(body)
    assert item['source_context'] == UNRESOLVED
    assert view['effective_context'] == (BLUE if bind else UNRESOLVED)
    assert view['scope_provenance'] == ('operator' if bind else 'unknown')
    assert view['disposition'] == ('blocked' if bind else 'unresolved_scope')
    v3.validate_assessment_v3(body, original_source=parsed)


@pytest.mark.parametrize('field,value', [
    ('effective_context', GLOBAL),
    ('effective_context', {'kind': 'vdom', 'vdom': 'forged'}),
    ('scope_provenance', 'operator'),
    ('scope_provenance', 'unknown'),
])
def test_global_binding_still_rejects_tampered_assignment(field, value):
    source, parsed, inputs = prepare()
    body = analysis_worker._analysis(parsed, inputs)
    tampered = deepcopy(body)
    _, view = interface(tampered)
    view[field] = value
    with pytest.raises(v3.AssessmentError):
        v3.validate_assessment_v3(tampered, original_source=parsed)


def test_missing_assignment_cannot_be_promoted_to_vdom():
    _, parsed, inputs = prepare(assigned=False)
    body = analysis_worker._analysis(parsed, inputs)
    _, view = interface(body)
    view.update(effective_context=BLUE, scope_provenance='explicit', disposition='out_of_scope')
    with pytest.raises(v3.AssessmentError):
        v3.validate_assessment_v3(body)
