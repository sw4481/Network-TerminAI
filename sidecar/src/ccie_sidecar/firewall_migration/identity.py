"""Bounded OFFLINE identity declarations, with an owned allowlisted result graph.

Parser/inventory objects are transient. No serializer, target mapping, directory
query, recursive group evaluation, policy fallback or approval authority lives here.
"""
from collections import defaultdict
from dataclasses import dataclass, field, replace

from .fortios import ParsedConfig, Span
from .normalize import (SourceScope, SourceDecisions, NormalizationError,
                        _inputs, _inventory, _identity, _scope_mutations)

MAX_REFERENCES = 500_000  # operands AND candidate edges, charged before allocation
MAX_DECISIONS = 100_000
MAX_ISSUES = 100_000  # combined issues and questions
MAX_GENERATED_FIELDS = 100_000
MAX_ACCOUNTING = 1_000_000  # explicit plus virtual fields


class IdentityError(ValueError):
    """Fixed owned code only. Callers must not capture traceback locals."""

    def __init__(self, code):
        self.code = code
        super().__init__(f'Invalid identity assessment ({code}).')


@dataclass(frozen=True, slots=True)
class MissingValueDecision:
    item_id: str = field(repr=False)
    field_name: str
    value: str = field(repr=False)


@dataclass(frozen=True, slots=True)
class RelationshipDecision:
    question_id: str = field(repr=False)
    candidate_id: str = field(repr=False)


@dataclass(frozen=True, slots=True)
class DirectoryAttestation:
    item_id: str = field(repr=False)
    value: str


@dataclass(frozen=True, slots=True)
class IdentityDecisions:
    source_sha256: str = field(repr=False)
    unscoped_binding: SourceScope | None = field(default=None, repr=False)
    missing_values: tuple[MissingValueDecision, ...] = field(default=(), repr=False)
    relationships: tuple[RelationshipDecision, ...] = field(default=(), repr=False)
    directory_attestations: tuple[DirectoryAttestation, ...] = field(default=(), repr=False)


@dataclass(frozen=True, slots=True)
class IdentityField:
    field_id: str = field(repr=False)
    name: str | None  # None for every unknown field; no unknown spelling retained
    span: Span
    disposition: str
    provenance: str = 'EXPLICIT'


@dataclass(frozen=True, slots=True)
class IdentityTable:
    table_id: str = field(repr=False)
    kind: str
    source_scope: SourceScope = field(repr=False)
    effective_scope: SourceScope = field(repr=False)
    scope_provenance: str
    span: Span
    fields: tuple[IdentityField, ...] = field(repr=False)


@dataclass(frozen=True, slots=True)
class IdentityFact:
    field_name: str
    value: str = field(repr=False)  # fixed allowlisted enum, never arbitrary operands
    provenance: str = 'EXPLICIT'


@dataclass(frozen=True, slots=True)
class IdentityReference:
    reference_id: str = field(repr=False)
    role: str
    label: str | None = field(repr=False)
    candidate_ids: tuple[str, ...] = field(repr=False)
    state: str
    span: Span
    provenance: str = 'EXPLICIT'


@dataclass(frozen=True, slots=True)
class IdentityResource:
    item_id: str = field(repr=False)
    table_id: str = field(repr=False)
    kind: str
    order: int  # exact source table edit order, not effective rule precedence
    source_scope: SourceScope = field(repr=False)
    effective_scope: SourceScope = field(repr=False)
    scope_provenance: str
    span: Span
    fields: tuple[IdentityField, ...] = field(repr=False)
    facts: tuple[IdentityFact, ...] = field(repr=False)
    references: tuple[IdentityReference, ...] = field(repr=False)
    declaration_complete: bool
    directory_membership: str = 'not_established'
    search_authentication: str = 'not_established'
    user_ip_acquisition: str = 'not_established'
    enforcement: str = 'not_established'
    directory_product: str = 'unknown'
    directory_provenance: str = 'UNKNOWN'


@dataclass(frozen=True, slots=True)
class IdentityIssue:
    code: str
    source_id: str = field(repr=False)
    span: Span
    blocking: bool = True


@dataclass(frozen=True, slots=True)
class IdentityQuestion:
    question_id: str = field(repr=False)
    item_id: str = field(repr=False)
    code: str
    field_name: str | None
    span: Span
    choices: tuple[str, ...] = field(default=(), repr=False)
    candidate_ids: tuple[str, ...] = field(default=(), repr=False)
    requires_reimport: bool = False
    answered: bool = False


