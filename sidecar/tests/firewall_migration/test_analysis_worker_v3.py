"""Installed isolated worker: semantic input/body 3, unchanged FWA1 controls 1."""
import hashlib
import json
import subprocess

import pytest

from ccie_sidecar.firewall_migration import analysis_protocol as p
from ccie_sidecar.firewall_migration.fortios import parse_config
from test_analysis_worker import COMMAND, ENV, TRUSTED_ROOT, hello, wire, metadata, records, run_worker, valid_input
from test_assessment_v3 import COMPONENTS, source, scope, module


def inputs(raw=None):
    raw = source() if raw is None else raw
    return dict(version=3, kind='analysis_inputs', source_sha256=hashlib.sha256(raw).hexdigest(),
        selected_context=dict(kind='vdom', vdom='blue'), scope=scope(),
        component_decisions={name: None for name in COMPONENTS})


def test_actual_v3_worker_body_hashes_controls_and_eof():
    raw = source()
    encoded = p.canonical_analysis_inputs(inputs(raw))
    request, data = valid_input(raw, inputs=encoded)
    child = run_worker(data)
    assert child.returncode == 0 and child.stderr == b''
    output = records(child.stdout)
    assert [kind for kind, _ in output] == ['J', 'J', 'B', 'J']
    ready, announcement, body, completed = [value for _, value in output]
    assert all(c['version'] == 1 and set(c) == set(request) for c in (ready, announcement, completed))
    assert announcement['payload']['sha256'] == hashlib.sha256(body).hexdigest()
    assert announcement['payload']['byte_length'] == len(body)
    assert completed['payload']['result_sha256'] == hashlib.sha256(body).hexdigest()
    loaded = module().load_assessment_v3(body, original_source=parse_config(raw))
    assert loaded['version'] == 3 and loaded['source_coverage_complete'] is False
    assert b'CANARY' not in child.stdout


@pytest.mark.parametrize('failure,code', [('extra', 'invalid_protocol'), ('hash', 'inputs_hash_mismatch'),
    ('source_hash', 'source_hash_mismatch'), ('version', 'invalid_analysis_inputs'),
    ('component', 'invalid_analysis_inputs'), ('root', 'invalid_analysis_inputs')])
def test_actual_v3_worker_safe_failures(failure, code):
    raw = source()
    document = inputs(raw)
    if failure == 'version':
        document['version'] = 4
    if failure == 'component':
        del document['component_decisions']['inspection']
    if failure == 'root':
        document['questions'] = []
    encoded = metadata(document)
    request = hello(raw, purpose='analyze', inputs=encoded)
    if failure == 'hash':
        request['payload']['analysis_inputs']['sha256'] = '0' * 64
    if failure == 'source_hash':
        request['payload']['source']['sha256'] = '0' * 64
    data = wire('J', metadata(request)) + wire('B', raw) + wire('B', encoded)
    child = run_worker(data + (b'\n' if failure == 'extra' else b''))
    assert child.returncode != 0 and child.stderr == b''
    result = records(child.stdout)
    assert [r['kind'] for _, r in result] == ['ready', 'error']
    assert result[-1][1]['payload'] == {'code': code}
    assert b'CANARY' not in child.stdout


def test_actual_v3_worker_consumes_source_bound_new_typed_answers():
    from ccie_sidecar.firewall_migration import nat
    from test_assessment_v3 import project, wrap
    raw = wrap('config system settings\nend\n')
    initial = project(raw)
    table_id = initial['components'][6]['tables'][0]['table_id']
    digest = hashlib.sha256(raw).hexdigest()
    decision = nat.NatDecisions(digest, missing_modes=(nat.MissingModeDecision(table_id, 'central-nat', 'disable'),
        nat.MissingModeDecision(table_id, 'ngfw-mode', 'profile-based')))
    document = inputs(raw)
    body = project(raw, nat_decisions=decision)
    document['component_decisions']['nat'] = body['components'][6]['decisions']
    _, data = valid_input(raw, inputs=p.canonical_analysis_inputs(document))
    child = run_worker(data)
    assert child.returncode == 0 and child.stderr == b''
    loaded = module().load_assessment_v3(records(child.stdout)[2][1], original_source=parse_config(raw))
    assert loaded['components'][6]['mode']['declared_mode'] == 'policy'
    assert all(q['answered'] for q in loaded['questions'] if q['component'] == 'nat')


def test_v3_ready_precedes_source_and_completion_waits_for_eof():
    raw = source()
    encoded = p.canonical_analysis_inputs(inputs(raw))
    request = hello(raw, purpose='analyze', inputs=encoded)
    with subprocess.Popen(COMMAND, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                          env=ENV, cwd=TRUSTED_ROOT) as child:
        child.stdin.write(wire('J', metadata(request)))
        child.stdin.flush()
        assert p.read_control(child.stdout)['kind'] == 'ready'
        child.stdin.write(wire('B', raw) + wire('B', encoded))
        child.stdin.close()
        tail = records(child.stdout.read())
        assert child.wait(timeout=20) == 0 and child.stderr.read() == b''
        assert json.loads(tail[1][1])['version'] == 3
