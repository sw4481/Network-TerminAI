"""Actual isolated one-shot subprocesses; synthetic source stays in private pipes."""
import hashlib
import io
import json
import os
from pathlib import Path
import struct
import subprocess
import sys

import pytest

from ccie_sidecar.firewall_migration import analysis_protocol as p
from ccie_sidecar.firewall_migration import assessment, normalize as n
from ccie_sidecar.firewall_migration.fortios import parse_config

SOURCE = b'#config-version=FGTTEST-7.6.0-FW-build1234-synthetic\nconfig vdom\nedit blue\nconfig firewall address\nedit safe\nset type ipmask\nset subnet 192.0.2.1 255.255.255.255\nnext\nend\nconfig user local\nedit private-name\nset password synthetic-password-NOT-OUTPUT\nnext\nend\nnext\nend\n'
FEATURES = ['network_objects', 'service_objects', 'interfaces_zones', 'static_routes', 'access_policies', 'nat', 'identity', 'inspection']
TRUSTED_ROOT = Path(__file__).resolve().parents[3]
COMMAND = [sys.executable, '-I', '-B', '-u', '-m', 'ccie_sidecar.firewall_migration.analysis_worker']
ENV = {'PATH': os.defpath, 'LANG': 'C.UTF-8'}


def ref(artifact_id, data):
    return dict(artifact_id=artifact_id, sha256=hashlib.sha256(data).hexdigest(), byte_length=len(data))


def hello(source=SOURCE, *, purpose='discover', inputs=None):
    return dict(version=1, kind='hello', project_id='project', snapshot_id='snapshot', job_id='job',
        process_token='opaque_process', attempt=1, generation=1, sequence=0,
        payload=dict(purpose=purpose, source=ref('source_in', source),
            analysis_inputs=ref('inputs_in', inputs) if inputs is not None else None,
            output_slot=dict(artifact_id='output_slot', format='source_inventory' if purpose == 'discover' else 'source_assessment')))


def wire(kind, body):
    return b'FWA1' + kind.encode('ascii') + struct.pack('>Q', len(body)) + body


def metadata(record):
    return json.dumps(record, ensure_ascii=False, sort_keys=True, separators=(',', ':'), allow_nan=False).encode()


def input_body(source=SOURCE, *, selected='blue', source_hash=None):
    return dict(version=1, kind='analysis_inputs', source_sha256=source_hash or hashlib.sha256(source).hexdigest(),
        selected_context={'kind': 'vdom', 'vdom': selected},
        scope=dict(version=1, kind='scope', selected=['network_objects'], approved_dependencies=[],
                   excluded=[f for f in FEATURES if f != 'network_objects']),
        component_decisions={name: None for name in ('ipv4_addresses', 'ipv6_addresses', 'protocol_services', 'schedules')})


def run_worker(data, extra_args=()):
    return subprocess.run(COMMAND + list(extra_args), input=data, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                          env=ENV, cwd=TRUSTED_ROOT, timeout=20, check=False)


def records(raw):
    result = []
    offset = 0
    while offset < len(raw):
        assert raw[offset:offset + 4] == b'FWA1' and offset + 13 <= len(raw)
        kind = chr(raw[offset + 4])
        size = struct.unpack('>Q', raw[offset + 5:offset + 13])[0]
        offset += 13
        assert offset + size <= len(raw)
        body = raw[offset:offset + size]
        result.append((kind, json.loads(body) if kind == 'J' else body))
        offset += size
    return result


def valid_input(source=SOURCE, *, inputs=None):
    request = hello(source, purpose='analyze' if inputs is not None else 'discover', inputs=inputs)
    data = wire('J', metadata(request)) + wire('B', source)
    if inputs is not None:
        data += wire('B', inputs)
    return request, data


def test_header_frozen_big_endian_goldens():
    assert p.encode_frame('J', b'{}').hex() == '465741314a00000000000000027b7d'
    assert p.encode_frame('B', b'abc').hex() == '46574131420000000000000003616263'
    assert p.HEADER_BYTES == 13 and p.MAX_CONTROL_BYTES == 65536
    assert p.MAX_SOURCE_BYTES == 268435412
    assert p.MAX_INPUTS_BYTES == p.MAX_OUTPUT_BYTES == 134217728


