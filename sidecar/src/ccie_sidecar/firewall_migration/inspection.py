"""Bounded OFFLINE inspection facts; never an effective-protection converter.

Only owned immutable allowlisted records escape. Parser/inventory/name indexes are
transient. No serializer, certificate traversal, target lookup or approval lives here.
"""
from collections import defaultdict
from dataclasses import dataclass, field, replace

from .fortios import ParsedConfig, Span
from .normalize import (
    NormalizationError, SourceDecisions, SourceScope, _identity, _inputs,
    _inventory, _scope_mutations,
)

MAX_REFERENCES = 500_000  # operands AND candidate edges; charged before allocation
MAX_DECISIONS = 100_000
MAX_GENERATED = 100_000  # combined questions, issues, requirements and virtual fields
MAX_OUTPUT_FACTS = 100_000
MAX_ACCOUNTING = 1_000_000
MAX_OUTPUT_RECORDS = 2_000_000


class InspectionError(ValueError):
    """Fixed diagnostic codes only; callers must not capture traceback locals."""

    def __init__(self, code):
        self.code = code
        super().__init__(f'Invalid inspection assessment ({code}).')


@dataclass(frozen=True, slots=True)
class MissingInspectionValue:
    item_id: str = field(repr=False)
    field_code: str
    value: str = field(repr=False)


@dataclass(frozen=True, slots=True)
class InspectionDecisions:
    source_sha256: str = field(repr=False)
    unscoped_binding: SourceScope | None = field(default=None, repr=False)
    missing_values: tuple[MissingInspectionValue, ...] = field(default=(), repr=False)


@dataclass(frozen=True, slots=True)
class InspectionField:
    field_id: str = field(repr=False)
    code: str | None  # unknown names are never retained
    span: Span
    disposition: str
    provenance: str = 'EXPLICIT'


@dataclass(frozen=True, slots=True)
class InspectionFact:
    code: str
    value: str = field(repr=False)  # fixed enum only, not source labels/operands
    span: Span
    provenance: str = 'EXPLICIT'


@dataclass(frozen=True, slots=True)
class InspectionReference:
    reference_id: str = field(repr=False)
    role: str
    namespace: tuple[str, ...]
    candidate_ids: tuple[str, ...] = field(repr=False)
    state: str
    span: Span
    provenance: str = 'EXPLICIT'


@dataclass(frozen=True, slots=True)
class InspectionTable:
    table_id: str = field(repr=False)
    kind: str
    source_scope: SourceScope = field(repr=False)
    effective_scope: SourceScope = field(repr=False)
    scope_provenance: str
    span: Span
    fields: tuple[InspectionField, ...] = field(repr=False)


@dataclass(frozen=True, slots=True)
class InspectionResource:
    item_id: str = field(repr=False)
    table_id: str = field(repr=False)
    kind: str
    order: int  # declaration order within this table, NOT effective precedence
    source_scope: SourceScope = field(repr=False)
    effective_scope: SourceScope = field(repr=False)
    scope_provenance: str
    span: Span
    fields: tuple[InspectionField, ...] = field(repr=False)
    facts: tuple[InspectionFact, ...] = field(repr=False)
    references: tuple[InspectionReference, ...] = field(repr=False)
    declaration_complete: bool
    disposition: str


@dataclass(frozen=True, slots=True)
class InspectionIssue:
    code: str
    source_id: str = field(repr=False)
    span: Span
    blocking: bool = True


@dataclass(frozen=True, slots=True)
class InspectionQuestion:
    question_id: str = field(repr=False)
    item_id: str = field(repr=False)
    code: str
    field_code: str | None
    span: Span
    choices: tuple[str, ...] = ()
    candidate_ids: tuple[str, ...] = field(default=(), repr=False)
    answered: bool = False
    requires_reimport: bool = False


@dataclass(frozen=True, slots=True)
class InspectionRequirement:
    item_id: str = field(repr=False)
    family: str
    code: str
    span: Span
    resolved: bool = field(default=False, init=False)


