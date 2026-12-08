"""Synthetic inputs only; the private production operation seam."""
import hashlib
import io
import json
import struct
import subprocess
import sys

import pytest
from ccie_sidecar.firewall_migration import analysis_protocol as protocol, analysis_worker, assessment_v3 as v3
from ccie_sidecar.firewall_migration.fortios import parse_config
from ccie_sidecar.firewall_migration import review_worker as worker


def test_initial_inputs_have_real_source_and_explicit_context():
    raw = b'config vdom\nedit LAB\nnext\nend\n'
    result = json.loads(worker.execute('prepare_initial_inputs', {
        'context': {'kind': 'vdom', 'vdom': 'LAB'}, 'selected': [], 'bindUnwrapped': False,
    }, [raw]))
    assert result['version'] == 3
    assert result['selected_context'] == {'kind': 'vdom', 'vdom': 'LAB'}
    assert result['scope']['approved_dependencies'] == []
    assert len(result['component_decisions']) == 9


def test_compact_metadata_retains_observed_build_without_inventing_release():
    raw = b'#config-version=FGT-LAB-7.00-FW-build2468-240101:opmode=0\nconfig system settings\nend\n'
    discovery = analysis_worker._discovery(parse_config(raw))
    result = json.loads(worker.execute('project_review', {'kind': 'discovery'}, [raw, json.dumps(discovery).encode()]))
    assert result['sourceMetadata'] == {'version': None, 'build': '2468', 'compactVersionToken': '7.00', 'completeness': 'unknown'}
    assert result['contexts'] == []
    assert result['requiresContextBinding'] is True


def frame(kind, raw):
    return b'FWR1' + kind + struct.pack('>Q', len(raw)) + raw


def request(operation, args, blobs):
    return dict(version=1, operation=operation, requestId='a' * 32, args=args,
                blobRefs=[dict(role=role, byteLength=len(raw), sha256=hashlib.sha256(raw).hexdigest())
                          for (role, _), raw in zip(worker.roles(operation, args), blobs)])


def exchange(operation, args, blobs):
    req = request(operation, args, blobs)
    wire = frame(b'J', json.dumps(req).encode()) + b''.join(frame(b'B', b) for b in blobs)
    child = subprocess.run([sys.executable, '-I', '-B', '-u', '-m',
                            'ccie_sidecar.firewall_migration.review_worker'], input=wire,
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=15)
    assert child.returncode == 0
    assert child.stderr == b''
    output = io.BytesIO(child.stdout)
    ready = json.loads(worker.read_frame(output, b'J', 65536))
    assert ready == dict(version=1, operation=operation, requestId='a' * 32, ready=True)
    result = json.loads(worker.read_frame(output, b'J', 65536))
    payload = worker.read_frame(output, b'B', 16 * 1024 * 1024)
    assert result == dict(version=1, operation=operation, requestId='a' * 32,
                          output=dict(byteLength=len(payload), sha256=hashlib.sha256(payload).hexdigest()))
    assert output.read() == b''
    return payload


RAW = b'''config vdom
edit LAB
config system settings
end
config user ldap
edit directory
set server 192.0.2.1
set cnid sAMAccountName
set dn example
next
end
config user group
edit group
set member directory
next
end
config antivirus profile
edit antivirus
next
end
config firewall policy
edit 1
set action accept
set status enable
set av-profile antivirus
set groups group
next
end
next
end
'''


def test_installed_helper_four_answer_flow_preserves_bindings():
    encoded = exchange('prepare_initial_inputs', dict(context={'kind': 'vdom', 'vdom': 'LAB'},
                       selected=list(v3._FEATURES), bindUnwrapped=False), [RAW])
    total = 0
    for _ in range(4):
        inputs = json.loads(encoded)
        body = analysis_worker._analysis(parse_config(RAW), inputs)
        preview = json.loads(exchange('project_review', {'kind': 'assessment'},
                                     [json.dumps(body).encode(), encoded]))
        view = preview['questionsView']
        question = next(q for q in view['questions'] if not q['answered'] and not q['requiresReimport']
                        and q['kind'] == 'enum-choice')
        proposal = dict(view['binding'], questionId=question['id'], choice=question['choices'][0])
        old = encoded
        encoded = exchange('encode_candidate', {}, [RAW, json.dumps(body).encode(), encoded,
                                                    json.dumps([proposal]).encode()])
        assert encoded != old
        candidate = json.loads(encoded)
        assert protocol.canonical_analysis_inputs(candidate) == encoded
        assert candidate['source_sha256'] == hashlib.sha256(RAW).hexdigest()
        assert candidate['selected_context'] == {'kind': 'vdom', 'vdom': 'LAB'}
        total += 1
    assert total == 4


@pytest.mark.parametrize('bind', [False, True])
def test_unwrapped_is_only_operator_bound(bind):
    raw = b'config firewall address\nedit object\nset subnet 192.0.2.0 255.255.255.0\nnext\nend\n'
    args = dict(context={'kind': 'vdom', 'vdom': 'EXPLICIT'}, selected=[], bindUnwrapped=bind)
    if not bind:
        with pytest.raises(worker.WorkerError):
            worker.execute('prepare_initial_inputs', args, [raw])
    else:
        inputs = json.loads(exchange('prepare_initial_inputs', args, [raw]))
        body = analysis_worker._analysis(parse_config(raw), inputs)
        components = {component['name']: component for component in body['components'][6:]}
        for name, bucket in inputs['component_decisions'].items():
            if name in components and not any(table['source_context']['kind'] == 'unresolved'
                                              for table in components[name]['tables']):
                assert bucket is None
                continue
            typed = v3._typed_decisions(name, bucket, inputs['source_sha256'])
            assert typed.unscoped_binding.vdom == 'EXPLICIT'
            assert bucket['answers'][0]['answer']['type'] == 'unscoped_binding'