def test_actual_discovery_worker_has_exact_sequences_output_slot_and_no_secret_operands():
    request, data = valid_input()
    process = run_worker(data)
    assert process.returncode == 0 and process.stderr == b''
    output = records(process.stdout)
    assert [r[0] for r in output] == ['J', 'J', 'B', 'J']
    ready, announcement, blob, completed = [r[1] for r in output]
    assert [r['kind'] for r in (ready, announcement, completed)] == ['ready', 'output', 'completed']
    assert [r['sequence'] for r in (ready, announcement, completed)] == [0, 1, 2]
    for message in (ready, announcement, completed):
        assert set(message) == set(request)
        assert all(message[key] == request[key] for key in ('version', 'project_id', 'snapshot_id', 'job_id', 'process_token', 'attempt', 'generation'))
    assert announcement['payload'] == dict(artifact_id='output_slot', format='source_inventory',
        sha256=hashlib.sha256(blob).hexdigest(), byte_length=len(blob))
    assert completed['payload'] == {'result_sha256': hashlib.sha256(blob).hexdigest()}
    discovery = p.load_discovery(blob)
    assert discovery['kind'] == 'source_discovery'
    assert discovery['source_sha256'] == request['payload']['source']['sha256']
    assert discovery['source_byte_length'] == len(SOURCE)
    assert discovery['declared_version'] == '7.6.0' and discovery['completeness'] == 'unknown'
    assert any(c['kind'] == 'vdom' and c['display_label'] == 'blue' and c['key_sha256'] == hashlib.sha256(b'blue').hexdigest() for c in discovery['contexts'])
    assert all(b'blue' not in metadata(control) for control in (ready, announcement, completed))
    assert discovery['tables'] and len(discovery['feature_counts']) == 8
    assert b'synthetic-password-NOT-OUTPUT' not in process.stdout
    assert b'private-name' not in process.stdout and b'edit safe' not in process.stdout
    assert 'snapshot_id' not in discovery and 'inventory_ref' not in discovery


def test_actual_analysis_uses_full_protocol_assessor_and_true_readonly_body():
    source = b'config vdom\nedit blue\nconfig firewall service custom\nedit GRE\nset protocol IP\nset protocol-number 47\nnext\nend\nnext\nend\n'
    inputs = input_body(source)
    inputs['scope']['selected'] = ['service_objects']
    inputs['scope']['excluded'] = [f for f in FEATURES if f != 'service_objects']
    encoded = p.canonical_analysis_inputs(inputs)
    _, data = valid_input(source, inputs=encoded)
    process = run_worker(data)
    assert process.returncode == 0 and not process.stderr
    output = records(process.stdout)
    body = assessment.load_assessment(output[2][1], original_source=parse_config(source))
    assert body['resources'][0]['definition']['type'] == 'ip_protocol'
    assert body['assessment_only'] and not any(body[k] for k in ('effective_resolved', 'absolute_resolved', 'execution_admitted'))
    assert output[1][1]['payload']['format'] == 'source_assessment'


def test_ready_is_flushed_before_native_provides_binary_and_no_temp_source_files(tmp_path):
    request = hello()
    with subprocess.Popen(COMMAND, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                          env=ENV, cwd=TRUSTED_ROOT) as child:
        child.stdin.write(wire('J', metadata(request)))
        child.stdin.flush()
        header = child.stdout.read(13)
        assert header[:5] == b'FWA1J'
        ready = json.loads(child.stdout.read(struct.unpack('>Q', header[5:])[0]))
        assert ready['kind'] == 'ready' and ready['sequence'] == 0
        child.stdin.write(wire('B', SOURCE))
        child.stdin.close()
        tail, stderr = child.stdout.read(), child.stderr.read()
        assert child.wait(timeout=20) == 0 and not stderr
    assert [r[0] for r in records(tail)] == ['J', 'B', 'J']
    assert list(tmp_path.iterdir()) == []


@pytest.mark.parametrize('source', [b'', b'config firewall address\nedit x\nset type ipmask\nset subnet 192.0.2.1 255.255.255.255\nnext\nend\n'])
def test_discovery_never_invents_root_or_global_for_unscoped_source(source):
    _, data = valid_input(source)
    process = run_worker(data)
    assert process.returncode == 0
    discovery = p.load_discovery(records(process.stdout)[2][1])
    assert not discovery['contexts']
    assert all(t['scope_kind'] == 'unresolved' and t['context_id'] is None for t in discovery['tables'])
    assert discovery['completeness'] == 'unknown'


@pytest.mark.parametrize('mutation', ['wrong_magic', 'wrong_kind', 'oversize', 'truncated_header', 'invalid_json',
    'duplicate_key', 'float_attempt', 'bool_generation', 'unknown_field', 'old_execute', 'alias_gen', 'bad_id',
    'wrong_purpose_role', 'inputs_on_discover', 'missing_inputs_analyze', 'aliased_output'])