@dataclass(frozen=True, slots=True)
class DestinationRequirement:
    policy_id: str = field(repr=False)
    code: str
    span: Span
    resolved: bool = field(default=False, init=False)


@dataclass(frozen=True, slots=True)
class IdentityAssessment:
    source_sha256: str = field(repr=False)
    selected_scope: SourceScope = field(repr=False)
    tables: tuple[IdentityTable, ...] = field(repr=False)
    resources: tuple[IdentityResource, ...] = field(repr=False)
    issues: tuple[IdentityIssue, ...] = field(repr=False)
    questions: tuple[IdentityQuestion, ...] = field(repr=False)
    requirements: tuple[DestinationRequirement, ...] = field(repr=False)
    source_mapping_blocked: bool
    assessment_only: bool = field(default=True, init=False)
    effective_resolved: bool = field(default=False, init=False)
    target_binding_resolved: bool = field(default=False, init=False)


_PATHS = {
    ('user', 'group'): 'group', ('user', 'ldap'): 'ldap',
    ('user', 'fsso'): 'fsso', ('user', 'adgrp'): 'adgrp',
    ('user', 'local'): 'individual_user', ('user', 'peer'): 'peer',
    ('user', 'radius'): 'radius', ('user', 'tacacs+'): 'external_auth',
    ('user', 'group', 'match'): 'group_match',
    ('firewall', 'policy'): 'ipv4_policy', ('firewall', 'policy6'): 'ipv6_policy',
}
_ENUMS = {
    'group': {'group-type': ('firewall', 'fsso-service', 'rsso', 'guest')},
    'ldap': {'type': ('simple', 'anonymous', 'regular'),
             'group-member-check': ('user-attr', 'group-object', 'posix-group-object'),
             'search-type': ('recursive',),
             'secure': ('disable', 'starttls', 'ldaps')},
    'fsso': {'ldap-poll': ('enable', 'disable'), 'ssl': ('enable', 'disable'),
             'ssl-server-host-ip-check': ('enable', 'disable'),
             'interface-select-method': ('auto', 'sdwan', 'specify')},
}
_MISSING = {('group', 'group-type'), ('ldap', 'type'), ('ldap', 'group-member-check')}
# Only these reference operands can be copied. Known endpoints, credentials,
# readonly IDs and search strings receive presence accounting, never values.
_ROLES = {
    ('group', 'member'): ('member', ('individual_user', 'peer', 'ldap', 'radius', 'external_auth')),
    ('group_match', 'server-name'): ('match_server', ('ldap', 'radius', 'external_auth')),
    ('adgrp', 'server-name'): ('fsso_agent', ('fsso',)),
    ('fsso', 'ldap-server'): ('collector_ldap_lookup', ('ldap',)),
    ('fsso', 'user-info-server'): ('collector_user_info', ('ldap',)),
    ('ipv4_policy', 'groups'): ('policy_group', ('group',)),
    ('ipv4_policy', 'fsso-groups'): ('policy_fsso_group', ('adgrp',)),
    ('ipv4_policy', 'users'): ('policy_individual_user', ('individual_user',)),
    ('ipv4_policy', 'fsso-agent-for-ntlm'): ('policy_ntlm_agent', ('fsso',)),
}
_PRESENCE = {
    'ldap': frozenset(('server', 'secondary-server', 'tertiary-server', 'cnid', 'dn',
        'member-attr', 'group-filter', 'group-object-filter', 'group-search-base', 'port')),
    'fsso': frozenset(('server', 'server2', 'server3', 'server4', 'server5', 'port',
        'port2', 'port3', 'port4', 'port5', 'ldap-poll-filter', 'ldap-poll-interval',
        'group-poll-interval', 'interface', 'ssl-trusted-cert', 'sni',
        'source-ip', 'source-ip6', 'vrf-select')),
    'adgrp': frozenset(('connector-source', 'id')),
}
_OMITTED = {
    'ldap': frozenset(('username', 'password', 'client-cert', 'private-key')),
    'fsso': frozenset(('password', 'password2', 'password3', 'password4', 'password5')),
}
_UNSUPPORTED_POLICY = frozenset(('fsso', 'rsso', 'identity-based', 'identity-based-policy',
    'auth-path', 'auth-cert', 'disclaimer', 'ntlm', 'guest-group', 'auth-redirect-addr',
    'captive-portal-exempt', 'auth-redirect-addr6'))
