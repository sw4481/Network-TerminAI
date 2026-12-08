"""Synthetic, offline requirements companion contract."""
import copy
import json
import socket

import pytest

import test_assessment_v3 as fixture
import test_normalize_identity as identity_fixture
from test_review_projection import inputs
from ccie_sidecar.firewall_migration import review_projection as projection


@pytest.fixture(autouse=True)
def no_network(monkeypatch):
    def deny(*args, **kwargs):
        pytest.fail('network forbidden')
    monkeypatch.setattr(socket.socket, 'connect', deny)
    monkeypatch.setattr(socket, 'create_connection', deny)


def render(body, value=None):
    # Exercise the actual old runtime until the companion exists, not an import failure.
    fn = getattr(projection, 'render_projection_with_requirements', projection.render_projection)
    return fn(body, inputs(body) if value is None else value)


def test_companion_preserves_old_views_and_lists_every_unverified_requirement():
    body = fixture.build()
    before = copy.deepcopy(body)
    old = projection.render_projection(body, inputs(body))
    result = render(body)
    assert set(result) == {'assessmentView', 'questionsView', 'requirementsView'}
    assert {key: result[key] for key in old} == old
    view = result['requirementsView']
    assert view['binding'] == old['questionsView']['binding']
    assert view['binding'] is not result['questionsView']['binding']
    assert len(view['requirements']) == len(body['requirements']) > 0
    for row, source in zip(view['requirements'], body['requirements']):
        assert set(row) == {'id', 'component', 'family', 'label', 'status'}
        assert row['id'] == source['id'] and len(row['id']) == 64
        assert row['component'] == source['component'] and row['family'] == source['family']
        assert row['status'] == 'UNVERIFIED' and source['resolved'] is False
        assert row['label'] and row['label'] != source['code']
    encoded = json.dumps(view)
    for private in ('CANARY', '192.0.2.10', '10.0.0.10', 'blue', 'source_id', 'span',
                    'candidate_ids', 'endpoint', 'resolved', 'code'):
        assert private not in encoded
    result['requirementsView']['binding']['sourceSha256'] = 'changed'
    assert result['questionsView']['binding'] == old['questionsView']['binding']
    assert body == before


def test_all_eight_families_use_fixed_owned_labels():
    extra = ''.join('config ' + path + '\nedit PRIVATE-OWNER-CANARY\nnext\nend\n'
                    for path in ('ips sensor', 'application list', 'webfilter profile',
                                 'dnsfilter profile', 'firewall ssl-ssh-profile'))
    body = fixture.project(fixture.source().replace(b'config antivirus profile',
                           extra.encode() + b'config antivirus profile'))
    rows = render(body)['requirementsView']['requirements']
    assert {r['family'] for r in rows} == {
        'identity', 'inspection', 'file_malware', 'intrusion', 'application', 'url_dns', 'tls', 'profile_group'}
    assert {r['label'] for r in rows} >= {
        'Exact manager, domain, device and supported release',
        'File and malware actions, order and failure behavior',
        'Intrusion actions, order and failure behavior',
        'Application actions, order and failure behavior',
        'URL and DNS actions, order and failure behavior',
        'TLS architecture, privacy, trust, failure behavior and exclusions'}
    assert 'CANARY' not in json.dumps(rows)
    by_code = {}
    for source, row in zip(body['requirements'], rows):
        by_code.setdefault(source['code'], set()).add(row['label'])
    assert all(len(labels) == 1 for labels in by_code.values())
    assert all(r['status'] == 'UNVERIFIED' for r in rows)


def test_requirements_and_info_are_not_source_blockers():
    body = fixture.project(fixture.wrap(identity_fixture.LDAP + identity_fixture.GROUP + identity_fixture.POLICY), ('identity',))
    assert body['requirements'] and not any(i['blocking'] for i in body['issues'])
    result = render(body)
    assert result['assessmentView']['blockers'] == []
    assert result['requirementsView']['requirements']