@dataclass(frozen=True, slots=True)
class InspectionAssessment:
    source_sha256: str = field(repr=False)
    selected_scope: SourceScope = field(repr=False)
    tables: tuple[InspectionTable, ...] = field(repr=False)
    resources: tuple[InspectionResource, ...] = field(repr=False)
    issues: tuple[InspectionIssue, ...] = field(repr=False)
    questions: tuple[InspectionQuestion, ...] = field(repr=False)
    requirements: tuple[InspectionRequirement, ...] = field(repr=False)
    explicit_facts_complete: bool  # only this slice's declarations/control locations
    assessment_only: bool = field(default=True, init=False)
    effective_protection_resolved: bool = field(default=False, init=False)
    target_equivalence_resolved: bool = field(default=False, init=False)


_ROLES = {
    'profile-group': ('firewall', 'profile-group'),
    'av-profile': ('antivirus', 'profile'),
    'ips-sensor': ('ips', 'sensor'),
    'webfilter-profile': ('webfilter', 'profile'),
    'dnsfilter-profile': ('dnsfilter', 'profile'),
    'application-list': ('application', 'list'),
    'ssl-ssh-profile': ('firewall', 'ssl-ssh-profile'),
}
_PATHS = {path: role for role, path in _ROLES.items()}
_PATHS.update({('firewall', 'policy'): 'ipv4_policy', ('firewall', 'policy6'): 'ipv6_policy'})
# Recognized roots for opaque inspection-presence accounting, NOT modeled grammar.
_PATHS.update({('firewall', 'proxy-policy'): 'unsupported_policy',
               ('firewall', 'local-in-policy'): 'unsupported_policy'})
_CONTROLS = {
    'utm-status': ('enable', 'disable'),
    'inspection-mode': ('flow', 'proxy'),
    'profile-type': ('single', 'group'),
}
_POLICY_ENUMS = dict(_CONTROLS, status=('enable', 'disable'))
_EXTRA_ROLES = frozenset((
    'profile-protocol-options', 'protocol-options', 'video-filter-profile',
    'voip-profile', 'file-filter-profile', 'icap-profile', 'emailfilter-profile',
    'waf-profile', 'ssh-filter-profile', 'casb-profile', 'dlp-sensor', 'dlp-profile',
    'virtual-patch-profile', 'diameter-filter-profile', 'sctp-filter-profile',
    'gtp-profile', 'mms-profile', 'spamfilter-profile', 'cifs-profile',
    'ips-voip-filter', 'videofilter-profile',
))
# Presence accounting only. Semantics remain with their respective slices.
_OTHER_POLICY = frozenset((
    'name', 'comments', 'action', 'srcintf', 'dstintf', 'srcaddr', 'dstaddr',
    'srcaddr6', 'dstaddr6', 'service', 'schedule', 'logtraffic', 'logtraffic-start',
    'nat', 'ippool', 'poolname', 'groups', 'fsso-groups', 'users', 'fsso',
    'fsso-agent-for-ntlm', 'rsso', 'identity-based', 'identity-based-policy',
    'auth-path', 'auth-cert', 'ntlm', 'disclaimer', 'guest-group',
    # FortiOS 7.6.0 firewall-policy CLI: finite matching selectors only; not
    # a prefix allowlist, value validation, or a claim about effective matching.
    'internet-service', 'internet-service-name',
    'srcaddr-negate', 'dstaddr-negate', 'service-negate',
))
_FAMILY = {
    'av-profile': 'file_malware', 'ips-sensor': 'intrusion',
    'application-list': 'application', 'webfilter-profile': 'url_dns',
    'dnsfilter-profile': 'url_dns', 'ssl-ssh-profile': 'tls',
    'profile-group': 'profile_group',
}
_COMMON_REQUIREMENTS = (
    'exact_target_release_device_api_capabilities_licenses',
    'source_release_defaults_effective_architecture_unresolved',
    'separate_human_replacement_mapping_approval',
    'target_signature_category_application_ids_not_display_names',
    'residual_vendor_nonequivalence',
    'g4_positive_negative_encrypted_bypass_failure_live_evidence',
)


