"""Bounded source declarations, not effective policy or target authority.

Resources retain recorded facts even when blocked. References are only located
in source inventory: no group expansion, dependency admission or equivalence.
"""
from collections import defaultdict
from dataclasses import dataclass, field, replace

from .fortios import ParsedConfig
from .normalize import (
    SourceScope, SourceDecisions, FeatureSelection, FieldAccounting, TableInventory,
    InventoryItem, Issue, NormalizationError, MAX_REFERENCES,
    _inputs, _inventory, _identity, _scope_mutations,
)

MAX_GENERATED_FIELDS = 100_000
MAX_ISSUES = 100_000

_PATHS = {('firewall', 'policy'): 'ipv4', ('firewall', 'policy6'): 'ipv6'}
_SCALARS = {
    'action': ('accept', 'deny', 'ipsec'), 'status': ('enable', 'disable'),
    'logtraffic': ('all', 'utm', 'disable'),
    'logtraffic-start': ('enable', 'disable'),
    'srcaddr-negate': ('enable', 'disable'),
    'dstaddr-negate': ('enable', 'disable'),
    'service-negate': ('enable', 'disable'),
}
_SELECTORS = ('srcintf', 'dstintf', 'srcaddr', 'dstaddr', 'service', 'schedule')
_INTENT = {
    'identity': frozenset(('users', 'groups', 'fsso', 'fsso-agent-for-ntlm',
        'identity-based', 'identity-based-policy', 'auth-path', 'auth-cert',
        'disclaimer', 'ntlm', 'rsso', 'guest-group', 'auth-redirect-addr')),
    'nat': frozenset(('nat', 'ippool', 'poolname', 'fixedport', 'port-preserve',
        'natip', 'match-vip', 'match-vip-only', 'central-nat', 'nat46', 'nat64')),
    'inspection': frozenset(('utm-status', 'inspection-mode', 'profile-type',
        'profile-group', 'av-profile', 'webfilter-profile', 'dnsfilter-profile',
        'ips-sensor', 'application-list', 'ssl-ssh-profile', 'ssh-filter-profile',
        'emailfilter-profile', 'dlp-sensor', 'dlp-profile', 'waf-profile',
        'file-filter-profile', 'icap-profile', 'voip-profile', 'ips-voip-filter')),
}
_INTENT_FIELDS = {name: category for category, names in _INTENT.items() for name in names}


@dataclass(frozen=True, slots=True)
class PolicyDecisions:
    source_sha256: str = field(repr=False)
    unscoped_binding: SourceScope | None = field(default=None, repr=False)


@dataclass(frozen=True, slots=True)
class PolicyReference:
    role: str
    name: str = field(repr=False)
    namespaces: tuple[tuple[str, ...], ...] = field(repr=False)
    item_ids: tuple[str, ...] = field(repr=False)
    state: str  # located is not resolved


@dataclass(frozen=True, slots=True)
class PolicyIntent:
    category: str
    field_name: str = field(repr=False)
    operands: tuple[str, ...] = field(repr=False)


@dataclass(frozen=True, slots=True)
class PolicyResource:
    item_id: str = field(repr=False)
    table_id: str = field(repr=False)
    name: str = field(repr=False)
    family: str
    order: int  # edit order within this exact table, never merged across tables
    source_scope: SourceScope = field(repr=False)
    effective_scope: SourceScope = field(repr=False)
    action: str | None = field(default=None, repr=False)
    status: str | None = field(default=None, repr=False)
    logging: str | None = field(default=None, repr=False)
    logging_start: str | None = field(default=None, repr=False)
    negations: tuple[tuple[str, str], ...] = field(default=(), repr=False)
    references: tuple[PolicyReference, ...] = field(default=(), repr=False)
    intents: tuple[PolicyIntent, ...] = field(default=(), repr=False)


@dataclass(frozen=True, slots=True)
class PolicyAssessment:
    source: ParsedConfig = field(repr=False)
    selected_scope: SourceScope = field(repr=False)
    selection: FeatureSelection
    decisions: PolicyDecisions | None = field(repr=False)
    tables: tuple[TableInventory, ...] = field(repr=False)
    items: tuple[InventoryItem, ...] = field(repr=False)
    resources: tuple[PolicyResource, ...] = field(repr=False)
    issues: tuple[Issue, ...] = field(repr=False)
    blocked: bool
    assessment_only: bool = True
    effective_resolved: bool = False


