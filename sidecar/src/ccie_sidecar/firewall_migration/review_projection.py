"""Pure, offline display projection; consistency is not authenticity or authority.

Only owned labels, enum choices, digests and observed counts cross this boundary.
No original source, persistence, proposal history, resolution or execution lives here.
"""
import hashlib
import json

from . import assessment_v3 as v3, analysis_protocol as protocol

_FEATURES = tuple(v3._FEATURES)
_INSPECTION_PATHS = frozenset(v3.inspection._ROLES.values())
_RELEVANT_ROOTS = frozenset(path[0] for path in _INSPECTION_PATHS) | {'firewall', 'system', 'router', 'user'}
_MAX_PRIVATE_BYTES = 16 * 1024 * 1024
_MAX_PRIVATE_ROWS = 250000
_MAX_ASSESSMENT_BYTES = 512 * 1024 * 1024
_MAX_ASSESSMENT_ROWS = 6000000
_MAX_QUESTIONS = 1024
_MAX_OUTPUT_BYTES = 2 * 1024 * 1024
_MAX_REQUIREMENTS = 4096
_REQUIREMENT_ROW_BYTES = 1024
_REQUIREMENT_LABELS = {
    'exact_manager_domain_device_supported_release': 'Exact manager, domain, device and supported release',
    'ad_realm_exact_directory_target_group_user_ids_not_display_names': 'Exact directory realm and target group and user identifiers',
    'verified_source_target_directory_correspondence': 'Source and target directory correspondence evidence',
    'supported_user_ip_architecture_trust_reachability_cert_version_license': 'Supported user-IP architecture, trust, reachability, certificates and licensing',
    'unknown_stale_logout_ip_reuse_outage_behavior': 'Unknown and stale identity, logout, IP reuse and outage behavior',
    'nat_stage_shared_ip_multiuser_behavior': 'NAT stage, shared IP and multiuser behavior',
    'ipv6_identity_coverage': 'IPv6 identity coverage',
    'nested_directory_membership_evidence': 'Nested directory membership evidence',
    'correct_wrong_unknown_stale_identity_enforcement_evidence': 'Correct, wrong, unknown and stale identity enforcement evidence',
    'exact_target_release_device_api_capabilities_licenses': 'Exact target release, device, API capabilities and licenses',
    'source_release_defaults_effective_architecture_unresolved': 'Source release defaults and effective inspection architecture',
    'separate_human_replacement_mapping_approval': 'Separate human replacement mapping approval',
    'target_signature_category_application_ids_not_display_names': 'Exact target signature, category and application identifiers',
    'residual_vendor_nonequivalence': 'Residual vendor non-equivalence',
    'g4_positive_negative_encrypted_bypass_failure_live_evidence': 'Positive, negative, encrypted, bypass and failure live evidence',
    'file_malware_actions_order_failure': 'File and malware actions, order and failure behavior',
    'intrusion_actions_order_failure': 'Intrusion actions, order and failure behavior',
    'application_actions_order_failure': 'Application actions, order and failure behavior',
    'url_dns_actions_order_failure': 'URL and DNS actions, order and failure behavior',
    'tls_architecture_privacy_trust_failure_exclusions': 'TLS architecture, privacy, trust, failure behavior and exclusions',
}
_ERROR = 'Review projection unavailable.'
_COMPONENT_LABELS = dict(zip(v3._COMPONENTS, (
    'IPv4 address review', 'IPv6 address review', 'Service review', 'Schedule review',
    'Interface and route review', 'Access policy review', 'NAT review', 'Identity review', 'Inspection review')))
