"""Private, offline answer candidate encoding; not an execution capability.

The canonical bytes are private control data, never display/log/argv/env data.
Python types do not authenticate an issuer or confer authority; no heap-erasure
claim is made. No source AST, source bytes or assessment is retained in output.
"""
from dataclasses import dataclass, field, replace
import hashlib

from . import assessment_v3 as v3, analysis_protocol as protocol, review_projection as projection
from .fortios import MAX_SOURCE_BYTES, parse_config

_MAX_SOURCE_BYTES = min(MAX_SOURCE_BYTES, 16 * 1024 * 1024)
_MAX_CANDIDATE_BYTES = 16 * 1024 * 1024
_MAX_BATCH = 1024
_ERROR = 'Question candidate unavailable.'
_FIELDS = frozenset(('sourceSha256', 'contextKey', 'assessmentDigest', 'questionId', 'choice'))


@dataclass(frozen=True, slots=True, repr=False)
class QuestionCandidate:
    analysis_inputs_bytes: bytes = field(repr=False)
    sha256: str = field(repr=False)

    def __repr__(self):
        return '<QuestionCandidate private>'


class CandidateError(ValueError):
    """Owned fixed diagnostic, without private validator causes."""


def _encode(original_source, assessment, analysis_inputs, proposals):
    # Budgets precede hashing, parsing, validators and canonical/deep copies.
    if type(original_source) is not bytes or len(original_source) > _MAX_SOURCE_BYTES:
        raise CandidateError(_ERROR)
    if type(proposals) is not list or not 1 <= len(proposals) <= _MAX_BATCH:
        raise CandidateError(_ERROR)
    projection._private_budget(assessment, assessment=True)
    for value in (analysis_inputs, proposals):
        projection._private_budget(value)
    if (type(assessment) is not dict or assessment.keys() != v3._SCHEMA['properties'].keys()
            or type(assessment.get('questions')) is not list
            or len(assessment['questions']) > projection._MAX_QUESTIONS):
        raise CandidateError(_ERROR)
    for row in proposals:
        if type(row) is not dict or row.keys() != _FIELDS or any(type(v) is not str for v in row.values()):
            raise CandidateError(_ERROR)
    source_hash = hashlib.sha256(original_source).hexdigest()
    if (assessment.get('source_sha256') != source_hash or type(analysis_inputs) is not dict
            or analysis_inputs.get('source_sha256') != source_hash
            or any(row['sourceSha256'] != source_hash for row in proposals)):
        raise CandidateError(_ERROR)
    parsed = parse_config(original_source)
    v3.validate_assessment_v3(assessment, original_source=parsed)
    view = projection.render_projection(assessment, analysis_inputs)['questionsView']
    binding = view['binding']
    displayed = {q['id']: q for q in view['questions']}
    active = {}
    for row in proposals:
        qid = row['questionId']
        if (any(row[key] != value for key, value in binding.items()) or qid in active
                or qid not in displayed):
            raise CandidateError(_ERROR)
        q = displayed[qid]
        if (q['answered'] or q['requiresReimport'] or q['kind'] != 'enum-choice'
                or row['choice'] not in q['choices']):
            raise CandidateError(_ERROR)
        active[qid] = row['choice']
    buckets = analysis_inputs['component_decisions']
    typed = {name: v3._typed_decisions(name, buckets[name], source_hash) for name in v3._COMPONENTS}
    changed = set()
    for q in assessment['questions']:
        if q['id'] not in active:
            continue
        name, code, choice = q['component'], q['code'], active[q['id']]
        owner, field_name = q['source_id'], q['field_name']
        if q['answered'] or q['requires_reimport'] or q['candidate_ids'] or choice not in q['choices']:
            raise CandidateError(_ERROR)
        if (name, code) == ('nat', 'missing_nat_mode'):
            group, answer = 'missing_modes', v3.nat.MissingModeDecision(owner, field_name, choice)
            empty = v3.nat.NatDecisions
        elif (name, code) == ('identity', 'missing_identity_value'):
            group, answer = 'missing_values', v3.identity.MissingValueDecision(owner, field_name, choice)
            empty = v3.identity.IdentityDecisions
        elif (name, code) == ('identity', 'directory_product_attestation'):
            group, answer = 'directory_attestations', v3.identity.DirectoryAttestation(owner, choice)
            empty = v3.identity.IdentityDecisions
        elif (name, code) == ('inspection', 'missing_material_control'):
            group, answer = 'missing_values', v3.inspection.MissingInspectionValue(owner, field_name, choice)
            empty = v3.inspection.InspectionDecisions
        else:
            raise CandidateError(_ERROR)
        current = typed[name] if typed[name] is not None else empty(source_hash)
        typed[name] = replace(current, **{group: getattr(current, group) + (answer,)})
        changed.add(name)
    candidate_buckets = dict(buckets)
    for name in changed:
        candidate_buckets[name] = v3._bucket(name, typed[name], source_hash)
        # Category insertion is canonical; old contents/IDs/order are a subsequence.
        previous = iter(candidate_buckets[name]['answers'])
        if buckets[name] is not None:
            for old in buckets[name]['answers']:
                if not any(record == old for record in previous):
                    raise CandidateError(_ERROR)
    candidate = dict(analysis_inputs, component_decisions=candidate_buckets)
    projection._private_budget(candidate)
    encoded = protocol.canonical_analysis_inputs(candidate)
    if len(encoded) > _MAX_CANDIDATE_BYTES:
        raise CandidateError(_ERROR)
    kwargs = dict(zip(('address_decisions', 'ipv6_decisions', 'service_decisions', 'schedule_decisions',
                      'networking_decisions', 'policy_decisions', 'nat_decisions', 'identity_decisions',
                      'inspection_decisions'), (typed[name] for name in v3._COMPONENTS)))
    reassessed = v3.build_assessment_v3(parsed, selected_scope=v3.a._scope(candidate['selected_context']),
                                      scope=candidate['scope'], **kwargs)
    v3.validate_assessment_v3(reassessed, original_source=parsed)
    projection.render_projection(reassessed, candidate)
    answered = {q['id'] for q in reassessed['questions'] if q['answered']}
    if not active.keys() <= answered:
        raise CandidateError(_ERROR)
    # Public validation enforces closed flags; explicitly retain non-admission here.
    for body in (reassessed, *reassessed['components']):
        if not body['assessment_only'] or any(body[key] for key in (
                'effective_resolved', 'absolute_resolved', 'execution_admitted')):
            raise CandidateError(_ERROR)
    if reassessed['source_coverage_complete'] or any(r['resolved'] for r in reassessed['requirements']):
        raise CandidateError(_ERROR)
    return QuestionCandidate(encoded, hashlib.sha256(encoded).hexdigest())


def encode_candidate(original_source, assessment, analysis_inputs, proposals):
    """Encode active enum proposals against owned bytes and their exact baseline.

    Fold history/clears upstream. No scope edits, caller-selected owners, native
    artifacts, publication, approvals, jobs or execution are accepted or produced.
    """
    try:
        return _encode(original_source, assessment, analysis_inputs, proposals)
    except Exception:
        pass
    # Outside the handler: not even a hidden private exception context is retained.
    raise CandidateError(_ERROR)