# These policy fields belong to other slices; not arbitrary identity operands.
_OTHER_POLICY = frozenset(('name', 'action', 'status', 'srcintf', 'dstintf', 'srcaddr',
    'dstaddr', 'service', 'schedule', 'comments', 'logtraffic', 'logtraffic-start',
    'nat', 'ippool', 'poolname', 'utm-status', 'inspection-mode', 'av-profile',
    'ips-sensor', 'webfilter-profile', 'application-list', 'ssl-ssh-profile'))
_REQUIREMENTS = (
    'exact_manager_domain_device_supported_release',
    'ad_realm_exact_directory_target_group_user_ids_not_display_names',
    'verified_source_target_directory_correspondence',
    'supported_user_ip_architecture_trust_reachability_cert_version_license',
    'unknown_stale_logout_ip_reuse_outage_behavior',
    'nat_stage_shared_ip_multiuser_behavior', 'ipv6_identity_coverage',
    'nested_directory_membership_evidence',
    'correct_wrong_unknown_stale_identity_enforcement_evidence',
)


def _decisions(parsed, selected_scope, scope, decisions):
    if decisions is not None and type(decisions) is not IdentityDecisions:
        raise IdentityError('invalid_decision')
    if decisions is not None:
        seqs = (decisions.missing_values, decisions.relationships, decisions.directory_attestations)
        if any(type(s) is not tuple for s in seqs):
            raise IdentityError('invalid_decision')
        if sum(map(len, seqs)) + (decisions.unscoped_binding is not None) > MAX_DECISIONS:
            raise IdentityError('decision_limit')
    adapted = (SourceDecisions(decisions.source_sha256, decisions.unscoped_binding)
               if decisions is not None else None)
    error = None
    try:
        _inputs(parsed, selected_scope, scope, adapted)
    except NormalizationError as exc:
        error = exc.code
    if error is not None:
        raise IdentityError(error)
    # An unscoped answer may bind this assessment, never silently move its
    # declarations into an unassessed VDOM. Exact selected-scope equality is
    # part of this module's decision contract (no shared normalizer change).
    if decisions is not None and decisions.unscoped_binding not in (None, selected_scope):
        raise IdentityError('invalid_decision')


