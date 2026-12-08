"""Independent role, frame, traversal and validation boundaries."""
import io
import json
import struct

import pytest

from ccie_sidecar.firewall_migration import analysis_worker, review_projection as projection, review_worker as worker
from ccie_sidecar.firewall_migration.fortios import parse_config


def test_role_caps_change_only_assessment():
    mib = 1024 * 1024
    assert worker.roles('project_review', {'kind': 'assessment'}) == (
        ('assessment', 128 * mib), ('analysis_inputs', 16 * mib))
    assert worker.roles('encode_candidate', {}) == (
        ('source', 16 * mib), ('assessment', 128 * mib),
        ('analysis_inputs', 16 * mib), ('proposals', mib))
    assert worker.roles('project_review', {'kind': 'discovery'}) == (
        ('source', 16 * mib), ('discovery', 16 * mib))
    assert worker.MAX_CONTROL == 65536 and worker.MAX_PREVIEW == 2 * mib


@pytest.mark.parametrize('operation,args', [('project_review', {'kind': 'assessment'}), ('encode_candidate', {})])
@pytest.mark.parametrize('extra', [0, 1])
def test_assessment_header_admission_without_allocating_body(operation, args, extra):
    size = 128 * 1024 * 1024 + extra
    refs = [dict(role=role, byteLength=size if role == 'assessment' else 0, sha256='0' * 64)
            for role, _ in worker.roles(operation, args)]
    request = json.dumps(dict(version=1, operation=operation, requestId='a' * 32,
                              args=args, blobRefs=refs)).encode()
    class HeaderOnly(io.BytesIO):
        body_reads = 0
        def read(self, length=-1):
            if self.tell() >= 13 + len(request):
                self.body_reads += 1
                raise AssertionError('No body was supplied')
            return super().read(length)
    source = HeaderOnly(b'FWR1J' + struct.pack('>Q', len(request)) + request)
    output = io.BytesIO()
    assert worker.serve(source, output) == 2
    output.seek(0)
    first = json.loads(worker.read_frame(output, b'J', worker.MAX_CONTROL))
    if extra:
        assert first['error'] == 'invalid_request' and source.body_reads == 0
    else:
        assert first['ready'] is True and source.body_reads == 1


def test_oversized_assessment_frame_header_never_reads_body():
    class HeaderOnly(io.BytesIO):
        def read(self, length=-1):
            assert self.tell() < 13
            return super().read(length)
    with pytest.raises(worker.WorkerError):
        worker.read_frame(HeaderOnly(b'FWR1B' + struct.pack('>Q', 128 * 1024 * 1024 + 1)),
                          b'B', 128 * 1024 * 1024)


def test_assessment_nodes_and_charge_are_separate_from_default_inputs_budget():
    # Actual traversals at each independently configured ceiling, without copies.
    projection._private_budget([None] * 249999)
    with pytest.raises(projection.ProjectionError):
        projection._private_budget([None] * 250000)
    projection._private_budget([None] * 5999999, assessment=True)
    with pytest.raises(projection.ProjectionError):
        projection._private_budget([None] * 6000000, assessment=True)
    for assessment, cap in ((False, 16 * 1024 * 1024), (True, 512 * 1024 * 1024)):
        length = (cap - 16) // 6
        projection._private_budget('x' * length, assessment=assessment)
        with pytest.raises(projection.ProjectionError):
            projection._private_budget('x' * (length + 1), assessment=assessment)
    nested = None
    for _ in range(33):
        nested = [nested]
    with pytest.raises(projection.ProjectionError):
        projection._private_budget(nested, assessment=True)


def test_compact_path_keeps_schema_source_context_and_decision_validation():
    source = (b'config vdom\nedit LAB\nconfig user ldap\nedit directory\nset server 192.0.2.1\nnext\nend\n'
              b'config user group\nedit group\nset member directory\nnext\nend\n'
              b'config firewall policy\nedit 1\nset groups group\nnext\nend\nnext\nend\n')
    encoded = worker.execute('prepare_initial_inputs', dict(context=dict(kind='vdom', vdom='LAB'),
        selected=['identity'], bindUnwrapped=False), [source])
    inputs = json.loads(encoded)
    body = analysis_worker._analysis(parse_config(source), inputs)
    before = json.dumps([body, inputs], sort_keys=True)
    first = projection.render_compact_projection_with_requirements(body, inputs)
    assert projection.render_compact_projection_with_requirements(body, inputs) == first
    assert json.dumps([body, inputs], sort_keys=True) == before
    assert first['requirementsView']['requirements']
    question = next(q for q in body['questions'] if q['code'] == 'directory_product_attestation')
    proposal = dict(first['questionsView']['binding'], questionId=question['id'], choice=question['choices'][0])
    candidate = worker.execute('encode_candidate', {}, [source, json.dumps(body).encode(),
        encoded, json.dumps([proposal]).encode()])
    updated_body = analysis_worker._analysis(parse_config(source), json.loads(candidate))
    updated = projection.render_compact_projection_with_requirements(updated_body, json.loads(candidate))
    assert first['requirementsView']['totalOccurrences'] == updated['requirementsView']['totalOccurrences']
    assert not {r['id'] for r in first['requirementsView']['requirements']} & {
        r['id'] for r in updated['requirementsView']['requirements']}
    for changed in (dict(body, source_sha256='0' * 64), dict(body, unexpected=True),
                    dict(body, selected_context=dict(kind='vdom', vdom='OTHER'))):
        with pytest.raises(projection.ProjectionError):
            projection.render_compact_projection_with_requirements(changed, inputs)
    for changed in (dict(inputs, source_sha256='0' * 64),
                    dict(inputs, component_decisions=dict(inputs['component_decisions'], identity={})),
                    dict(inputs, selected_context=dict(kind='vdom', vdom='OTHER'))):
        with pytest.raises(projection.ProjectionError):
            projection.render_compact_projection_with_requirements(body, changed)