def test_known_empty_is_not_omitted_function_data():
    body = fixture.project(fixture.wrap('config firewall address\nedit a\nnext\nend\n'), ('network_objects',))
    assert body['requirements'] == []
    assert render(body)['requirementsView']['requirements'] == []
    del body['requirements']
    with pytest.raises(projection.ProjectionError):
        render(body)


@pytest.mark.parametrize('case', ['resolved', 'code', 'component', 'family', 'id', 'source_id', 'source', 'context', 'scope', *fixture.COMPONENTS])
def test_tampering_fails_without_private_exception_context(case):
    body = fixture.build()
    value = inputs(body)
    if case in ('resolved', 'code', 'component', 'family', 'id', 'source_id'):
        body['requirements'][0][case] = {
            'resolved': True,
            'code': 'ipv6_identity_coverage',
            'component': 'inspection',
            'family': 'tls',
            'id': '0' * 64,
            'source_id': next(r['item_id'] for r in body['resources']
                              if r['item_id'] != body['requirements'][0]['source_id']),
        }[case]
    elif case == 'source':
        value['source_sha256'] = '0' * 64
    elif case == 'context':
        value['selected_context']['vdom'] = 'PRIVATE-CANARY'
    elif case == 'scope':
        value['scope'] = fixture.scope(('nat',))
    else:
        value['component_decisions'][case] = dict(source_sha256=body['source_sha256'], answers=[])
    with pytest.raises(projection.ProjectionError) as error:
        render(body, value)
    assert str(error.value) == 'Review projection unavailable.'
    assert error.value.__context__ is error.value.__cause__ is None


@pytest.mark.parametrize('limit', ['bytes', 'rows'])
def test_new_budget_precedes_rows_and_digest_without_restricting_old_api(monkeypatch, limit):
    body = fixture.build()
    value = inputs(body)
    expected = projection.render_projection(body, value)
    if limit == 'bytes':
        monkeypatch.setattr(projection, '_MAX_OUTPUT_BYTES', 16384 + 1536 * len(body['questions']))
    else:
        monkeypatch.setattr(projection, '_MAX_REQUIREMENTS', 0, raising=False)
    assert projection.render_projection(body, value) == expected
    def bomb(*args, **kwargs):
        pytest.fail('row/digest allocation after exhausted budget')
    monkeypatch.setattr(projection, '_requirements', bomb, raising=False)
    monkeypatch.setattr(projection.v3, 'assessment_v3_digest', bomb)
    with pytest.raises(projection.ProjectionError):
        render(body, value)


@pytest.mark.parametrize('case', ['unknown_code', 'missing_inputs', 'large_assessment', 'large_inputs'])
def test_missing_unknown_or_oversize_private_data_fails_closed(case, monkeypatch):
    body = fixture.build()
    value = inputs(body)
    if case == 'unknown_code':
        body['requirements'][0]['code'] = 'PRIVATE-UNKNOWN-CANARY'
    elif case == 'missing_inputs':
        value = None
    else:
        target = body if case == 'large_assessment' else value
        target['PRIVATE-CANARY'] = 'X' * (3 * 1024 * 1024)
        def bomb(*args, **kwargs):
            pytest.fail('validation before oversize private input guard')
        monkeypatch.setattr(projection.v3, 'validate_assessment_v3', bomb)
    with pytest.raises(projection.ProjectionError) as error:
        projection.render_projection_with_requirements(body, value)
    assert str(error.value) == 'Review projection unavailable.'
    assert error.value.__context__ is error.value.__cause__ is None


@pytest.mark.parametrize('name', ['_MAX_PRIVATE_BYTES', '_MAX_PRIVATE_ROWS'])
def test_companion_keeps_private_input_guard(monkeypatch, name):
    body = fixture.build()
    monkeypatch.setattr(projection, name, 1)
    with pytest.raises(projection.ProjectionError):
        render(body)