def test_invalid_preidentity_input_exits_nonzero_without_echo_or_stderr(mutation):
    request = hello()
    data = None
    if mutation == 'wrong_magic':
        data = b'NOPEJ' + struct.pack('>Q', 2) + b'{}'
    elif mutation == 'wrong_kind':
        data = wire('B', b'{}')
    elif mutation == 'oversize':
        data = b'FWA1J' + struct.pack('>Q', 65537)
    elif mutation == 'truncated_header':
        data = b'FWA1J\x00'
    elif mutation == 'invalid_json':
        data = wire('J', b'{SECRET')
    elif mutation == 'duplicate_key':
        body = metadata(request).replace(b'"version":1', b'"version":1,"version":1')
        data = wire('J', body)
    elif mutation == 'float_attempt':
        request['attempt'] = 1.0
    elif mutation == 'bool_generation':
        request['generation'] = True
    elif mutation == 'unknown_field':
        request['SECRET'] = 'do-not-print'
    elif mutation == 'old_execute':
        request['kind'] = 'execute'
    elif mutation == 'alias_gen':
        request['gen'] = request.pop('generation')
    elif mutation == 'bad_id':
        request['project_id'] = '../SECRET'
    elif mutation == 'wrong_purpose_role':
        request['payload']['output_slot']['format'] = 'source_assessment'
    elif mutation == 'inputs_on_discover':
        request['payload']['analysis_inputs'] = ref('inputs_in', b'{}')
    elif mutation == 'missing_inputs_analyze':
        request['payload']['purpose'] = 'analyze'
        request['payload']['output_slot']['format'] = 'source_assessment'
    elif mutation == 'aliased_output':
        request['payload']['output_slot']['artifact_id'] = request['payload']['source']['artifact_id']
    process = run_worker(data if data is not None else wire('J', metadata(request)))
    assert process.returncode != 0 and process.stdout == process.stderr == b''


@pytest.mark.parametrize('tail,code', [
    (b'', 'invalid_protocol'),
    (b'FWA1B' + struct.pack('>Q', 2**64 - 1), 'invalid_protocol'),
    (wire('B', SOURCE[:-1]), 'invalid_protocol'),
    (b'FWA1B' + struct.pack('>Q', len(SOURCE)) + SOURCE[:-1], 'invalid_protocol'),
    (wire('B', b'x' * len(SOURCE)), 'source_hash_mismatch'),
    (wire('J', metadata(hello())), 'invalid_protocol'),
    (wire('B', SOURCE) + b'extra', 'invalid_protocol'),
    (wire('B', SOURCE) + wire('B', b''), 'invalid_protocol'),
])
def test_known_identity_errors_are_bounded_owned_frames(tail, code):
    process = run_worker(wire('J', metadata(hello())) + tail)
    assert process.returncode != 0 and not process.stderr
    output = records(process.stdout)
    assert [r[1]['kind'] for r in output] == ['ready', 'error']
    assert output[-1][1]['sequence'] == 1 and output[-1][1]['payload'] == {'code': code}
    assert b'synthetic-password-NOT-OUTPUT' not in process.stdout


@pytest.mark.parametrize('mutation', ['wrong_blob_hash', 'source_mismatch', 'wrong_kind', 'unknown_context',
                                      'unknown_scope_field', 'nonfinite', 'missing_binary', 'extra_after_inputs'])
def test_analysis_input_phase_and_context_are_not_interchangeable(mutation):
    document = input_body()
    if mutation == 'source_mismatch':
        document['source_sha256'] = '0' * 64
    elif mutation == 'wrong_kind':
        document['kind'] = 'execute'
    elif mutation == 'unknown_context':
        document['selected_context']['vdom'] = 'missing'
    elif mutation == 'unknown_scope_field':
        document['scope']['SECRET'] = True
    encoded = metadata(document) if mutation != 'nonfinite' else b'{"x":NaN}'
    request = hello(purpose='analyze', inputs=encoded)
    if mutation == 'wrong_blob_hash':
        request['payload']['analysis_inputs']['sha256'] = '0' * 64
    data = wire('J', metadata(request)) + wire('B', SOURCE)
    if mutation != 'missing_binary':
        data += wire('B', encoded)
    if mutation == 'extra_after_inputs':
        data += wire('J', metadata(request))
    process = run_worker(data)
    assert process.returncode != 0 and not process.stderr
    output = records(process.stdout)
    assert [r[1]['kind'] for r in output] == ['ready', 'error']
    assert output[-1][1]['payload']['code'] in ('inputs_hash_mismatch', 'invalid_analysis_inputs', 'invalid_protocol')