_QUESTION_LABELS = {
    ('nat', 'missing_nat_mode'): ('NAT mode declaration', 'An explicit source mode declaration is missing.'),
    ('identity', 'missing_identity_value'): ('Identity value declaration', 'An explicit identity value is missing.'),
    ('identity', 'missing_identity_relationship'): ('Identity relationship', 'A source relationship needs review.'),
    ('identity', 'relationship_requires_reimport'): ('Identity relationship reimport', 'Relationship material requires reimport.'),
    ('identity', 'directory_product_attestation'): ('Directory product declaration', 'A directory declaration is not product verification.'),
    ('inspection', 'missing_material_control'): ('Inspection control declaration', 'An explicit inspection control is missing.'),
    ('inspection', 'reference_unresolved'): ('Inspection relationship', 'A source relationship remains unresolved.'),
    ('inspection', 'reference_ambiguous'): ('Inspection relationship', 'A source relationship remains ambiguous.'),
    ('inspection', 'reference_missing'): ('Inspection relationship', 'Source relationship material is missing.'),
    ('inspection', 'unsupported_policy_inspection_semantics'): ('Inspection policy review', 'Policy inspection semantics remain unresolved.'),
    ('inspection', 'inspection_architecture_mismatch'): ('Inspection architecture review', 'Inspection architecture remains unresolved.'),
}
_COUNT_WARNING = 'Observed counts are unknown where source context or table classification is unresolved.'
_CLOSURE_WARNING = 'Dependency witnesses do not establish closure; missing reference facts remain unresolved.'
_REQUIREMENT_WARNING = 'Target and runtime requirements remain unverified; this view does not enumerate them.'
_CANDIDATE_RECORDED = 'unverified source candidate recorded'
_REASON = 'Recorded source dependency witness'


class ProjectionError(ValueError):
    """Fixed owned message only; never retain a failing source value or cause."""


def _private_budget(value, *, assessment=False):
    # Decoded-value traversal, not a JSON decode/RSS cap or security validator. Charge
    # conservatively before canonical encoding, validation copies or view allocation.
    remaining = _MAX_ASSESSMENT_BYTES if assessment else _MAX_PRIVATE_BYTES
    rows = _MAX_ASSESSMENT_ROWS if assessment else _MAX_PRIVATE_ROWS

    def visit(node, depth):
        nonlocal remaining, rows
        rows -= 1
        remaining -= 16
        if remaining < 0 or rows < 0 or depth > 32:
            raise ProjectionError(_ERROR)
        if type(node) is str:
            remaining -= 6 * len(node)
            if remaining < 0:
                raise ProjectionError(_ERROR)
        elif type(node) is int:
            # bit_length is a conservative decimal-byte charge without first
            # allocating a potentially enormous integer string.
            remaining -= max(1, node.bit_length())
            if remaining < 0:
                raise ProjectionError(_ERROR)
        elif type(node) is dict:
            if len(node) > rows:
                raise ProjectionError(_ERROR)
            for key, child in node.items():
                visit(key, depth + 1)
                visit(child, depth + 1)
        elif type(node) is list:
            if len(node) > rows:
                raise ProjectionError(_ERROR)
            for child in node:
                visit(child, depth + 1)

    visit(value, 0)


def _feature(path):
    # Source inventory classification, not semantic support. Frozen inventory's
    # classifier predates NAT6 and some inspection declaration paths. Reuse the
    # declaration-role catalog, not _PATHS (which also contains policy witnesses).
    if path in (('firewall', 'vip6'), ('firewall', 'vipgrp6'), ('firewall', 'ippool6')):
        return 'nat'
    if path in _INSPECTION_PATHS:
        return 'inspection'
    if path[:3] in tuple(('firewall', 'schedule', kind) for kind in ('recurring', 'onetime', 'group')):
        return 'schedules'
    return v3.a.n._feature(path)