def assess_identity(parsed: ParsedConfig, *, selected_scope: SourceScope, scope: dict,
                    decisions: IdentityDecisions | None = None) -> IdentityAssessment:
    """Copy allowlisted literal facts; never certify AD, effective users or traffic.

    Only parser-produced inputs are supported. An explicit unscoped binding must
    equal selected_scope; moving declarations outside this assessment is rejected
    as invalid_decision. Invalid answers produce fixed errors without chaining
    source-bearing validation exceptions. No AST is retained.
    """
    _decisions(parsed, selected_scope, scope, decisions)
    binding = decisions.unscoped_binding if decisions is not None else None
    inventory_error = False
    try:
        tables, items = _inventory(parsed, binding)
    except NormalizationError:
        inventory_error = True
    if inventory_error:
        raise IdentityError('assessment_limit')
    by_table = {t.table_id: t for t in tables}
    index, table_counts = defaultdict(list), defaultdict(int)
    match_owners = {}
    for item in items:
        if by_table[item.table_id].path == ('user', 'group'):
            for child in item.node.children:
                if child.kind == 'config' and child.tokens == ('config', 'match'):
                    match_owners[_identity(parsed, child, ('user', 'group', 'match'))] = item.item_id

    def table_key(t):
        return (t.effective_scope, t.path, match_owners.get(t.table_id))

    for t in tables:
        table_counts[table_key(t)] += 1
    # Match edit keys are local to their owning group, not a group namespace.
    match_counts = defaultdict(int)
    # Index every same-scope namespace, never global fallback or VDOM inference.
    for item in items:
        t = by_table[item.table_id]
        kind = _PATHS.get(t.path)
        if kind == 'group_match':
            match_counts[(table_key(t), item.key)] += 1
        elif kind:
            index[(item.effective_scope, kind, item.key)].append(item.item_id)
    owned_tables, resources, issues, questions, requirements = [], [], [], [], []
    reference_count = generated = 0
    accounting = sum(len(t.fields) for t in tables) + sum(len(i.fields) for i in items)
    if accounting > MAX_ACCOUNTING:
        raise IdentityError('accounting_limit')
    pending_relationships = []
    missing_used, attest_used, relationship_used = set(), set(), set()
    missing, attest, relationships = {}, {}, {}
    if decisions is not None:
        for answer in decisions.missing_values:
            if (type(answer) is not MissingValueDecision or type(answer.item_id) is not str
                    or type(answer.field_name) is not str or type(answer.value) is not str):
                raise IdentityError('invalid_decision')
            key = (answer.item_id, answer.field_name)
            if key in missing:
                raise IdentityError('duplicate_decision')
            missing[key] = answer.value
        for answer in decisions.directory_attestations:
            if (type(answer) is not DirectoryAttestation or type(answer.item_id) is not str
                    or type(answer.value) is not str or answer.value not in ('active_directory', 'other', 'unknown')
                    or answer.item_id in attest):
                raise IdentityError('invalid_decision')
            attest[answer.item_id] = answer.value
        for answer in decisions.relationships:
            if (type(answer) is not RelationshipDecision or type(answer.question_id) is not str
                    or type(answer.candidate_id) is not str or answer.question_id in relationships):
                raise IdentityError('invalid_decision')
            relationships[answer.question_id] = answer.candidate_id

    def charge_references(count):
        nonlocal reference_count
        if count > MAX_REFERENCES - reference_count:
            raise IdentityError('reference_limit')
        reference_count += count

    def issue(code, source_id, span, blocking=True):
        if len(issues) + len(questions) >= MAX_ISSUES:
            raise IdentityError('issue_limit')
        issues.append(IdentityIssue(code, source_id, span, blocking))

    def question(item_id, code, name, span, choices=(), candidates=(), reimport=False, suffix=''):
        if len(issues) + len(questions) >= MAX_ISSUES:
            raise IdentityError('issue_limit')
        qid = f'{item_id}:q:{code}:{name}:{suffix}'
        questions.append(IdentityQuestion(qid, item_id, code, name, span, choices, candidates, reimport))
        if qid in relationships and (reimport or code != 'missing_identity_relationship'):
            raise IdentityError('relationship_requires_reimport')
        return qid

    for node, code in _scope_mutations(parsed, selected_scope):
        issue(code, _identity(parsed, node, ()), node.span)
    relevant_tables = set()
    for t in tables:
        if t.effective_scope not in (selected_scope, SourceScope('unresolved')):
            continue
        if t.path[:1] == ('user',) or t.feature == 'access_policies':
            relevant_tables.add(t.table_id)
            if t.effective_scope.kind == 'unresolved':
                issue('unresolved_scope', t.table_id, t.node.span)
            if table_counts[table_key(t)] > 1:
                issue('duplicate_table', t.table_id, t.node.span)
            if t.path not in _PATHS:
                issue('unsupported_policy_kind' if t.feature == 'access_policies' else 'unsupported_identity_table',
                      t.table_id, t.node.span)
            if t.fields:
                issue('ambiguous_table_semantics', t.table_id, t.node.span)
            table_fields = tuple(IdentityField(_identity(parsed, f.node, t.path), None,
                                 f.node.span, 'omitted_unknown') for f in t.fields)
            owned_tables.append(IdentityTable(t.table_id, _PATHS.get(t.path,
                'unsupported_policy' if t.feature == 'access_policies' else 'unsupported_identity'),
                t.source_scope, t.effective_scope, t.scope_provenance, t.node.span, table_fields))
    order = defaultdict(int)
    for item in items:
        if item.table_id not in relevant_tables:
            continue
        table = by_table[item.table_id]
        kind = _PATHS.get(table.path,
            'unsupported_policy' if table.feature == 'access_policies' else 'unsupported_identity')
        order[item.table_id] += 1
        start_issues = len(issues)
        facts, refs, owned_fields = [], [], []
        values, occurrences = {}, defaultdict(list)
        enums = _ENUMS.get(kind, {})
        role_fields = {name for k, name in _ROLES if k == kind}
        known = set(enums) | role_fields | set(_PRESENCE.get(kind, ())) | set(_OMITTED.get(kind, ()))
        if kind == 'group_match':
            known.add('group-name')
        if kind.endswith('_policy'):
            known |= set(_OTHER_POLICY) | set(_UNSUPPORTED_POLICY) | {'groups', 'users', 'fsso-groups', 'fsso-agent-for-ntlm'}
        duplicate = (match_counts[(table_key(table), item.key)] > 1 if kind == 'group_match'
                     else len(index[(item.effective_scope, kind, item.key)]) > 1)
        if duplicate:
            issue('duplicate_identity_item', item.item_id, item.node.span)
        clean_context = (not duplicate and table_counts[table_key(table)] == 1
                         and not table.fields and item.effective_scope == selected_scope)
        for f in item.fields:
            node = f.node
            name = f.name if f.name in known else None
            if (kind.endswith('_policy') and node.kind == 'config' and len(node.tokens) == 2
                    and node.tokens[1] in _UNSUPPORTED_POLICY):
                name = node.tokens[1]
            fid = _identity(parsed, node, table.path)
            if node.kind == 'config' and kind == 'group' and node.tokens == ('config', 'match'):
                owned_fields.append(IdentityField(fid, None, node.span, 'nested_match_accounted'))
                continue
            if kind.endswith('_policy') and name in _OTHER_POLICY:
                disposition = 'separate_slice'
            elif name is None:
                disposition = 'omitted_unknown'
                issue('unsupported_identity_field', item.item_id, node.span)
                clean_context = False
            else:
                disposition = 'omitted_sensitive' if name in _OMITTED.get(kind, ()) else 'presence_only'
                occurrences[name].append(node)
                if node.kind != 'statement' or node.tokens[0] != 'set':
                    disposition = 'mutation_unresolved'
                    issue('identity_field_mutation', item.item_id, node.span)
                    clean_context = False
            owned_fields.append(IdentityField(fid, name, node.span, disposition))
        for name, nodes in occurrences.items():
            if len(nodes) != 1:
                issue('duplicate_identity_field', item.item_id, nodes[0].span)
                clean_context = False
                continue
            node = nodes[0]
            if node.kind == 'statement' and node.tokens[0] == 'set':
                if kind == 'unsupported_policy':
                    # Presence/dependency only, not a claim that these selectors
                    # have supported semantics in this policy family. Charge
                    # nominal reference operands without copying their values.
                    if name in ('groups', 'users', 'fsso-groups', 'fsso-agent-for-ntlm'):
                        charge_references(len(node.tokens) - 2)
                    continue
                values[name] = node.tokens[2:]  # transient only
        if any(name in values and (len(values[name]) != 1 or values[name][0] not in choices)
               for name, choices in enums.items()):
            clean_context = False
        # Only wholly absent fields, on otherwise unambiguous source structures,
        # admit bounded enum answers; unset/append/duplicates cannot be repaired.
        for k, name in sorted(_MISSING):
            if k != kind or name in occurrences:
                continue
            key = (item.item_id, name)
            choices = enums[name]
            if key in missing:
                if not clean_context or missing[key] not in choices:
                    raise IdentityError('invalid_decision')
                generated += 1
                accounting += 1
                if generated > MAX_GENERATED_FIELDS or accounting > MAX_ACCOUNTING:
                    raise IdentityError('accounting_limit')
                values[name] = (missing[key],)
                facts.append(IdentityFact(name, missing[key], 'OPERATOR'))
                owned_fields.append(IdentityField(f'{item.item_id}:virtual:{name}', name,
                                                 item.node.opener_span, 'operator_missing_value', 'OPERATOR'))
                missing_used.add(key)
            else:
                question(item.item_id, 'missing_identity_value', name, item.node.opener_span,
                         choices if clean_context else (), reimport=not clean_context)
                issue('missing_identity_value', item.item_id, item.node.opener_span)
        for name, choices in enums.items():
            if name not in values:
                continue
            operands = values[name]
            if len(operands) != 1 or operands[0] not in choices:
                issue('unsupported_identity_value', item.item_id, item.node.span)
            elif (item.item_id, name) not in missing_used:
                facts.append(IdentityFact(name, operands[0]))
        for (k, name), (role, target_kinds) in _ROLES.items():
            if k != kind or name not in values:
                continue
            operands = values[name]
            charge_references(len(operands))
            if not operands:
                issue('empty_identity_reference', item.item_id, item.node.span)
            if role in ('match_server', 'fsso_agent', 'collector_ldap_lookup', 'collector_user_info', 'policy_ntlm_agent') and len(operands) != 1:
                issue('invalid_identity_reference_arity', item.item_id, item.node.span)
                continue
            if len(set(operands)) != len(operands):
                issue('duplicate_identity_reference', item.item_id, item.node.span)
            for offset, label in enumerate(operands):
                candidate_count = sum(len(index.get((item.effective_scope, target, label), ())) for target in target_kinds)
                charge_references(candidate_count)
                candidates = tuple(cid for target in target_kinds
                                   for cid in index.get((item.effective_scope, target, label), ()))
                state = 'located' if len(candidates) == 1 else 'missing' if not candidates else 'ambiguous'
                reference_id = f'{item.item_id}:{name}:{offset}'
                span = occurrences[name][0].span
                refs.append(IdentityReference(reference_id, role, label, candidates, state, span))
                if state != 'located':
                    issue('identity_reference_' + state, item.item_id, span)
                    question(item.item_id, 'relationship_requires_reimport', name, span,
                             candidates=candidates, reimport=True, suffix=str(offset))
                if role in ('policy_individual_user', 'policy_ntlm_agent'):
                    issue('unsupported_individual_or_ntlm_path', item.item_id, span)
                if role in ('member', 'match_server') and any(
                        index.get((item.effective_scope, target, label)) for target in target_kinds if target != 'ldap'):
                    issue('unsupported_heterogeneous_identity_path', item.item_id, span)
        # DNs stay opaque: no split/normalization/AD-domain inference or group walk.
        if kind == 'group_match' and 'group-name' in values:
            operands = values['group-name']
            charge_references(len(operands))
            for offset, label in enumerate(operands if len(operands) == 1 else ()):
                refs.append(IdentityReference(f'{item.item_id}:dn:{offset}', 'opaque_directory_group',
                            label, (), 'directory_unverified', occurrences['group-name'][0].span))
            if not operands:
                issue('empty_directory_group', item.item_id, item.node.span)
        if kind == 'group_match':
            if any(name not in values or len(values[name]) != 1 or not values[name][0]
                   for name in ('server-name', 'group-name')):
                issue('incomplete_match_structure', item.item_id, item.node.span)
        if kind == 'group':
            group_type = values.get('group-type')
            if group_type is not None and group_type != ('firewall',):
                issue('unsupported_group_identity_mode', item.item_id, item.node.span)
            if 'member' not in values and not any(c.kind == 'config' and c.tokens == ('config', 'match')
                    and any(child.kind == 'edit' for child in c.children) for c in item.node.children):
                issue('missing_group_relationship', item.item_id, item.node.span)
        if kind == 'adgrp' and 'server-name' not in values:
            if 'server-name' not in occurrences and clean_context:
                pending_relationships.append(item.item_id)
            else:
                issue('missing_fsso_agent_relationship', item.item_id, item.node.span)
        if kind == 'fsso':
            servers = ('server', 'server2', 'server3', 'server4', 'server5')
            if not any(name in values for name in servers):
                issue('missing_collector_declaration', item.item_id, item.node.span)
            for name in servers:
                if name in values and (len(values[name]) != 1 or not values[name][0]):
                    issue('invalid_collector_declaration', item.item_id, item.node.span)
            issue('live_user_ip_maps_unverified', item.item_id, item.node.span, False)
        if kind in ('individual_user', 'peer', 'radius', 'external_auth', 'unsupported_identity'):
            issue('unsupported_identity_mode', item.item_id, item.node.span)
        if kind == 'unsupported_policy':
            issue('unsupported_policy_kind', item.item_id, item.node.span)
        if kind.endswith('_policy'):
            identity_names = set(occurrences) & (role_fields | set(_UNSUPPORTED_POLICY) | {'groups', 'users', 'fsso-groups', 'fsso-agent-for-ntlm'})
            for name in identity_names & set(_UNSUPPORTED_POLICY):
                issue('unsupported_policy_identity_selector', item.item_id, item.node.span)
            if kind == 'ipv6_policy' and identity_names:
                issue('unverified_policy6_identity_applicability', item.item_id, item.node.span)
            if identity_names:
                for code in _REQUIREMENTS:
                    if len(requirements) >= MAX_ACCOUNTING:
                        raise IdentityError('requirement_limit')
                    requirements.append(DestinationRequirement(item.item_id, code, item.node.span))
        product, provenance = 'unknown', 'UNKNOWN'
        if item.item_id in attest:
            if kind != 'ldap' or not clean_context:
                raise IdentityError('invalid_decision')
            product, provenance = attest[item.item_id], 'OPERATOR'
            attest_used.add(item.item_id)
        if kind == 'ldap':
            for name in ('server', 'cnid', 'dn'):
                if name not in values or len(values[name]) != 1 or not values[name][0]:
                    issue('incomplete_ldap_declaration', item.item_id, item.node.span)
            issue('directory_product_not_verified', item.item_id, item.node.span, False)
        local_blocked = any(i.blocking and i.code != 'missing_identity_value' for i in issues[start_issues:])
        if local_blocked and any((item.item_id, name) in missing_used for name in enums):
            raise IdentityError('invalid_decision')
        complete = not any(i.blocking for i in issues[start_issues:]) and clean_context
        resource = IdentityResource(item.item_id, item.table_id, kind, order[item.table_id],
            item.source_scope, item.effective_scope, item.scope_provenance, item.node.span,
            tuple(owned_fields), tuple(facts), tuple(refs), complete,
            directory_membership='configured_unverified' if kind in ('ldap', 'group_match') else 'not_established',
            search_authentication='configured_unverified' if kind == 'ldap' and 'type' in values else 'not_established',
            user_ip_acquisition='configured_unverified' if kind == 'fsso' else 'not_established',
            directory_product=product, directory_provenance=provenance)
        resources.append(resource)
    resource_positions = {r.item_id: pos for pos, r in enumerate(resources)}
    eligible_collectors = defaultdict(list)
    for r in resources:
        if r.kind == 'fsso' and r.declaration_complete:
            eligible_collectors[r.effective_scope].append(r.item_id)
    for item_id in pending_relationships:
        pos = resource_positions[item_id]
        r = resources[pos]
        candidates = eligible_collectors.get(r.effective_scope, ())
        charge_references(len(candidates))
        candidates = tuple(candidates)
        qid = question(item_id, 'missing_identity_relationship', 'server-name', r.span,
                       candidates=candidates, reimport=not bool(candidates))
        candidate = relationships.get(qid)
        if candidate is None:
            issue('missing_fsso_agent_relationship', item_id, r.span)
            resources[pos] = replace(r, declaration_complete=False)
        else:
            if candidate not in candidates:
                raise IdentityError('invalid_decision')
            relationship_used.add(qid)
            generated += 1
            accounting += 1
            if generated > MAX_GENERATED_FIELDS or accounting > MAX_ACCOUNTING:
                raise IdentityError('accounting_limit')
            charge_references(1)
            ref = IdentityReference(f'{item_id}:operator:server-name', 'fsso_agent', None,
                                    (candidate,), 'located', r.span, 'OPERATOR')
            virtual = IdentityField(f'{item_id}:virtual:server-name', 'server-name', r.span,
                                    'operator_missing_relationship', 'OPERATOR')
            resources[pos] = replace(r, fields=r.fields + (virtual,), references=r.references + (ref,))
            questions[-1] = replace(questions[-1], answered=True)
    # Link group match structures by AST containment transiently, with no recursion
    # or flattening. Parent references are opaque structural IDs only.
    for item in items:
        if item.item_id not in resource_positions or by_table[item.table_id].path != ('user', 'group'):
            continue
        children = []
        for node in item.node.children:
            if node.kind == 'config' and node.tokens == ('config', 'match'):
                for child in node.children:
                    if child.kind == 'edit':
                        charge_references(2)
                        cid = _identity(parsed, child, ('user', 'group', 'match'))
                        children.append(IdentityReference(f'{item.item_id}:match:{len(children)}',
                            'match_structure', None, (cid,), 'located', child.span))
        if children:
            pos = resource_positions[item.item_id]
            r = resources[pos]
            child_complete = all(ref.candidate_ids[0] in resource_positions
                and resources[resource_positions[ref.candidate_ids[0]]].declaration_complete for ref in children)
            resources[pos] = replace(r, references=r.references + tuple(children),
                                     declaration_complete=r.declaration_complete and child_complete)
    if set(missing) != missing_used or set(attest) != attest_used or set(relationships) != relationship_used:
        raise IdentityError('invalid_decision')
    return IdentityAssessment(parsed.sha256, selected_scope, tuple(owned_tables), tuple(resources), tuple(issues),
                              tuple(questions), tuple(requirements), any(i.blocking for i in issues))
