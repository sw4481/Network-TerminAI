"""Unanswered missing identity diagnostics cannot be downgraded or moved."""
from copy import deepcopy
import hashlib

import pytest

from ccie_sidecar.firewall_migration import assessment as a, identity
from ccie_sidecar.firewall_migration.fortios import parse_config
from test_assessment_v3 import module, project, wrap
from test_assessment_v3_review_regression import repair_summaries


def ldap_source(with_fsso=False):
    fragment = ('config user ldap\nedit l\nset type regular\nset server ENDPOINT-CANARY\n'
                'set cnid uid\nset dn DN-CANARY\nnext\nend\n')
    if with_fsso:
        fragment += 'config user fsso\nedit c\nset server COLLECTOR-CANARY\nnext\nend\n'
    return wrap(fragment)


def missing_issue(body):
    return next(q for q in body['issues'] if q['component'] == 'identity' and q['code'] == 'missing_identity_value')


def rehash(body, issue):
    issue['id'] = a._id('source_issue_v3', [body['source_sha256'], {k: v for k, v in issue.items() if k != 'id'}])


@pytest.mark.parametrize('case', ['nonblocking', 'owner_span', 'statement_span', 'wrong_owner',
                                  'duplicate_rehashed', 'extra_table_rehashed', 'ordinal_rehashed',
                                  'duplicate_id', 'removed', 'stale_id'])
def test_missing_identity_diagnostic_has_exact_blocking_owner_opener_and_count(case):
    body = project(ldap_source(), ('identity',))
    issue = missing_issue(body)
    owner = next(r for r in body['inventory']['items'] if r['id'] == issue['source_id'])
    assert issue['blocking'] is True and issue['span'] == owner['opener_span']
    if case in ('nonblocking', 'stale_id'):
        issue['blocking'] = False
        next(r for r in body['resources'] if r['component'] == 'identity')['definition']['declaration_complete'] = True
    elif case == 'owner_span':
        issue['span'] = deepcopy(owner['span'])
    elif case == 'statement_span':
        issue['span'] = deepcopy(next(r['span'] for r in body['inventory']['statements'] if r['parent_id'] == owner['id']))
    elif case == 'wrong_owner':
        issue['source_id'] = owner['table_id']
    elif case in ('duplicate_rehashed', 'extra_table_rehashed', 'duplicate_id'):
        extra = deepcopy(issue)
        if case == 'duplicate_rehashed':
            extra['occurrence'] = 1
        elif case == 'extra_table_rehashed':
            extra['source_id'] = owner['table_id']
        if case != 'duplicate_id':
            rehash(body, extra)
        body['issues'].append(extra)
    elif case == 'ordinal_rehashed':
        issue['occurrence'] = 97
    elif case == 'removed':
        body['issues'].remove(issue)
    if case not in ('stale_id', 'duplicate_id', 'removed'):
        rehash(body, issue)
    repair_summaries(body)
    if case in ('nonblocking', 'stale_id'):
        assert body['components'][7]['blocked'] is False and body['blocked'] is False
        assert any(q['code'] == 'missing_identity_value' and not q['answered'] for q in body['questions'])
    with pytest.raises(a.AssessmentError) as error:
        module().validate_assessment_v3(body)
    assert str(error.value) == 'Invalid source assessment.'
    assert error.value.__context__ is None


@pytest.mark.parametrize('with_fsso', [False, True])
def test_stable_missing_diagnostic_and_legitimate_nonblocking_observations(with_fsso):
    raw = ldap_source(with_fsso)
    body = project(raw, ('identity',))
    issue = missing_issue(body)
    assert issue['blocking'] is True
    assert body['components'][7]['blocked'] is True
    observations = [q for q in body['issues'] if q['component'] == 'identity' and q['code'] in (
        'directory_product_not_verified', 'live_user_ip_maps_unverified')]
    assert {q['code'] for q in observations} == ({'directory_product_not_verified', 'live_user_ip_maps_unverified'}
                                               if with_fsso else {'directory_product_not_verified'})
    assert all(q['blocking'] is False for q in observations)
    encoded = module().canonical_assessment_v3_bytes(body)
    assert module().load_assessment_v3(encoded, original_source=parse_config(raw)) == body


@pytest.mark.parametrize('attest', [False, True])
def test_operator_answer_removes_only_its_missing_blocker_and_keeps_ad_fsso_nonblocking(attest):
    raw = ldap_source(True)
    first = project(raw, ('identity',))
    owner = missing_issue(first)['source_id']
    decision = identity.IdentityDecisions(hashlib.sha256(raw).hexdigest(), missing_values=(
        identity.MissingValueDecision(owner, 'group-member-check', 'group-object'),),
        directory_attestations=(identity.DirectoryAttestation(owner, 'active_directory'),) if attest else ())
    body = project(raw, ('identity',), identity_decisions=decision)
    assert not any(q['code'] == 'missing_identity_value' for q in body['issues'])
    assert any(q['code'] == 'missing_identity_value' and q['answered'] for q in body['questions'])
    assert body['components'][7]['issue_ids'] and body['components'][7]['blocked'] is False
    observations = [q for q in body['issues'] if q['component'] == 'identity']
    assert {q['code'] for q in observations} == {'directory_product_not_verified', 'live_user_ip_maps_unverified'}
    assert all(q['blocking'] is False for q in observations)
    encoded = module().canonical_assessment_v3_bytes(body)
    assert b'CANARY' not in encoded
    assert module().load_assessment_v3(encoded, original_source=parse_config(raw)) == body


def test_two_missing_enums_have_two_stable_occurrences_not_an_extra_or_downgrade():
    raw = ldap_source().replace(b'set type regular\n', b'')
    body = project(raw, ('identity',))
    diagnostics = [q for q in body['issues'] if q['component'] == 'identity' and q['code'] == 'missing_identity_value']
    assert len(diagnostics) == 2 and [q['occurrence'] for q in diagnostics] == [0, 1]
    assert all(q['blocking'] for q in diagnostics)
    assert module().load_assessment_v3(module().canonical_assessment_v3_bytes(body), original_source=parse_config(raw)) == body