def _contexts(record, feature, resource_contexts):
    # Different component decisions can bind the same unscoped inventory
    # differently. Only the owning feature's views can establish its count.
    components = {
        'network_objects': ('ipv4_addresses', 'ipv6_addresses'),
        'service_objects': ('protocol_services',), 'schedules': ('schedules',),
        'interfaces_zones': ('networking',), 'static_routes': ('networking',),
        'access_policies': ('policies',), 'nat': ('nat',),
        'identity': ('identity',), 'inspection': ('inspection',),
    }[feature]
    contexts = [view['effective_context'] for view in record['views'] if view['component'] in components]
    contexts.extend(resource_contexts.get((record['id'], feature), ()))
    if not contexts and 'table_id' in record:
        contexts.extend(resource_contexts.get((record['table_id'], feature), ()))
    # New slices have no inventory views; explicit source context remains a
    # source fact even when the feature is excluded and has no typed resource.
    return contexts or [record['source_context']]


def _discovered(body, tables, resource_contexts):
    selected = body['selected_context']
    counts = {feature: 0 for feature in (*_FEATURES, 'schedules')}
    seen = set()
    unknown = set()
    for table in tables.values():
        path = tuple(table['path'])
        feature = _feature(path)
        if feature is None:
            # Structural and scalar mode tables are not feature entries. Other
            # relevant unclassified tables cannot be passed off as zero coverage.
            if (path and path not in (('system', 'settings'),) and path[0] in _RELEVANT_ROOTS
                    and (table['source_context'] == selected or table['source_context']['kind'] in ('unresolved', 'global'))):
                unknown.update(counts)
            continue
        contexts = _contexts(table, feature, resource_contexts)
        if any(context['kind'] == 'unresolved' for context in contexts):
            unknown.add(feature)
    for item in body['inventory']['items']:
        if item['role'] != 'entry':
            continue
        table = tables[item['table_id']]
        feature = _feature(tuple(table['path']))
        if feature is None:
            continue
        contexts = _contexts(item, feature, resource_contexts)
        if any(context['kind'] == 'unresolved' for context in contexts) or any(
                context != contexts[0] for context in contexts):
            unknown.add(feature)
        elif feature == 'interfaces_zones' and selected['kind'] == 'vdom' and contexts[0]['kind'] == 'global':
            unknown.add(feature)
        elif contexts[0] == selected and (feature, item['id']) not in seen:
            seen.add((feature, item['id']))
            counts[feature] += 1
    for feature in unknown:
        counts[feature] = None
    return counts


def _dependencies(body, tables):
    paths = {item['id']: tuple(tables[item['table_id']]['path']) for item in body['inventory']['items']}
    pairs = set()

    def add(dependent, required):
        if required in _FEATURES and dependent != required:
            pairs.add((dependent, required))

    for resource in body['resources']:
        component, definition = resource['component'], resource['definition']
        if component == 'policies':
            # Display mapping of validated candidate locations only: no new name
            # resolution, inferred address dependency, or packet semantic claim.
            for reference in definition['references']:
                for candidate in reference['candidate_ids']:
                    add('access_policies', _feature(paths[candidate]))
            for intent in definition['intents']:
                if intent['category'] in ('nat', 'identity', 'inspection'):
                    add('access_policies', intent['category'])
        elif component == 'networking' and definition['kind'] == 'static_route' and definition['device_id']:
            add('static_routes', 'interfaces_zones')
        elif component == 'nat':
            if any(reference['role'] == 'extintf' for reference in definition['references']):
                add('nat', 'interfaces_zones')
        elif component in ('identity', 'inspection'):
            if paths[resource['item_id']] in v3.v2.pol._PATHS and definition['references']:
                add('access_policies', component)
    return [dict(dependent=dependent, required=required, reason=_REASON) for dependent, required in sorted(pairs)]


