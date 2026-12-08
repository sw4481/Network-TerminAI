"""Synthetic production prepare -> actual existing analysis integration."""
import hashlib
import io
import json
import struct
import subprocess
import sys

import pytest

from ccie_sidecar.firewall_migration import analysis_worker, assessment_v3 as v3, review_worker
from ccie_sidecar.firewall_migration.fortios import parse_config

SOURCE = b'config firewall address\nedit h\nset type ipmask\nset subnet 192.0.2.1 255.255.255.255\nnext\nend\n'


@pytest.mark.parametrize('context', [{'kind': 'global', 'vdom': None}, {'kind': 'vdom', 'vdom': 'LAB'}])
@pytest.mark.parametrize('selected', [['network_objects'], []])
@pytest.mark.parametrize('typed', [False, True])
@pytest.mark.parametrize('wrapped', [False, True])
def test_prepare_is_consumable_by_real_analysis(context, selected, typed, wrapped):
    raw = SOURCE if typed else SOURCE.replace(b'set type ipmask\n', b'')
    if wrapped:
        raw = (b'config global\n' + raw + b'end\n' if context['kind'] == 'global' else
               b'config vdom\nedit LAB\n' + raw + b'next\nend\n')
    encoded = review_worker.execute('prepare_initial_inputs', dict(
        context=context, selected=selected, bindUnwrapped=True), [raw])
    inputs = json.loads(encoded)
    if wrapped:
        assert all(bucket is None for bucket in inputs['component_decisions'].values())
    body = analysis_worker._analysis(parse_config(raw), inputs)
    assert body['selected_context'] == context
    assert body['scope']['selected'] == selected
    assert body['source_sha256'] == parse_config(raw).sha256
    if not wrapped:
        assert all(inputs['component_decisions'][name] is None for name in ('nat', 'identity', 'inspection'))


@pytest.mark.parametrize('selected', [list(v3._FEATURES), ['network_objects'], []])
def test_bindings_follow_actual_component_tables_with_excluded_features(selected):
    raw = SOURCE + b'''config system settings
end
config user ldap
edit directory
set server 192.0.2.2
next
end
config antivirus profile
edit antivirus
next
end
config firewall policy
edit 1
set av-profile antivirus
next
end
'''
    context = {'kind': 'vdom', 'vdom': 'LAB'}
    encoded = review_worker.execute('prepare_initial_inputs', dict(
        context=context, selected=selected, bindUnwrapped=True), [raw])
    inputs = json.loads(encoded)
    body = analysis_worker._analysis(parse_config(raw), inputs)
    assert body['selected_context'] == context
    components = {component['name']: component for component in body['components'][6:]}
    for name, bucket in inputs['component_decisions'].items():
        if name in components and not any(table['source_context']['kind'] == 'unresolved'
                                          for table in components[name]['tables']):
            assert bucket is None
            continue
        typed = v3._typed_decisions(name, bucket, inputs['source_sha256'])
        assert typed.unscoped_binding.vdom == 'LAB'
    if selected == list(v3._FEATURES):
        assert all(bucket is not None for bucket in inputs['component_decisions'].values())


@pytest.mark.parametrize('context', [{'kind': 'global', 'vdom': None}, {'kind': 'vdom', 'vdom': 'LAB'}])
def test_installed_one_shot_prepares_exact_unwrapped_scope_for_actual_analysis(context, tmp_path):
    raw = SOURCE.replace(b'set type ipmask\n', b'')
    request = dict(version=1, operation='prepare_initial_inputs', requestId='b' * 32,
                   args=dict(context=context, selected=['network_objects'], bindUnwrapped=True),
                   blobRefs=[dict(role='source', byteLength=len(raw), sha256=hashlib.sha256(raw).hexdigest())])
    def frame(kind, payload):
        return b'FWR1' + kind + struct.pack('>Q', len(payload)) + payload
    completed = subprocess.run([sys.executable, '-I', '-B', '-u', '-m',
                               'ccie_sidecar.firewall_migration.review_worker'],
                              input=frame(b'J', json.dumps(request).encode()) + frame(b'B', raw),
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE, env={}, cwd=tmp_path, timeout=15)
    assert completed.returncode == 0
    assert completed.stderr == b''
    output = io.BytesIO(completed.stdout)
    assert json.loads(review_worker.read_frame(output, b'J', 65536))['ready'] is True
    result = json.loads(review_worker.read_frame(output, b'J', 65536))
    encoded = review_worker.read_frame(output, b'B', 16 * 1024 * 1024)
    assert output.read() == b''
    assert result['output'] == dict(byteLength=len(encoded), sha256=hashlib.sha256(encoded).hexdigest())
    inputs = json.loads(encoded)
    assert analysis_worker._analysis(parse_config(raw), inputs)['selected_context'] == context