def test_malformed_original_source_is_not_replaced_by_an_assessment_payload():
    source = b'config SECRET\nset password "synthetic-secret'
    _, data = valid_input(source)
    process = run_worker(data)
    assert process.returncode != 0 and not process.stderr
    assert records(process.stdout)[-1][1]['payload'] == {'code': 'invalid_source'}
    assert b'synthetic-secret' not in process.stdout


class TinyReader(io.BytesIO):
    def read(self, size=-1):
        assert 0 <= size <= 65536
        return super().read(min(size, 2))


class TinyWriter(io.BytesIO):
    def write(self, data):
        return super().write(data[:2])


def test_partial_reads_and_writes_preserve_exact_framing_and_bytes():
    request = hello()
    assert p.read_hello(TinyReader(wire('J', metadata(request)))) == request
    assert p.read_source(TinyReader(wire('B', SOURCE)), request['payload']['source']) == SOURCE
    output = TinyWriter()
    p.write_frame(output, 'B', b'abc')
    assert output.getvalue() == wire('B', b'abc')


def test_huge_announced_binary_rejects_before_body_read_or_allocation():
    class HeaderOnly(io.BytesIO):
        def read(self, size=-1):
            assert size <= 13
            if self.tell() >= 13:
                raise AssertionError('body must not be read')
            return super().read(size)
    with pytest.raises(p.ProtocolError) as caught:
        p.read_source(HeaderOnly(b'FWA1B' + struct.pack('>Q', 2**64 - 1)), hello()['payload']['source'])
    assert str(caught.value) == 'Invalid analysis protocol.'


def test_inputs_artifact_over_64k_is_accepted_but_control_cannot_upgrade_limit():
    document = input_body()
    # Valid source-bound answers for other source items are validated after source
    # parse. Protocol shape itself must use the fixed artifact rather than J cap.
    answers = []
    for index in range(400):
        answer = {'item_id': hashlib.sha256(str(index).encode()).hexdigest(), 'answer': {'type': 'address_type', 'value': 'ipmask'}}
        answer['id'] = assessment._id('source_answer', [document['source_sha256'], 'ipv4_addresses', answer])
        answers.append(answer)
    document['component_decisions']['ipv4_addresses'] = {'source_sha256': document['source_sha256'], 'answers': answers}
    encoded = metadata(document)
    assert 65536 < len(encoded) < 134217728
    assert p.load_analysis_inputs(encoded, expected_source_sha256=document['source_sha256']) == document
    with pytest.raises(p.ProtocolError):
        p.read_hello(io.BytesIO(b'FWA1J' + struct.pack('>Q', len(encoded)) + encoded))


def test_valid_hello_canonical_golden_for_native_codec():
    expected = b'{"attempt":1,"generation":1,"job_id":"job","kind":"hello","payload":{"analysis_inputs":null,"output_slot":{"artifact_id":"output_slot","format":"source_inventory"},"purpose":"discover","source":{"artifact_id":"source_in","byte_length":3,"sha256":"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"}},"process_token":"opaque_process","project_id":"project","sequence":0,"snapshot_id":"snapshot","version":1}'
    assert p.canonical_control(hello(b'abc')) == expected
    assert len(expected) == 421
    assert p.encode_frame('J', expected)[:13].hex() == '465741314a00000000000001a5'
    assert p.MAX_WORKER_CONTROL_FRAMES == 3 and p.MAX_WORKER_CONTROL_BYTES == 196647


def test_actual_worker_typed_source_bound_answer_is_reused_without_plaintext_tempfiles():
    source = b'config vdom\nedit blue\nconfig firewall address\nedit x\nset subnet 192.0.2.1 255.255.255.255\nnext\nend\nnext\nend\n'
    parsed = parse_config(source)
    selection = input_body(source)['scope']
    item = n.assess_addresses(parsed, selected_scope=n.SourceScope('vdom', 'blue'), scope=selection).items[0]
    decisions = n.SourceDecisions(parsed.sha256, address_types=(n.TypeDecision(item.item_id, 'ipmask'),))
    draft = assessment.build_assessment(parsed, selected_scope=n.SourceScope('vdom', 'blue'), scope=selection, address_decisions=decisions)
    document = input_body(source)
    document['component_decisions']['ipv4_addresses'] = draft['components'][0]['decisions']
    _, data = valid_input(source, inputs=p.canonical_analysis_inputs(document))
    process = run_worker(data)
    assert process.returncode == 0 and not process.stderr
    result = assessment.load_assessment(records(process.stdout)[2][1], original_source=parsed)
    assert result['resources'][0]['definition']['prefix'] == '192.0.2.1/32'
    document['component_decisions']['ipv4_addresses']['source_sha256'] = '0' * 64
    _, data = valid_input(source, inputs=metadata(document))
    rejected = run_worker(data)
    assert rejected.returncode != 0 and records(rejected.stdout)[-1][1]['payload'] == {'code': 'invalid_analysis_inputs'}


