"""Synthetic-only public encoder seam and existing v3 public pipeline."""
import copy
import hashlib
import json
from dataclasses import FrozenInstanceError, replace

import pytest

from ccie_sidecar.firewall_migration import assessment_v3 as v3, analysis_protocol as protocol
from ccie_sidecar.firewall_migration import identity, normalize as n, review_projection as projection
from ccie_sidecar.firewall_migration import question_candidate as qc
from ccie_sidecar.firewall_migration.fortios import parse_config

RAW = b'''config vdom
edit PRIVATE-CONTEXT-CANARY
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
CONTEXT = n.SourceScope('vdom', 'PRIVATE-CONTEXT-CANARY')


def fixture(decisions=None, raw=RAW, scope=None, **kwargs):
    parsed = parse_config(raw)
    if scope is None:
        scope = dict(version=1, kind='scope', selected=list(v3._FEATURES),
                     approved_dependencies=[], excluded=[])
    body = v3.build_assessment_v3(parsed, selected_scope=CONTEXT, scope=scope,
                                  identity_decisions=decisions, **kwargs)
    inputs = dict(version=3, kind='analysis_inputs', source_sha256=parsed.sha256,
                  selected_context=body['selected_context'], scope=body['scope'],
                  component_decisions={c['name']: c['decisions'] for c in body['components']})
    protocol.canonical_analysis_inputs(inputs)
    return body, inputs


def proposal(body, inputs, question, choice=None):
    binding = projection.render_projection(body, inputs)['questionsView']['binding']
    return dict(binding, questionId=question['id'],
                choice=question['choices'][0] if choice is None else choice)


def test_canonical_category_insertion_keeps_old_attestation():
    first, _ = fixture()
    q = next(q for q in first['questions'] if q['code'] == 'directory_product_attestation')
    old = identity.DirectoryAttestation(q['source_id'], 'active_directory')
    body, inputs = fixture(identity.IdentityDecisions(hashlib.sha256(RAW).hexdigest(),
                                                     directory_attestations=(old,)))
    q = next(q for q in body['questions'] if q['code'] == 'missing_identity_value')
    before = copy.deepcopy((body, inputs))
    # Reproduce why naive end-append fails the existing public control validator.
    canonical = v3._bucket('identity', identity.IdentityDecisions(body['source_sha256'],
        missing_values=(identity.MissingValueDecision(q['source_id'], q['field_name'], q['choices'][0]),),
        directory_attestations=(old,)), body['source_sha256'])
    bad_append = copy.deepcopy(inputs)
    bad_append['component_decisions']['identity']['answers'].append(canonical['answers'][0])
    with pytest.raises(protocol.ProtocolError):
        protocol.canonical_analysis_inputs(bad_append)
    result = qc.encode_candidate(RAW, body, inputs, [proposal(body, inputs, q)])
    candidate = json.loads(result.analysis_inputs_bytes)
    records = candidate['component_decisions']['identity']['answers']
    assert [r['answer']['type'] for r in records] == ['missing_identity_value', 'directory_attestation']
    assert records[-1] == inputs['component_decisions']['identity']['answers'][0]
    assert (body, inputs) == before
    assert result.sha256 == hashlib.sha256(result.analysis_inputs_bytes).hexdigest()
    assert protocol.canonical_analysis_inputs(candidate) == result.analysis_inputs_bytes


def reassess(encoded, raw=RAW):
    inputs = json.loads(encoded)
    typed = [v3._typed_decisions(name, inputs['component_decisions'][name], inputs['source_sha256'])
             for name in v3._COMPONENTS]
    keys = ('address_decisions', 'ipv6_decisions', 'service_decisions', 'schedule_decisions',
            'networking_decisions', 'policy_decisions', 'nat_decisions', 'identity_decisions',
            'inspection_decisions')
    body = v3.build_assessment_v3(parse_config(raw), selected_scope=CONTEXT, scope=inputs['scope'],
                                  **dict(zip(keys, typed)))
    v3.validate_assessment_v3(body, original_source=parse_config(raw))
    projection.render_projection(body, inputs)
    return body, inputs


def test_all_four_mappings_deterministic_private_immutable_pipeline():
    body, inputs = fixture()
    questions = [q for q in body['questions'] if q['choices'] and not q['requires_reimport']
                 and not q['candidate_ids']]
    assert {q['code'] for q in questions} == {
        'missing_nat_mode', 'missing_identity_value', 'directory_product_attestation',
        'missing_material_control'}
    rows = [proposal(body, inputs, q) for q in questions]
    candidate = qc.encode_candidate(RAW, body, inputs, rows)
    assert qc.encode_candidate(RAW, body, inputs, rows[::-1]) == candidate
    new, control = reassess(candidate.analysis_inputs_bytes)
    assert {q['id'] for q in questions} <= {q['id'] for q in new['questions'] if q['answered']}
    tags = {'missing_nat_mode': ('missing_mode', 'field_name'),
            'missing_identity_value': ('missing_identity_value', 'field_name'),
            'directory_product_attestation': ('directory_attestation', None),
            'missing_material_control': ('missing_control', 'field_code')}
    for q, row in zip(questions, rows):
        records = control['component_decisions'][q['component']]['answers']
        record = next(r for r in records if r['answer'].get('question_id') == q['id'])
        tag, field = tags[q['code']]
        expected = dict(type=tag, value=row['choice'], question_id=q['id'])
        if field:
            expected[field] = q['field_name']
        assert record['item_id'] == q['source_id']
        assert record['answer'] == expected
    assert control['scope'] == inputs['scope']
    assert control['selected_context'] == inputs['selected_context']
    assert all(control['component_decisions'][name] == inputs['component_decisions'][name]
               for name in v3._COMPONENTS[:6])
    assert protocol.canonical_analysis_inputs(control) == candidate.analysis_inputs_bytes
    assert candidate.sha256 == hashlib.sha256(candidate.analysis_inputs_bytes).hexdigest()
    assert 'PRIVATE-CONTEXT-CANARY' in candidate.analysis_inputs_bytes.decode()
    assert 'PRIVATE' not in repr(candidate)
    assert not hasattr(candidate, '__dict__')
    assert set(candidate.__slots__) == {'analysis_inputs_bytes', 'sha256'}
    assert RAW not in candidate.analysis_inputs_bytes
    with pytest.raises(FrozenInstanceError):
        candidate.sha256 = 'forged'
    assert new['source_coverage_complete'] is False
    assert all(not r['resolved'] for r in new['requirements'])
    assert all(c['assessment_only'] and not c['execution_admitted']
               and not c['effective_resolved'] for c in new['components'])
    assert new['components'][7]['target_binding_resolved'] is False
    assert new['components'][8]['effective_protection_resolved'] is False
    assert new['components'][8]['target_equivalence_resolved'] is False


def assert_rejected(raw, body, inputs, rows):
    with pytest.raises(qc.CandidateError) as caught:
        qc.encode_candidate(raw, body, inputs, rows)
    error = caught.value
    assert str(error) == 'Question candidate unavailable.'
    assert error.__cause__ is None and error.__context__ is None
    assert 'CANARY' not in repr(error)


@pytest.mark.parametrize('change', [
    lambda p: p.update(sourceSha256='0' * 64),
    lambda p: p.update(contextKey='0' * 64),
    lambda p: p.update(assessmentDigest='0' * 64),
    lambda p: p.update(questionId='0' * 64),
    lambda p: p.pop('questionId'),
    lambda p: p.update(choice=None),
    lambda p: p.update(choice=True),
    lambda p: p.update(choice='PRIVATE-CHOICE-CANARY'),
    lambda p: p.update(item_id='PRIVATE-OWNER-CANARY'),
    lambda p: p.update(field_name='PRIVATE-FIELD-CANARY'),
])
def test_stale_unmatched_and_closed_proposal_rejection(change):
    body, inputs = fixture()
    row = proposal(body, inputs, body['questions'][0])
    change(row)
    assert_rejected(RAW, body, inputs, [row])


@pytest.mark.parametrize('mode', ['empty', 'duplicate', 'null', 'tuple', 'missing', 'bool'])
def test_active_batch_only(mode):
    body, inputs = fixture()
    row = proposal(body, inputs, body['questions'][0])
    rows = {'empty': [], 'duplicate': [row, row], 'null': [None],
            'tuple': (row,), 'missing': None, 'bool': True}[mode]
    assert_rejected(RAW, body, inputs, rows)


@pytest.mark.parametrize('which', ['scope', 'context', 'decision', 'source', 'version'])
def test_exact_baseline_control_binding(which):
    body, inputs = fixture()
    rows = [proposal(body, inputs, body['questions'][0])]
    if which == 'scope':
        inputs['scope'] = dict(inputs['scope'], selected=[], excluded=list(v3._FEATURES))
    elif which == 'context':
        inputs['selected_context'] = dict(kind='vdom', vdom='PRIVATE-OTHER-CANARY')
    elif which == 'decision':
        inputs['component_decisions']['nat'] = dict(source_sha256=body['source_sha256'], answers=[])
    elif which == 'source':
        inputs['source_sha256'] = '0' * 64
    else:
        inputs['version'] = True
    assert_rejected(RAW, body, inputs, rows)


def test_answered_override_and_unknown_attestation_still_unverified():
    body, inputs = fixture()
    q = next(q for q in body['questions'] if q['code'] == 'directory_product_attestation')
    candidate = qc.encode_candidate(RAW, body, inputs, [proposal(body, inputs, q, 'unknown')])
    new, controls = reassess(candidate.analysis_inputs_bytes)
    answered = next(item for item in new['questions'] if item['id'] == q['id'])
    assert answered['answered']
    assert not new['components'][7]['target_binding_resolved']
    assert any(i['code'] == 'directory_product_not_verified' for i in new['issues'])
    assert all(not r['resolved'] for r in new['requirements'])
    assert_rejected(RAW, new, controls, [proposal(new, controls, answered, 'active_directory')])


def test_bytes_only_hash_before_parser_and_forged_explicit_source(monkeypatch):
    body, inputs = fixture()
    rows = [proposal(body, inputs, body['questions'][0])]
    called = []
    def bomb(*args, **kwargs):
        called.append(True)
        raise AssertionError('PRIVATE-HELPER-CANARY')
    with monkeypatch.context() as patch:
        patch.setattr(qc, 'parse_config', bomb)
        assert_rejected(RAW + b'\n', body, inputs, rows)
        assert_rejected(parse_config(RAW), body, inputs, rows)
        assert_rejected(bytearray(RAW), body, inputs, rows)
    assert called == []
    explicit = RAW.replace(b'config system settings\n', b'config system settings\nset central-nat disable\n')
    # A self-consistent absent-field body cannot override explicit owned bytes,
    # even when its supplied source digest and input binding are rewritten.
    forged = copy.deepcopy(body)
    forged['source_sha256'] = hashlib.sha256(explicit).hexdigest()
    controls = copy.deepcopy(inputs)
    controls['source_sha256'] = forged['source_sha256']
    rows[0]['sourceSha256'] = forged['source_sha256']
    assert_rejected(explicit, forged, controls, rows)


@pytest.mark.parametrize('which', ['source', 'batch', 'questions', 'nodes', 'private_bytes'])
def test_bounds_before_expensive_helpers(which, monkeypatch):
    body, inputs = fixture()
    rows = [proposal(body, inputs, body['questions'][0])]
    raw = RAW
    if which == 'source':
        monkeypatch.setattr(qc, '_MAX_SOURCE_BYTES', len(RAW) - 1)
    elif which == 'batch':
        rows *= 1025
    elif which == 'questions':
        body['questions'] *= 1025
    elif which == 'nodes':
        body['private'] = [None] * 250001
    else:
        body['private'] = 'PRIVATE-CANARY' * (16 * 1024 * 1024 // 6)
    called = []
    def bomb(*args, **kwargs):
        called.append(True)
        raise AssertionError('PRIVATE-HELPER-CANARY')
    monkeypatch.setattr(qc.hashlib, 'sha256', bomb)
    monkeypatch.setattr(qc, 'parse_config', bomb)
    monkeypatch.setattr(v3, 'validate_assessment_v3', bomb)
    monkeypatch.setattr(protocol, 'canonical_analysis_inputs', bomb)
    assert_rejected(raw, body, inputs, rows)
    assert called == []


def test_preserves_scope_control_records_and_opaque_zero_buckets():
    raw = RAW.split(b'\n', 2)[2][:-len(b'next\nend\n')]
    digest = hashlib.sha256(raw).hexdigest()
    selected = ['nat', 'identity']
    approved = ['inspection']
    scope = dict(version=1, kind='scope', selected=selected, approved_dependencies=approved,
                 excluded=[f for f in v3._FEATURES if f not in selected + approved])
    decisions = identity.IdentityDecisions(digest, CONTEXT)
    body, inputs = fixture(decisions, raw=raw, scope=scope, nat_decisions=v3.nat.NatDecisions(digest),
                           inspection_decisions=v3.inspection.InspectionDecisions(digest))
    q = next(q for q in body['questions'] if q['code'] == 'missing_identity_value')
    before = copy.deepcopy(inputs)
    result = qc.encode_candidate(raw, body, inputs, [proposal(body, inputs, q)])
    after = json.loads(result.analysis_inputs_bytes)
    assert inputs == before
    assert after['scope'] == scope
    assert after['selected_context'] == inputs['selected_context']
    for name in v3._COMPONENTS:
        if name != 'identity':
            assert after['component_decisions'][name] == before['component_decisions'][name]
    assert after['component_decisions']['nat']['answers'] == []
    assert after['component_decisions']['inspection']['answers'] == []
    assert after['component_decisions']['identity']['answers'][0] == before['component_decisions']['identity']['answers'][0]


@pytest.mark.parametrize('mode', ['relationship', 'reimport'])
def test_relationship_and_reimport_are_not_enum_answers(mode):
    extra = (b'config user adgrp\nedit directorygroup\nnext\nend\nconfig user fsso\nedit collector\n'
             b'set server 192.0.2.3\nnext\nend\n' if mode == 'relationship' else
             b'config user group\nedit broken\nset group-type firewall\nset member missing\nnext\nend\n')
    raw = RAW[:-len(b'next\nend\n')] + extra + b'next\nend\n'
    body, inputs = fixture(raw=raw)
    q = next(q for q in body['questions'] if q['code'] == (
        'missing_identity_relationship' if mode == 'relationship' else 'relationship_requires_reimport'))
    row = dict(projection.render_projection(body, inputs)['questionsView']['binding'],
               questionId=q['id'], choice='PRIVATE-CANDIDATE-CANARY')
    assert_rejected(raw, body, inputs, [row])


def test_modified_ast_body_cannot_override_actual_explicit_source():
    raw = RAW.replace(b'config system settings\n', b'config system settings\nset central-nat disable\n')
    parsed = parse_config(raw)
    def strip(node):
        return replace(node, children=tuple(strip(child) for child in node.children
                       if child.tokens[:2] != ('set', 'central-nat')))
    modified = replace(parsed, nodes=tuple(strip(node) for node in parsed.nodes))
    normal, _ = fixture(raw=raw)
    forged = v3._assemble(modified, CONTEXT, normal['scope'], (None,) * 9)
    # The internally consistent forged body remains admissible without original;
    # the encoder must supply the freshly parsed owned original to public validation.
    v3.validate_assessment_v3(forged)
    controls = dict(version=3, kind='analysis_inputs', source_sha256=parsed.sha256,
                    selected_context=forged['selected_context'], scope=forged['scope'],
                    component_decisions={c['name']: c['decisions'] for c in forged['components']})
    q = next(q for q in forged['questions'] if q['code'] == 'missing_nat_mode'
             and q['field_name'] == 'central-nat')
    assert_rejected(raw, forged, controls, [proposal(forged, controls, q, 'enable')])
    assert_rejected(modified, forged, controls, [proposal(forged, controls, q, 'enable')])


def test_output_ceiling_and_private_candidate_rejected(monkeypatch):
    body, inputs = fixture()
    rows = [proposal(body, inputs, body['questions'][0])]
    result = qc.encode_candidate(RAW, body, inputs, rows)
    assert_rejected(result, body, inputs, rows)
    monkeypatch.setattr(qc, '_MAX_CANDIDATE_BYTES', len(result.analysis_inputs_bytes) - 1)
    assert_rejected(RAW, body, inputs, rows)


def test_raw_validator_error_does_not_escape_or_chain(monkeypatch):
    body, inputs = fixture()
    rows = [proposal(body, inputs, body['questions'][0])]
    def fail(*args, **kwargs):
        raise ValueError('PRIVATE-VALIDATOR-CANARY')
    monkeypatch.setattr(v3, 'validate_assessment_v3', fail)
    assert_rejected(RAW, body, inputs, rows)