def _questions(body):
    answers = {}
    for component in body['components']:
        if component['decisions'] is not None:
            for record in component['decisions']['answers']:
                answer = record['answer']
                if 'question_id' in answer:
                    answers[(component['name'], answer['question_id'])] = answer
    result = []
    for question in body['questions']:
        title, reason = _QUESTION_LABELS[(question['component'], question['code'])]
        choices = list(question['choices'])
        if question['requires_reimport'] or question['code'] in (
                'reference_unresolved', 'reference_ambiguous', 'reference_missing',
                'unsupported_policy_inspection_semantics', 'inspection_architecture_mismatch'):
            kind = 'ambiguous'
        elif question['candidate_ids']:
            kind = 'relationship'
        elif choices:
            kind = 'enum-choice'
        else:
            kind = 'ambiguous'
        # IDs have already passed the existing relational validator; they are
        # opaque digests, never raw candidate/source identifiers or labels.
        row = dict(id=question['id'], component=question['component'], title=title, reason=reason,
                   kind=kind, choices=choices if kind == 'enum-choice' else [],
                   requiresReimport=question['requires_reimport'], answered=question['answered'])
        answer = answers.get((question['component'], question['id']))
        if question['answered'] and answer is not None:
            if answer.get('value') in choices and kind == 'enum-choice':
                row['displayAnswer'] = answer['value']
            elif answer.get('type') == 'identity_relationship' and kind == 'relationship':
                row['displayAnswer'] = _CANDIDATE_RECORDED
        result.append(row)
    return result


def _prepare(assessment, analysis_inputs):
    _private_budget(assessment, assessment=True)
    _private_budget(analysis_inputs)
    if type(analysis_inputs) is not dict or type(analysis_inputs.get('version')) is not int or analysis_inputs['version'] != 3:
        raise ProjectionError(_ERROR)
    # These are the existing parser/security validators, unchanged. Without an
    # owned original source they establish structural consistency only.
    v3.validate_assessment_v3(assessment)
    protocol.canonical_analysis_inputs(analysis_inputs)
    if any(analysis_inputs[key] != assessment[key] for key in ('source_sha256', 'selected_context', 'scope')):
        raise ProjectionError(_ERROR)
    if analysis_inputs['component_decisions'] != {c['name']: c['decisions'] for c in assessment['components']}:
        raise ProjectionError(_ERROR)
    # A conservative output reservation happens before any projected rows/indexes
    # are allocated. Never silently drop questions or known blockers to fit.
    question_count = len(assessment['questions'])
    if question_count > _MAX_QUESTIONS or 16384 + 1536 * question_count > _MAX_OUTPUT_BYTES:
        raise ProjectionError(_ERROR)
    return 16384 + 1536 * question_count


def _requirements(assessment):
    return [dict(id=row['id'], component=row['component'], family=row['family'],
                 label=_REQUIREMENT_LABELS[row['code']], status='UNVERIFIED')
            for row in assessment['requirements']]


def _project(assessment, prepared_binding=None):
    tables = {table['id']: table for table in assessment['inventory']['tables']}
    resource_contexts = {}
    for component in assessment['components']:
        if component['name'] not in ('nat', 'identity', 'inspection'):
            continue
        for table in component['tables']:
            feature = _feature(tuple(tables[table['table_id']]['path']))
            if feature == component['name']:
                resource_contexts.setdefault((table['table_id'], feature), []).append(table['effective_context'])
    for resource in assessment['resources']:
        definition = resource['definition']
        context = definition.get('effective_context')
        feature = _feature(tuple(tables[definition['table_id']]['path'])) if 'table_id' in definition else None
        if context is not None and feature == resource['component']:
            resource_contexts.setdefault((resource['item_id'], feature), []).append(context)
    discovered = _discovered(assessment, tables, resource_contexts)
    blocking_components = {issue['component'] for issue in assessment['issues'] if issue['blocking']}
    blockers = [_COMPONENT_LABELS[name] + ' has source blockers.'
                for name in v3._COMPONENTS if name in blocking_components]
    warnings = [_CLOSURE_WARNING]
    if assessment['requirements']:
        warnings.append(_REQUIREMENT_WARNING)
    if any(value is None for value in discovered.values()):
        warnings.append(_COUNT_WARNING)
    warnings.extend(dict.fromkeys(_QUESTION_LABELS[(q['component'], q['code'])][0] for q in assessment['questions']))
    return dict(
        assessmentView=dict(selected=list(assessment['scope']['selected']),
            approvedDependencies=list(assessment['scope']['approved_dependencies']),
            excluded=list(assessment['scope']['excluded']), discovered=discovered,
            blockers=blockers, questions=warnings, dependencies=_dependencies(assessment, tables)),
        questionsView=dict(binding=dict(prepared_binding) if prepared_binding is not None else dict(sourceSha256=assessment['source_sha256'],
            contextKey=hashlib.sha256(v3.a._canonical(assessment['selected_context'])).hexdigest(),
            assessmentDigest=v3.assessment_v3_digest(assessment)), questions=_questions(assessment)))