def test_scope_validation_allows_fully_unscoped_questions_but_not_absent_explicit_global():
    source = b'config firewall address\nedit x\nset type ipmask\nset subnet 192.0.2.1 255.255.255.255\nnext\nend\n'
    document = input_body(source)
    _, data = valid_input(source, inputs=p.canonical_analysis_inputs(document))
    process = run_worker(data)
    assert process.returncode == 0
    result = assessment.load_assessment(records(process.stdout)[2][1])
    assert any(q['code'] == 'unresolved_scope' for q in result['issues']) and not result['resources']
    document = input_body()
    document['selected_context'] = {'kind': 'global', 'vdom': None}
    _, data = valid_input(inputs=p.canonical_analysis_inputs(document))
    rejected = run_worker(data)
    assert rejected.returncode != 0 and records(rejected.stdout)[-1][1]['payload'] == {'code': 'invalid_analysis_inputs'}


def test_discovery_keeps_duplicate_vdom_witnesses_and_sensitive_labels_only_in_body():
    source = b'config vdom\nedit same\nnext\nedit same\nnext\nend\n'
    _, data = valid_input(source)
    process = run_worker(data)
    assert process.returncode == 0
    stream = records(process.stdout)
    body = p.load_discovery(stream[2][1])
    assert [c['display_label'] for c in body['contexts']] == ['same', 'same']
    assert len({c['id'] for c in body['contexts']}) == 2
    assert 'duplicate_context_label' in body['safe_issues']
    assert all(b'same' not in metadata(record) for kind, record in stream if kind == 'J')


def test_worker_processing_does_not_open_source_or_temporary_files(monkeypatch):
    import builtins
    import tempfile
    from types import SimpleNamespace
    from ccie_sidecar.firewall_migration import analysis_worker
    _, data = valid_input()
    sink = io.BytesIO()
    def forbidden(*args, **kwargs):
        raise AssertionError('worker must not open source/temp files')
    with monkeypatch.context() as patch:
        patch.setattr(builtins, 'open', forbidden)
        patch.setattr(tempfile, 'NamedTemporaryFile', forbidden)
        patch.setattr(tempfile, 'TemporaryDirectory', forbidden)
        patch.setattr(sys, 'argv', ['analysis_worker'])
        patch.setattr(sys, 'stdin', SimpleNamespace(buffer=io.BytesIO(data)))
        patch.setattr(sys, 'stdout', SimpleNamespace(buffer=sink))
        status = analysis_worker.main()
    assert status == 0 and records(sink.getvalue())[-1][1]['kind'] == 'completed'


@pytest.mark.parametrize('data', [b'{"x":NaN}', b'{"x":Infinity}', b'\xff', b'{"x":"\\ud800"}', b'[' * 40 + b']' * 40])
def test_protocol_json_failures_have_owned_safe_errors(data):
    with pytest.raises(p.ProtocolError) as caught:
        p.load_control(data)
    assert str(caught.value) == 'Invalid analysis protocol.' and caught.value.__context__ is None


def test_fixed_source_limit_and_output_inputs_alias_reject():
    request = hello(purpose='analyze', inputs=b'{}')
    request['payload']['output_slot']['artifact_id'] = request['payload']['analysis_inputs']['artifact_id']
    with pytest.raises(p.ProtocolError):
        p.canonical_control(request)
    request = hello()
    request['payload']['source']['byte_length'] = p.MAX_SOURCE_BYTES + 1
    with pytest.raises(p.ProtocolError):
        p.canonical_control(request)


@pytest.mark.parametrize('expected', [None, True, 0, 'not-a-sha'])
def test_inputs_loader_requires_an_actual_expected_source_hash(expected):
    with pytest.raises(p.ProtocolError) as caught:
        p.load_analysis_inputs(metadata(input_body()), expected_source_sha256=expected)
    assert caught.value.code == 'invalid_analysis_inputs'


def test_worker_accepts_no_config_path_argv_or_environment_input_channel():
    request, data = valid_input()
    process = run_worker(data, ['SECRET-config-path'])
    assert process.returncode != 0 and not process.stdout and not process.stderr
    assert all('SECRET' not in argument for argument in COMMAND)
    assert set(ENV) == {'PATH', 'LANG'}
