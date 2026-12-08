"""Source-owned synthetic review capacity regression; no external fixtures."""
import hashlib
import json
import time

import pytest

from ccie_sidecar.firewall_migration import analysis_worker, assessment_v3 as v3, review_worker
from ccie_sidecar.firewall_migration.fortios import parse_config


def _report(interface_count, policy_count):
    interfaces = b''.join(
        f'edit port{i}\nset ip 192.0.2.1 255.255.255.0\nset type physical\nnext\n'.encode()
        for i in range(interface_count))
    directories = b''.join(
        f'edit directory{i}\nset server 192.0.2.2\nset cnid sAMAccountName\nset dn example\nnext\n'.encode()
        for i in range(99))
    source = (b'config vdom\nedit LAB\nconfig system interface\n' + interfaces +
              b'end\nconfig user ldap\n' + directories +
              b'end\nconfig user group\nedit group\nset member directory0\nnext\nend\nconfig firewall policy\n' +
              b''.join(f'edit {i}\nset groups group\nset utm-status disable\nset inspection-mode flow\nset profile-type single\nnext\n'.encode() for i in range(policy_count)) +
              b'end\nnext\nend\n')
    inputs = json.loads(review_worker.execute('prepare_initial_inputs', dict(
        context=dict(kind='vdom', vdom='LAB'), selected=list(v3._FEATURES),
        bindUnwrapped=True), [source]))
    body = analysis_worker._analysis(parse_config(source), inputs)
    encoded = json.dumps(body, separators=(',', ':')).encode()
    return source, body, inputs, encoded


@pytest.fixture(scope='module')
def large_report():
    return _report(2500, 1000)


@pytest.fixture(scope='module')
def candidate_report():
    return _report(1000, 400)


def test_large_source_owned_assessment_projects_every_question_and_requirement(large_report):
    source, body, inputs, encoded = large_report
    assert len(encoded) > 16 * 1024 * 1024
    assert body['source_sha256'] == hashlib.sha256(source).hexdigest()
    assert len(body['questions']) <= 1024, len(body['questions'])
    assert len(body['requirements']) > 4096
    before = hashlib.sha256(encoded).hexdigest()
    result = review_worker.execute('project_review', {'kind': 'assessment'},
                                  [encoded, json.dumps(inputs).encode()])
    view = json.loads(result)
    rows = view['requirementsView']['requirements']
    assert view['requirementsView']['totalOccurrences'] == len(body['requirements'])
    assert sum(row['occurrenceCount'] for row in rows) == len(body['requirements'])
    assert len(view['questionsView']['questions']) == len(body['questions'])
    assert all(row['id'].startswith('rg_') for row in rows)
    assert not {row['id'] for row in rows} & {row['id'] for row in body['requirements']}
    assert len(result) <= 2 * 1024 * 1024
    from ccie_sidecar.firewall_migration import review_projection as projection
    assert view['questionsView'] == projection.render_projection(body, inputs)['questionsView']
    with pytest.raises(projection.ProjectionError):
        projection.render_projection_with_requirements(body, inputs)
    print(f'synthetic bytes={len(encoded)} questions={len(body["questions"])} requirements={len(body["requirements"])} groups={len(rows)} projection={len(result)} sha256={before}')
    assert hashlib.sha256(json.dumps(body, separators=(',', ':')).encode()).hexdigest() == before


def test_large_source_owned_candidate_reassesses_and_rejects_stale_or_invalid_answer(candidate_report):
    from ccie_sidecar.firewall_migration import review_projection as projection
    source, body, inputs, encoded = candidate_report
    assert len(encoded) > 16 * 1024 * 1024
    question = next(q for q in body['questions'] if q['choices'] and not q['requires_reimport'])
    binding = projection.render_projection(body, inputs)['questionsView']['binding']
    proposal = dict(binding, questionId=question['id'], choice=question['choices'][0])
    started = time.monotonic()
    candidate = review_worker.execute('encode_candidate', {},
        [source, encoded, json.dumps(inputs).encode(), json.dumps([proposal]).encode()])
    print(f'synthetic candidate_seconds={time.monotonic() - started:.2f}', flush=True)
    assert len(candidate) <= 16 * 1024 * 1024
    reassessed = analysis_worker._analysis(parse_config(source), json.loads(candidate))
    v3.validate_assessment_v3(reassessed, original_source=parse_config(source))
    assert next(q for q in reassessed['questions'] if q['id'] == question['id'])['answered'] is True
    assert not reassessed['source_coverage_complete']
    assert all(not row['resolved'] for row in reassessed['requirements'])
    for change in ({'assessmentDigest': '0' * 64}, {'choice': 'not-an-enum-choice'}):
        with pytest.raises(review_worker.WorkerError):
            review_worker.execute('encode_candidate', {}, [source, encoded, json.dumps(inputs).encode(),
                json.dumps([dict(proposal, **change)]).encode()])