def assess_inspection(parsed: ParsedConfig, *, selected_scope: SourceScope, scope: dict,
                      decisions: InspectionDecisions | None = None) -> InspectionAssessment:
    """Observe exact explicit controls/references, never infer defaults/equivalence.

    A located reference proves a declaration location only. No target body, G2/G4
    readiness, category coverage or certificate/trust assertion can be derived.
    """
    if decisions is not None and type(decisions) is not InspectionDecisions:
        raise InspectionError('invalid_decision')
    binding = decisions.unscoped_binding if decisions else None
    try:
        selection = _inputs(parsed, selected_scope, scope,
                            SourceDecisions(decisions.source_sha256, binding) if decisions else None)
        if binding is not None and binding != selected_scope:
            raise InspectionError('invalid_decision')
        tables, items = _inventory(parsed, binding)
    except NormalizationError as exc:
        # Do not forward arbitrary source-bearing exception text or cause chains.
        code = exc.code if exc.code in ('assessment_limit', 'stale_decision', 'invalid_decision',
            'invalid_input', 'invalid_scope', 'ambiguous_source_context') else 'invalid_input'
        raise InspectionError(code) from None
    answers = {}
    if decisions:
        if type(decisions.missing_values) is not tuple or len(decisions.missing_values) > MAX_DECISIONS:
            raise InspectionError('invalid_decision')
        for answer in decisions.missing_values:
            if (type(answer) is not MissingInspectionValue or type(answer.item_id) is not str
                    or type(answer.field_code) is not str or type(answer.value) is not str
                    or answer.field_code not in _CONTROLS
                    or answer.value not in _CONTROLS[answer.field_code]
                    or (answer.item_id, answer.field_code) in answers):
                raise InspectionError('invalid_decision')
            answers[(answer.item_id, answer.field_code)] = answer.value

    counts = defaultdict(int)

    def charge(category, amount, limit):
        if counts[category] + amount > limit:
            raise InspectionError('assessment_limit')
        counts[category] += amount

    def output():
        charge('records', 1, MAX_OUTPUT_RECORDS)

    issues, questions, requirements, resources, owned_tables = [], [], [], [], []

    def issue(code, owner, span):
        charge('generated', 1, MAX_GENERATED)
        output()
        issues.append(InspectionIssue(code, owner, span))

    def question(owner, code, field_code, span, *, choices=(), candidates=(), answered=False):
        charge('generated', 1, MAX_GENERATED)
        output()
        questions.append(InspectionQuestion(f'{owner}:q:{len(questions)}', owner, code,
                         field_code, span, choices, candidates, answered,
                         code != 'missing_material_control' or not choices))

    def accounting(owner, code, span, disposition, provenance='EXPLICIT'):
        charge('accounting', 1, MAX_ACCOUNTING)
        output()
        return InspectionField(f'{owner}:f:{counts["accounting"]}', code, span, disposition, provenance)

    def fact(code, value, span, provenance='EXPLICIT'):
        charge('facts', 1, MAX_OUTPUT_FACTS)
        output()
        return InspectionFact(code, value, span, provenance)

    by_table = {t.table_id: t for t in tables}
    active = set(selection.selected + selection.approved_dependencies)
    inspection_selected = 'inspection' in active
    access_selected = 'access_policies' in active
    relevant_scope = lambda s: s == selected_scope or s.kind == 'unresolved'

    def policy_intent(item):
        return any(f.name in _CONTROLS or f.name in _ROLES or f.name in _EXTRA_ROLES
                   or (f.node.kind == 'config' and f.node.tokens[1:] == ('inspection',))
                   for f in item.fields)

    policy_ids = {i.item_id for i in items
        if relevant_scope(i.effective_scope)
        and _PATHS.get(by_table[i.table_id].path, '').endswith('_policy')
        and (inspection_selected or access_selected)
        and (inspection_selected or policy_intent(i))}
    observing = inspection_selected or bool(policy_ids)
    index = defaultdict(list)
    table_counts = defaultdict(int)
    uncertain = set()
    for t in tables:
        if t.path in _PATHS and relevant_scope(t.effective_scope):
            table_counts[(t.effective_scope, t.path)] += 1
            if t.fields:
                uncertain.add((t.effective_scope, t.path))
    for i in items:
        path = by_table[i.table_id].path
        if path in _PATHS and relevant_scope(i.effective_scope):
            index[(i.effective_scope, path, i.key)].append(i.item_id)
    observed_ids = set(policy_ids)
    observed_tables = {(i.effective_scope, by_table[i.table_id].path)
                       for i in items if i.item_id in policy_ids}
    charged_references = set()
    if inspection_selected:
        observed_ids.update(i.item_id for i in items
                            if relevant_scope(i.effective_scope)
                            and by_table[i.table_id].path in _ROLES.values())
        observed_tables.update((t.effective_scope, t.path) for t in tables
                               if relevant_scope(t.effective_scope) and t.path in _ROLES.values())
    else:
        def observe_references(item, roles):
            # Fixed two-level closure: retained policy -> group -> six independent
            # profile roles. Never recurse group-to-group or inspect certificates.
            for f in item.fields:
                if f.name not in roles or f.node.kind != 'statement':
                    continue
                node = f.node
                charge('references', max(1, len(node.tokens) - 2), MAX_REFERENCES)
                charged_references.add(id(node))
                namespace = roles[f.name]
                observed_tables.add((item.effective_scope, namespace))
                if len(node.tokens) != 3 or node.tokens[0] != 'set':
                    continue
                candidates = index.get((item.effective_scope, namespace, node.tokens[2]), ())
                charge('references', len(candidates), MAX_REFERENCES)
                observed_ids.update(candidates)

        for item in items:
            if item.item_id in policy_ids and _PATHS[by_table[item.table_id].path] != 'unsupported_policy':
                observe_references(item, _ROLES)
        group_roles = {k: v for k, v in _ROLES.items() if k != 'profile-group'}
        for item in items:
            if item.item_id in observed_ids and by_table[item.table_id].path == _ROLES['profile-group']:
                observe_references(item, group_roles)
    # Wrapper-level mutations poison this slice, not unrelated feature selections.
    scope_uncertain = False
    if observing:
        for node, code in _scope_mutations(parsed, selected_scope):
            scope_uncertain = True
            issue(code, _identity(parsed, node, ()), node.span)
        for t in tables:
            if (t.effective_scope, t.path) not in observed_tables:
                continue
            output()
            fs = []
            for f in t.fields:
                fs.append(accounting(t.table_id, None, f.node.span, 'unsupported_subtree'
                                     if f.node.kind == 'config' else 'unsupported_material'))
                issue('unresolved_table_semantics', t.table_id, f.node.span)
            owned_tables.append(InspectionTable(t.table_id, _PATHS[t.path], t.source_scope,
                t.effective_scope, t.scope_provenance, t.node.span, tuple(fs)))
            if t.effective_scope.kind == 'unresolved':
                issue('unresolved_scope', t.table_id, t.node.span)
            if table_counts[(t.effective_scope, t.path)] > 1:
                issue('duplicate_table_context', t.table_id, t.node.span)

    order = defaultdict(int)
    used_answers = set()
    for item in items:
        path = by_table[item.table_id].path
        order[item.table_id] += 1
        if item.item_id not in observed_ids:
            continue
        kind = _PATHS[path]
        is_policy = kind.endswith('_policy')
        unsupported_policy = kind == 'unsupported_policy'
        owner, span = item.item_id, item.node.span
        start_issues = len(issues)
        if item.effective_scope.kind == 'unresolved':
            issue('unresolved_scope', owner, span)
        own_candidates = index[(item.effective_scope, path, item.key)]
        stable = (not scope_uncertain and item.effective_scope == selected_scope
                  and len(own_candidates) == 1 and (item.effective_scope, path) not in uncertain
                  and table_counts[(item.effective_scope, path)] == 1)
        if not stable:
            issue('uncertain_declaration_context', owner, span)
        if not item.key:
            issue('invalid_declaration_name', owner, span)
        if len(own_candidates) > 1:
            issue('duplicate_declaration', owner, span)
        if is_policy and not inspection_selected:
            issue('unselected_inspection_dependency', owner, span)
        if unsupported_policy:
            issue('unsupported_policy_inspection_semantics', owner, span)
            question(owner, 'unsupported_policy_inspection_semantics', None, span)
        # One explicit leaf only: the cited 7.6.4 CLI path/enum, not a default,
        # effective architecture proof, or certification of the source's build.
        av_leaf = kind == 'av-profile' and parsed.version == '7.6.4'
        allowed_enums = ({} if unsupported_policy else _POLICY_ENUMS) if is_policy else (
            {'feature-set': ('flow', 'proxy')} if av_leaf else {})
        allowed_roles = ({} if unsupported_policy else _ROLES) if is_policy else (
            {k: v for k, v in _ROLES.items() if k != 'profile-group'} if kind == 'profile-group' else {})
        occurrences = defaultdict(int)
        for f in item.fields:
            if f.name in allowed_enums or f.name in allowed_roles:
                occurrences[f.name] += 1
        fs, facts, refs = [], [], []
        for f in item.fields:
            node, name = f.node, f.name
            known = name if name in allowed_enums or name in allowed_roles or name in _EXTRA_ROLES else None
            fid = _identity(parsed, node, path)
            if unsupported_policy:
                # Presence/span only: recognizing a role spelling does not admit
                # this policy grammar, reference operands, or any effective facts.
                if name in _ROLES:
                    charge('references', max(1, len(node.tokens) - 2), MAX_REFERENCES)
                fs.append(accounting(owner, None, node.span, 'unsupported_subtree'
                                     if node.kind == 'config' else 'unsupported_policy_material'))
                continue
            if node.kind == 'config':
                # Opaque subtree coverage includes ALL descendants by byte span;
                # no recursive converter and no inspection of certificate bodies.
                fs.append(accounting(owner, known, node.span, 'unsupported_subtree'))
                issue('unsupported_nested_material', owner, node.span)
                continue
            if is_policy and name in _OTHER_POLICY:
                fs.append(accounting(owner, None, node.span, 'other_slice'))
                continue
            if name in _EXTRA_ROLES or (kind == 'profile-group' and name == 'profile-group'):
                fs.append(accounting(owner, known, node.span, 'unsupported_material'))
                issue('unsupported_protection_role', owner, node.span)
                continue
            if name not in allowed_enums and name not in allowed_roles:
                fs.append(accounting(owner, None, node.span, 'unsupported_material'))
                issue('unsupported_material_field', owner, node.span)
                continue
            valid_set = node.kind == 'statement' and len(node.tokens) == 3 and node.tokens[0] == 'set'
            duplicate = occurrences[name] > 1
            fs.append(accounting(owner, name, node.span,
                                 'literal' if valid_set and not duplicate else 'unresolved'))
            if duplicate:
                issue('duplicate_field', owner, node.span)
            if not valid_set:
                issue('unresolved_field_mutation', owner, node.span)
            valid = valid_set and not duplicate
            if name in allowed_enums:
                if valid and node.tokens[2] in allowed_enums[name]:
                    facts.append(fact(name, node.tokens[2], node.span,
                                      'EXPLICIT_FORTIOS_7_6_4_CLI' if av_leaf else 'EXPLICIT'))
                elif valid:
                    issue('invalid_literal', owner, node.span)
                continue
            # Charge even malformed multi-operand refs before doing any expansion.
            candidates = index.get((item.effective_scope, allowed_roles[name], node.tokens[2]), ()) if valid_set else ()
            if id(node) not in charged_references:
                charge('references', max(1, len(node.tokens) - 2), MAX_REFERENCES)
                charge('references', len(candidates), MAX_REFERENCES)
            if not valid or not stable:
                state = 'unresolved'
            elif len(candidates) > 1:
                state = 'ambiguous'
            elif not candidates:
                state = 'missing'
            elif ((item.effective_scope, allowed_roles[name]) in uncertain
                  or table_counts[(item.effective_scope, allowed_roles[name])] != 1):
                state = 'unresolved'
            else:
                state = 'located'
            candidate_ids = tuple(candidates)  # shared with question; edges allocated only once
            output()
            refs.append(InspectionReference(fid, name, allowed_roles[name], candidate_ids, state, node.span))
            if state != 'located':
                issue('reference_' + state, owner, node.span)
                question(owner, 'reference_' + state, name, node.span, candidates=candidate_ids)
        if is_policy and not unsupported_policy:
            for name, choices in _CONTROLS.items():
                if name in occurrences:
                    continue  # explicit unset/duplicate/invalid is NEVER missing
                key = (owner, name)
                answered = key in answers and stable
                question(owner, 'missing_material_control', name, span,
                         choices=choices if stable else (), answered=answered)
                charge('generated', 1, MAX_GENERATED)
                fs.append(accounting(owner, name, span, 'operator_literal' if answered else 'missing',
                                     'OPERATOR' if answered else 'UNKNOWN'))
                if answered:
                    used_answers.add(key)
                    facts.append(fact(name, answers[key], span, 'OPERATOR'))
                else:
                    issue('missing_material_control', owner, span)
            values = {f.code: f.value for f in facts}
            observed_roles = {r.role for r in refs}
            if (('profile-group' in observed_roles and observed_roles - {'profile-group'})
                    or (values.get('profile-type') == 'single' and 'profile-group' in observed_roles)
                    or (values.get('profile-type') == 'group' and observed_roles - {'profile-group'})):
                issue('contradictory_profile_architecture', owner, span)
        families = {_FAMILY[r.role] for r in refs}
        if unsupported_policy:
            families.update(_FAMILY[f.name] for f in item.fields if f.name in _ROLES)
        if kind in _FAMILY:
            families.add(_FAMILY[kind])
        if is_policy:
            families.add('inspection')
        for family in sorted(families):
            family_codes = _COMMON_REQUIREMENTS
            if family in ('file_malware', 'intrusion', 'application', 'url_dns'):
                family_codes += (family + '_actions_order_failure',)
            elif family == 'tls':
                family_codes += ('tls_architecture_privacy_trust_failure_exclusions',)
            for code in family_codes:
                charge('generated', 1, MAX_GENERATED)
                output()
                requirements.append(InspectionRequirement(owner, family, code, span))
        output()
        resources.append(InspectionResource(owner, item.table_id, kind, order[item.table_id],
            item.source_scope, item.effective_scope, item.scope_provenance, span,
            tuple(fs), tuple(facts), tuple(refs), len(issues) == start_issues,
            'selected' if inspection_selected else 'dependency_observation_only'))
    by_resource = {r.item_id: r for r in resources}
    for position, resource in enumerate(resources):
        if resource.kind not in ('ipv4_policy', 'ipv6_policy'):
            continue
        mode = next((f.value for f in resource.facts if f.code == 'inspection-mode'), None)
        if mode is None:
            continue
        mismatch = False
        for ref in resource.references:
            if ref.state != 'located':
                continue
            target = by_resource.get(ref.candidate_ids[0])
            if target is None:
                continue
            # At most one group hop; group members are independent roles, not
            # a union, recursive graph or strongest-wins engine selection.
            av_refs = (ref,) if ref.role == 'av-profile' else (
                target.references if ref.role == 'profile-group' else ())
            for av_ref in av_refs:
                if av_ref.role != 'av-profile' or av_ref.state != 'located':
                    continue
                av = by_resource.get(av_ref.candidate_ids[0])
                feature_set = next((f.value for f in av.facts if f.code == 'feature-set'), None) if av else None
                if feature_set is not None and feature_set != mode:
                    mismatch = True
                    issue('inspection_architecture_mismatch', resource.item_id, ref.span)
                    question(resource.item_id, 'inspection_architecture_mismatch', 'inspection-mode',
                             ref.span, candidates=av_ref.candidate_ids)
        if mismatch:
            output()
            resources[position] = replace(resource, declaration_complete=False)
    if set(answers) != used_answers:
        raise InspectionError('unused_decision')
    output()
    return InspectionAssessment(parsed.sha256, selected_scope, tuple(owned_tables), tuple(resources),
                                tuple(issues), tuple(questions), tuple(requirements), not issues)