def test_binding_requires_actual_unwrapped_scope_facts():
    args = dict(context={'kind': 'vdom', 'vdom': 'LAB'}, selected=[], bindUnwrapped=True)
    inputs = json.loads(worker.execute('prepare_initial_inputs', args, [RAW]))
    assert all(bucket is None for bucket in inputs['component_decisions'].values())
    with pytest.raises(worker.WorkerError):
        worker.execute('prepare_initial_inputs', args, [b'# no context or tables\n'])


@pytest.mark.parametrize('context', [{'kind': 'vdom', 'vdom': 'root'}, {'kind': 'global', 'vdom': None}])
def test_unknown_context_cannot_be_autoselected(context):
    with pytest.raises(worker.WorkerError):
        worker.execute('prepare_initial_inputs', dict(context=context, selected=[], bindUnwrapped=False), [RAW])


@pytest.mark.parametrize('mutation', ['hash', 'length', 'order', 'role', 'duplicate_ref', 'extra_key',
                                      'op', 'id', 'version', 'eof', 'magic', 'body_cap', 'control_cap', 'duplicate_key'])
def test_protocol_rejects_without_result_payload(mutation):
    args = dict(context={'kind': 'vdom', 'vdom': 'LAB'}, selected=[], bindUnwrapped=False)
    req = request('prepare_initial_inputs', args, [RAW])
    suffix = frame(b'B', RAW)
    if mutation == 'hash': req['blobRefs'][0]['sha256'] = '0' * 64
    if mutation == 'length': req['blobRefs'][0]['byteLength'] += 1
    if mutation in ('order', 'role'): req['blobRefs'][0]['role'] = 'analysis_inputs'
    if mutation == 'duplicate_ref': req['blobRefs'] *= 2
    if mutation == 'extra_key': req['source'] = 'not allowed'
    if mutation == 'op': req['operation'] = 'analyze'
    if mutation == 'id': req['requestId'] = 'A' * 32
    if mutation == 'version': req['version'] = True
    if mutation == 'eof': suffix += b'x'
    if mutation == 'body_cap': suffix = b'FWR1B' + struct.pack('>Q', 16 * 1024 * 1024 + 1)
    control = json.dumps(req).encode()
    if mutation == 'duplicate_key': control = control[:-1] + b',"version":1}'
    wire = frame(b'J', control) + suffix
    if mutation == 'magic': wire = b'FWA1' + wire[4:]
    if mutation == 'control_cap': wire = b'FWR1J' + struct.pack('>Q', 65537)
    output = io.BytesIO()
    assert worker.serve(io.BytesIO(wire), output) == 2
    frames = io.BytesIO(output.getvalue())
    while frames.tell() < len(output.getvalue()):
        msg = json.loads(worker.read_frame(frames, b'J', 65536))
        assert 'output' not in msg
        assert set(msg) <= {'version', 'operation', 'requestId', 'ready', 'error'}


def test_discovery_boolean_version_is_not_equal_to_integer_version():
    discovery = analysis_worker._discovery(parse_config(RAW))
    discovery['version'] = True
    with pytest.raises(worker.WorkerError):
        worker.execute('project_review', {'kind': 'discovery'}, [RAW, json.dumps(discovery).encode()])


def test_discovery_reprojection_rejects_forgery_and_hides_labels():
    raw = b'# no version\nconfig vdom\nedit LAB\nnext\nend\n'
    discovery = analysis_worker._discovery(parse_config(raw))
    result = json.loads(exchange('project_review', {'kind': 'discovery'}, [raw, json.dumps(discovery).encode()]))
    assert result == dict(kind='discovery', contexts=[{'kind': 'vdom', 'vdom': 'LAB'}],
                          requiresContextBinding=False, sourceMetadata=dict(version=None, build=None, completeness='unknown'))
    discovery['contexts'][0]['display_label'] = 'FORGED'
    with pytest.raises(worker.WorkerError):
        worker.execute('project_review', {'kind': 'discovery'}, [raw, json.dumps(discovery).encode()])


def test_owned_operation_errors_do_not_retain_private_validator_cause():
    with pytest.raises(worker.WorkerError) as caught:
        worker.execute('project_review', {'kind': 'assessment'}, [b'{PRIVATE', b'{}'])
    assert caught.value.code == 'preview_unavailable'
    assert caught.value.__context__ is None
    assert caught.value.__cause__ is None


def test_preview_ceiling_is_explicit_without_partial_result(monkeypatch):
    monkeypatch.setattr(worker, 'MAX_PREVIEW', 8)
    discovery = analysis_worker._discovery(parse_config(RAW))
    args = {'kind': 'discovery'}
    req = request('project_review', args, [RAW, json.dumps(discovery).encode()])
    wire = frame(b'J', json.dumps(req).encode()) + frame(b'B', RAW) + frame(b'B', json.dumps(discovery).encode())
    out = io.BytesIO()
    assert worker.serve(io.BytesIO(wire), out) == 2
    messages = io.BytesIO(out.getvalue())
    worker.read_frame(messages, b'J', 65536)
    assert json.loads(worker.read_frame(messages, b'J', 65536))['error'] == 'preview_unavailable'
    assert messages.read() == b''
