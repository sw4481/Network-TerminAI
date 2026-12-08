"""Selected source-context ambiguity: direct APIs and actual private subprocess."""
from pathlib import Path
import runpy

import pytest

from ccie_sidecar.firewall_migration import assessment as a, normalize as n, services, schedules
from ccie_sidecar.firewall_migration.fortios import parse_config

# Reuse the trusted existing private-pipe harness, without editing prior tests.
H = runpy.run_path(str(Path(__file__).with_name('test_analysis_worker.py')))
BLUE = n.SourceScope('vdom', 'blue')
GLOBAL = n.SourceScope('global')
SCOPE = dict(version=1, kind='scope', selected=list(H['FEATURES']), excluded=[], approved_dependencies=[])
ASSESSORS = (n.assess_addresses, n.assess_ipv6_addresses, services.assess_protocol_services, schedules.assess_schedules)


def address(name):
    return f'config firewall address\nedit {name}\nset type ipmask\nset subnet 192.0.2.1 255.255.255.255\nnext\nend\n'


def vdom(name, body):
    return f'config vdom\nedit {name}\n{body}next\nend\n'


def global_scope(body):
    return 'config global\n' + body + 'end\n'


SAME_WRAPPER = 'config vdom\nedit blue\n' + address('one') + 'next\nedit blue\n' + address('two') + 'next\nend\n'
SPLIT_WRAPPERS = vdom('blue', address('one')) + vdom('blue', address('two'))
SPLIT_GLOBALS = global_scope(address('one')) + global_scope(address('two'))
CASES = ((SAME_WRAPPER, BLUE), (SPLIT_WRAPPERS, BLUE), (SPLIT_GLOBALS, GLOBAL))


@pytest.mark.parametrize('text,selected', CASES, ids=['same-vdom-wrapper', 'split-vdom-wrappers', 'split-global-wrappers'])
@pytest.mark.parametrize('assessor', ASSESSORS, ids=['ipv4', 'ipv6', 'services', 'schedules'])
def test_every_direct_assessor_rejects_ambiguous_selected_context(text, selected, assessor):
    with pytest.raises(n.NormalizationError) as caught:
        assessor(parse_config(text), selected_scope=selected, scope=SCOPE)
    assert caught.value.code == 'ambiguous_source_context'
    assert 'blue' not in repr(caught.value)


@pytest.mark.parametrize('text,selected', CASES)
def test_public_bundle_producer_cannot_bypass_shared_context_guard(text, selected):
    with pytest.raises(a.AssessmentError) as caught:
        a.build_assessment(parse_config(text), selected_scope=selected, scope=SCOPE)
    assert str(caught.value) == 'Invalid source assessment.' and caught.value.__context__ is None


@pytest.mark.parametrize('text,selected', CASES)
def test_actual_subprocess_returns_owned_error_without_output_binary(text, selected):
    original = text.encode()
    inputs = H['input_body'](original)
    inputs['selected_context'] = {'kind': selected.kind, 'vdom': selected.vdom}
    _, wire = H['valid_input'](original, inputs=H['metadata'](inputs))
    process = H['run_worker'](wire)
    assert process.returncode != 0 and process.stderr == b''
    records = H['records'](process.stdout)
    assert [kind for kind, _ in records] == ['J', 'J']
    assert [record['kind'] for _, record in records] == ['ready', 'error']
    assert records[-1][1]['sequence'] == 1
    assert records[-1][1]['payload'] == {'code': 'invalid_analysis_inputs'}
    assert b'edit ' not in process.stdout


@pytest.mark.parametrize('assessor,decision_type', [(n.assess_addresses, n.SourceDecisions),
    (n.assess_ipv6_addresses, n.SourceDecisions), (services.assess_protocol_services, services.ServiceDecisions),
    (schedules.assess_schedules, schedules.ScheduleDecisions)])
def test_binding_cannot_disambiguate_duplicate_explicit_witnesses(assessor, decision_type):
    parsed = parse_config(SPLIT_WRAPPERS + address('unscoped'))
    decisions = decision_type(parsed.sha256, unscoped_binding=BLUE)
    with pytest.raises(n.NormalizationError) as caught:
        assessor(parsed, selected_scope=BLUE, scope=SCOPE, decisions=decisions)
    assert caught.value.code == 'ambiguous_source_context'


def test_subprocess_binding_cannot_disambiguate_duplicate_explicit_witnesses():
    original = (SPLIT_WRAPPERS + address('unscoped')).encode()
    parsed = parse_config(original)
    inputs = H['input_body'](original)
    inputs['component_decisions']['ipv4_addresses'] = a._decision_bucket('ipv4_addresses',
        n.SourceDecisions(parsed.sha256, unscoped_binding=BLUE), parsed.sha256)
    _, wire = H['valid_input'](original, inputs=H['metadata'](inputs))
    process = H['run_worker'](wire)
    assert process.returncode != 0 and not process.stderr
    assert H['records'](process.stdout)[-1][1]['payload'] == {'code': 'invalid_analysis_inputs'}
    assert all(kind == 'J' for kind, _ in H['records'](process.stdout))


@pytest.mark.parametrize('text,selected', [
    (vdom('blue', address('safe')) + vdom('red', address('r1')) + vdom('red', address('r2')), BLUE),
    (global_scope(address('safe')) + SPLIT_WRAPPERS, GLOBAL),
    (vdom('blue', address('safe')) + SPLIT_GLOBALS, BLUE),
    (address('unscoped'), BLUE),
])
def test_unrelated_duplicate_contexts_and_unscoped_questions_stay_usable(text, selected):
    parsed = parse_config(text)
    for assessor in ASSESSORS:
        assessor(parsed, selected_scope=selected, scope=SCOPE)
    document = a.build_assessment(parsed, selected_scope=selected, scope=SCOPE)
    inputs = H['input_body'](text.encode())
    inputs['selected_context'] = {'kind': selected.kind, 'vdom': selected.vdom}
    _, wire = H['valid_input'](text.encode(), inputs=H['metadata'](inputs))
    process = H['run_worker'](wire)
    assert process.returncode == 0 and not process.stderr
    if text == address('unscoped'):
        assert any(q['code'] == 'unresolved_scope' for q in document['issues'])
    else:
        assert document['resources']
