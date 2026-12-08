"""Real isolated subprocess v2 body dispatch; controls remain private v1."""
import hashlib
import json
import subprocess

import pytest

from ccie_sidecar.firewall_migration import analysis_protocol as p, assessment as a
from ccie_sidecar.firewall_migration.fortios import parse_config
from test_analysis_worker import COMMAND, ENV, TRUSTED_ROOT, hello, wire, metadata, records, run_worker, valid_input
from test_assessment_v2 import inputs, source, scope, FEATURES, v2_module, network_text


def test_actual_v2_child_success_hashes_private_body_and_v1_controls():
    raw = source()
    document = inputs(source=raw)
    document['scope'] = scope(FEATURES)
    encoded = p.canonical_analysis_inputs(document)
    request, data = valid_input(raw, inputs=encoded)
    child = run_worker(data)
    assert child.returncode == 0 and child.stderr == b''
    output = records(child.stdout)
    assert [kind for kind, _ in output] == ['J', 'J', 'B', 'J']
    ready, announcement, body, completed = [value for _, value in output]
    for control in (ready, announcement, completed):
        assert set(control) == set(request) and len(control) == 10 and control['version'] == 1
        assert all(control[k] == request[k] for k in ('project_id', 'snapshot_id', 'job_id', 'process_token', 'attempt', 'generation'))
        assert b'blue' not in metadata(control) and b'private-' not in metadata(control)
    assert [c['sequence'] for c in (ready, announcement, completed)] == [0, 1, 2]
    assert announcement['payload'] == dict(artifact_id='output_slot', format='source_assessment',
                                           sha256=hashlib.sha256(body).hexdigest(), byte_length=len(body))
    assert completed['payload'] == {'result_sha256': hashlib.sha256(body).hexdigest()}
    loaded = v2_module().load_assessment_v2(body, original_source=parse_config(raw))
    assert loaded['version'] == 2 and len(loaded['components']) == 6
    assert {'networking', 'policies'} <= {r['component'] for r in loaded['resources']}
    assert b'PRIVATE-' not in child.stdout and b'private-' not in child.stdout


def test_actual_v1_child_canonical_compatibility():
    raw = source()
    document = inputs(1, raw)
    document['scope'] = scope(FEATURES)
    _, data = valid_input(raw, inputs=p.canonical_analysis_inputs(document))
    child = run_worker(data)
    assert child.returncode == 0 and child.stderr == b''
    body = records(child.stdout)[2][1]
    expected = a.build_assessment(parse_config(raw), selected_scope=a._scope(document['selected_context']), scope=document['scope'])
    assert body == a.canonical_assessment_bytes(expected)


@pytest.mark.parametrize('failure,code', [
    ('inputs_hash', 'inputs_hash_mismatch'), ('source_hash', 'source_hash_mismatch'),
    ('extra', 'invalid_protocol'), ('truncated', 'invalid_protocol'),
    ('unknown_version', 'invalid_analysis_inputs'), ('missing_component', 'invalid_analysis_inputs'),
    ('unknown_context', 'invalid_analysis_inputs'), ('duplicate_context', 'invalid_analysis_inputs'),
])
def test_actual_v2_child_errors_never_emit_output_or_source(failure, code):
    raw = source()
    if failure == 'duplicate_context':
        raw += b'config vdom\nedit blue\nnext\nend\n'
    document = inputs(source=raw)
    if failure == 'unknown_version':
        document['version'] = 3
    elif failure == 'missing_component':
        del document['component_decisions']['policies']
    elif failure == 'unknown_context':
        document['selected_context']['vdom'] = 'missing'
    encoded = metadata(document)
    request = hello(raw, purpose='analyze', inputs=encoded)
    if failure == 'inputs_hash':
        request['payload']['analysis_inputs']['sha256'] = '0' * 64
    elif failure == 'source_hash':
        request['payload']['source']['sha256'] = '0' * 64
    data = wire('J', metadata(request)) + wire('B', raw) + wire('B', encoded)
    if failure == 'extra':
        data += b'\n'
    elif failure == 'truncated':
        data = data[:-1]
    child = run_worker(data)
    assert child.returncode != 0 and child.stderr == b''
    output = records(child.stdout)
    assert [r['kind'] for _, r in output] == ['ready', 'error']
    assert output[-1][1]['payload'] == {'code': code}
    assert b'PRIVATE-' not in child.stdout and b'private-' not in child.stdout


def test_v2_child_flushes_ready_before_source_and_waits_for_eof():
    raw = source()
    encoded = p.canonical_analysis_inputs(inputs(source=raw))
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
        assert [kind for kind, _ in tail] == ['J', 'B', 'J']
        assert json.loads(tail[1][1])['version'] == 2