def render_projection(assessment, analysis_inputs):
    """Return two minimized JSON-compatible views or one fixed-message error.

    Does not authenticate an issuer/source, approve scope, verify target support,
    establish dependency closure, or confer authority on any review surface.
    """
    try:
        _prepare(assessment, analysis_inputs)
        return _project(assessment)
    except Exception:
        # Raise outside the handler so private validator exceptions are not
        # retained as __context__ (not merely hidden with ``from None``).
        pass
    raise ProjectionError(_ERROR)


def render_compact_projection_with_requirements(assessment, analysis_inputs):
    """Complete counted category summary, not a replacement for private records."""
    try:
        reservation = _prepare(assessment, analysis_inputs)
        groups = {}
        for row in assessment['requirements']:
            key = (row['component'], row['family'], row['code'], _REQUIREMENT_LABELS[row['code']])
            groups[key] = groups.get(key, 0) + 1
            if len(groups) > _MAX_REQUIREMENTS:
                raise ProjectionError(_ERROR)
        from .issues_report import project as project_issues
        issues_view, issues_reservation = project_issues(assessment, dict(
            sourceSha256=assessment['source_sha256'],
            contextKey=hashlib.sha256(v3.a._canonical(assessment['selected_context'])).hexdigest(),
            assessmentDigest=v3.assessment_v3_digest(assessment)))
        # Reserve all groups, findings, and individual questions before building views.
        if reservation + 1024 + _REQUIREMENT_ROW_BYTES * len(groups) + issues_reservation > _MAX_OUTPUT_BYTES:
            raise ProjectionError(_ERROR)
        # Reuse the exact validated digest already computed for issues_view.
        result = _project(assessment, issues_view['binding'])
        binding = result['questionsView']['binding']
        rows = []
        for (component, family, code, label), count in sorted(groups.items()):
            group_digest = hashlib.sha256(b'firewall-review-requirement-group-v1\x00' +
                v3.a._canonical([binding, component, family, code, label])).hexdigest()
            rows.append(dict(id='rg_' + group_digest, component=component, family=family,
                requirementCode=code, label=label, status='UNVERIFIED', occurrenceCount=count))
        result['requirementsView'] = dict(binding=dict(binding), requirements=rows,
            totalOccurrences=len(assessment['requirements']))
        result['issuesView'] = issues_view
        if len(json.dumps(result, ensure_ascii=True, separators=(',', ':')).encode('ascii')) > _MAX_OUTPUT_BYTES:
            raise ProjectionError(_ERROR)
        return result
    except Exception:
        pass
    raise ProjectionError(_ERROR)


def render_projection_with_requirements(assessment, analysis_inputs):
    """Return the legacy views plus bounded, read-only unverified requirements."""
    try:
        _private_budget(assessment)  # Preserve the legacy individual-row admission contract.
        reservation = _prepare(assessment, analysis_inputs)
        count = len(assessment['requirements'])
        # Reserve every row and the extra binding before rows or digest copies.
        if (count > _MAX_REQUIREMENTS
                or reservation + 1024 + _REQUIREMENT_ROW_BYTES * count > _MAX_OUTPUT_BYTES):
            raise ProjectionError(_ERROR)
        result = _project(assessment)
        result['requirementsView'] = dict(
            binding=dict(result['questionsView']['binding']), requirements=_requirements(assessment))
        return result
    except Exception:
        pass
    raise ProjectionError(_ERROR)