def assess_policies(parsed: ParsedConfig, *, selected_scope: SourceScope, scope: dict,
                    decisions: PolicyDecisions | None = None) -> PolicyAssessment:
    """Record exact policy/policy6 facts; all effective semantics remain deferred."""
    if decisions is not None and type(decisions) is not PolicyDecisions:
        raise NormalizationError('invalid_decision')
    binding = decisions.unscoped_binding if decisions else None
    selection = _inputs(parsed, selected_scope, scope,
        SourceDecisions(decisions.source_sha256, binding) if decisions else None)
    tables, items = _inventory(parsed, binding)
    by_table = {t.table_id: t for t in tables}
    active = set(selection.selected + selection.approved_dependencies)
    issues, resources, assessed = [], [], []

    def add_issue(code, source_id, span):
        if len(issues) >= MAX_ISSUES:
            raise NormalizationError('assessment_limit')
        issues.append(Issue(code, source_id, span))

    def add(code, source):
        source_id = source.item_id if isinstance(source, InventoryItem) else source.table_id
        add_issue(code, source_id, source.node.span)

    index, table_counts, names = defaultdict(list), defaultdict(int), defaultdict(int)
    for t in tables:
        table_counts[(t.effective_scope, t.path)] += 1
    for i in items:
        path = by_table[i.table_id].path
        index[(i.effective_scope, path, i.key)].append(i)
        names[(i.effective_scope, path, i.key)] += 1
    selected = 'access_policies' in active
    if selected:
        for node, code in _scope_mutations(parsed, selected_scope):
            add_issue(code, _identity(parsed, node, ()), node.span)
        for table_index, t in enumerate(tables):
            if t.feature != 'access_policies':
                continue
            if t.effective_scope.kind == 'unresolved' or t.effective_scope == selected_scope:
                tables[table_index] = replace(t, fields=tuple(replace(f, disposition='blocked') for f in t.fields))
            if t.effective_scope.kind == 'unresolved':
                add('unresolved_scope', t)
            elif t.effective_scope == selected_scope:
                if t.path not in _PATHS:
                    add('unsupported_policy_table', t)
                if t.fields:
                    add('ambiguous_table_semantics', t)
                if table_counts[(t.effective_scope, t.path)] > 1:
                    add('uncertain_policy_precedence', t)
                # Even an empty declaration is not proof of effective default action.
                add('effective_policy_semantics_unresolved', t)

    order, reference_count, generated_fields = defaultdict(int), 0, 0
    for item in items:
        table = by_table[item.table_id]
        if table.feature != 'access_policies' or not selected:
            assessed.append(replace(item, disposition='not_selected' if table.feature == 'access_policies' else 'pending'))
            continue
        if item.effective_scope.kind == 'unresolved':
            add('unresolved_scope', item)
            assessed.append(replace(item, disposition='unresolved_scope'))
            continue
        if item.effective_scope != selected_scope:
            assessed.append(replace(item, disposition='out_of_scope'))
            continue
        if table.path not in _PATHS:
            add('unsupported_policy_table', item)
            assessed.append(replace(item, disposition='blocked', fields=tuple(
                replace(f, disposition='blocked') for f in item.fields)))
            continue
        if not item.key:
            add('invalid_declaration_name', item)
        if names[(item.effective_scope, table.path, item.key)] > 1:
            add('duplicate_name', item)
        values, accounting, duplicate = {}, [], set()
        intents = []
        for f in item.fields:
            node = f.node
            material_name = (node.tokens[1] if node.kind == 'config' and len(node.tokens) == 2 else f.name)
            if material_name in _INTENT_FIELDS:
                category = _INTENT_FIELDS[material_name]
                operands = node.tokens[2:] if node.kind == 'statement' else ()
                intents.append(PolicyIntent(category, material_name, operands))
                add(category + '_semantics_unresolved', item)
                if category not in active:
                    add('unselected_feature_dependency', item)
            valid = (node.kind == 'statement' and len(node.tokens) >= 3
                     and node.tokens[0] == 'set')
            if not valid:
                add('ambiguous_field_semantics', item)
            elif f.name in values:
                duplicate.add(f.name)
                add('duplicate_field', item)
            else:
                values[f.name] = node.tokens[2:]
                if f.name not in _INTENT_FIELDS and f.name not in _SCALARS and f.name not in _SELECTORS:
                    add('unsupported_field', item)
            # Recorded source is not normalized effective semantics.
            accounting.append(replace(f, disposition='blocked'))
        for name in duplicate:
            values.pop(name, None)  # conflicting answers have no authoritative value
        for name in (*_SCALARS, *_SELECTORS, 'nat', 'utm-status'):
            if name not in values:
                if generated_fields >= MAX_GENERATED_FIELDS:
                    raise NormalizationError('assessment_limit')
                add('missing_material_field', item)
                accounting.append(FieldAccounting(name, None, 'blocked', 'unknown'))
                generated_fields += 1
        scalars = {}
        for name, allowed in _SCALARS.items():
            value = values.get(name, ())
            if len(value) == 1 and value[0] in allowed:
                scalars[name] = value[0]
            elif value:
                add('unsupported_field_value', item)
        refs = []
        family = _PATHS[table.path]
        address_paths = (('firewall', 'address'), ('firewall', 'addrgrp')) if family == 'ipv4' else (
            ('firewall', 'address6'), ('firewall', 'addrgrp6'))
        for role in _SELECTORS:
            operands = values.get(role, ())
            if not operands:
                continue
            if role in ('srcintf', 'dstintf'):
                paths, feature = (('system', 'interface'), ('system', 'zone')), 'interfaces_zones'
            elif role in ('srcaddr', 'dstaddr'):
                paths, feature = address_paths, 'network_objects'
                if role == 'dstaddr' and family == 'ipv4':
                    paths += (('firewall', 'vip'),)
            elif role == 'service':
                paths, feature = (('firewall', 'service', 'custom'), ('firewall', 'service', 'group')), 'service_objects'
            else:
                paths, feature = tuple(('firewall', 'schedule', k) for k in ('recurring', 'onetime', 'group')), None
            if (feature is not None and feature not in active
                    and not (role == 'dstaddr' and family == 'ipv4')):
                add('unselected_feature_dependency', item)
            if role == 'schedule' and len(operands) != 1:
                add('unsupported_schedule_selector', item)
            for name in operands:
                reference_count += 1
                if reference_count > MAX_REFERENCES:
                    raise NormalizationError('assessment_limit')
                matches = []
                for path in paths:
                    candidates = index.get((item.effective_scope, path, name), ())
                    reference_count += len(candidates)
                    if reference_count > MAX_REFERENCES:
                        raise NormalizationError('assessment_limit')
                    matches.extend(candidates)
                if (role == 'dstaddr' and family == 'ipv4' and 'network_objects' not in active
                        and (not matches or any(by_table[m.table_id].path in address_paths for m in matches))):
                    add('unselected_feature_dependency', item)
                if any(by_table[m.table_id].path == ('firewall', 'vip') for m in matches):
                    # Location is a NAT dependency, never a validated network object.
                    add('nat_semantics_unresolved', item)
                    if 'nat' not in active:
                        add('unselected_feature_dependency', item)
                state = 'located' if len(matches) == 1 else 'missing' if not matches else 'ambiguous'
                if not name:
                    state = 'missing'
                if state != 'located':
                    add(state + '_reference', item)
                # Global interface table location alone is NOT a VDOM assignment.
                refs.append(PolicyReference(role, name, paths, tuple(m.item_id for m in matches), state))
        add('dependency_semantics_unresolved', item)
        resources.append(PolicyResource(
            item_id=item.item_id, table_id=table.table_id, name=item.key, family=family,
            order=order[table.table_id], source_scope=item.source_scope, effective_scope=item.effective_scope,
            action=scalars.get('action'), status=scalars.get('status'),
            logging=scalars.get('logtraffic'), logging_start=scalars.get('logtraffic-start'),
            negations=tuple((name, scalars[name]) for name in ('srcaddr-negate', 'dstaddr-negate', 'service-negate') if name in scalars),
            references=tuple(refs), intents=tuple(intents)))
        order[table.table_id] += 1
        assessed.append(replace(item, fields=tuple(accounting), disposition='blocked'))
    return PolicyAssessment(parsed, selected_scope, selection, decisions, tuple(tables),
        tuple(assessed), tuple(resources), tuple(issues), bool(issues))
