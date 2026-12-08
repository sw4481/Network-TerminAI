"""Bounded offline source declarations. Never routing, permit or target authority.

Only parser-produced ASTs are supported. Source-bearing attributes are private.
"""
from collections import defaultdict
from dataclasses import dataclass, field, replace
from ipaddress import IPv4Address

from .fortios import ParsedConfig
from .normalize import (
    SourceScope, SourceDecisions, FeatureSelection, TableInventory, InventoryItem,
    FieldAccounting, Issue, NormalizationError, _inputs, _inventory, _identity,
    _scope_mutations,
)

MAX_REFERENCES = 500_000
MAX_ISSUES = 100_000
MAX_GENERATED_FIELDS = 100_000
MAX_DECISIONS = 100_000
_SETTINGS = ('system', 'settings')
_VIP = ('firewall', 'vip')
_PATHS = {_VIP, ('firewall', 'vipgrp'), ('firewall', 'ippool'),
          ('firewall', 'central-snat-map'), ('firewall', 'vip6'),
          ('firewall', 'vipgrp6'), ('firewall', 'ippool6')}
_MODE = {'central-nat': ('enable', 'disable'), 'ngfw-mode': ('profile-based', 'policy-based')}
_REQUIRED = ('type', 'extip', 'mappedip', 'extintf', 'portforward')
_ALLOWED = set(_REQUIRED) | {'protocol', 'extport', 'mappedport'}


@dataclass(frozen=True, slots=True)
class MissingModeDecision:
    table_id: str = field(repr=False)
    field_name: str = field(repr=False)
    value: str = field(repr=False)


@dataclass(frozen=True, slots=True)
class NatDecisions:
    source_sha256: str = field(repr=False)
    unscoped_binding: SourceScope | None = field(default=None, repr=False)
    missing_modes: tuple[MissingModeDecision, ...] = field(default=(), repr=False)


@dataclass(frozen=True, slots=True)
class NatReference:
    role: str
    name: str = field(repr=False)
    item_ids: tuple[str, ...] = field(repr=False)
    state: str


@dataclass(frozen=True, slots=True)
class ModeFact:
    table_id: str = field(repr=False)
    field_name: str = field(repr=False)
    value: str = field(repr=False)
    provenance: str


@dataclass(frozen=True, slots=True)
class NatMode:
    facts: tuple[ModeFact, ...] = field(repr=False)
    declared_mode: str | None = None
    constraint: str | None = None
    effective_resolved: bool = field(default=False, init=False)


@dataclass(frozen=True, slots=True)
class NatResource:
    item_id: str = field(repr=False)
    table_id: str = field(repr=False)
    name: str = field(repr=False)
    kind: str
    order: int
    source_scope: SourceScope = field(repr=False)
    effective_scope: SourceScope = field(repr=False)
    declaration_complete: bool = False
    external_ip: str | None = field(default=None, repr=False)
    mapped_ip: str | None = field(default=None, repr=False)
    portforward: str | None = field(default=None, repr=False)
    protocol: str | None = field(default=None, repr=False)
    external_port: int | None = field(default=None, repr=False)
    mapped_port: int | None = field(default=None, repr=False)
    source_translation: str | None = field(default=None, repr=False)
    references: tuple[NatReference, ...] = field(default=(), repr=False)
    assessment_only: bool = field(default=True, init=False)
    effective_resolved: bool = field(default=False, init=False)


@dataclass(frozen=True, slots=True)
class NatAssessment:
    source: ParsedConfig = field(repr=False)
    selected_scope: SourceScope = field(repr=False)
    selection: FeatureSelection
    decisions: NatDecisions | None = field(repr=False)
    tables: tuple[TableInventory, ...] = field(repr=False)
    items: tuple[InventoryItem, ...] = field(repr=False)
    resources: tuple[NatResource, ...] = field(repr=False)
    mode: NatMode = field(repr=False)
    issues: tuple[Issue, ...] = field(repr=False)
    blocked: bool
    assessment_only: bool = field(default=True, init=False)
    effective_resolved: bool = field(default=False, init=False)


def _address(value):
    if len(value) == 1:
        try:
            address = IPv4Address(value[0])
            if int(address):
                return str(address)
        except ValueError:
            pass
    return None


def _port(value):
    if len(value) == 1 and value[0].isascii() and value[0].isdigit():
        digits = value[0].lstrip('0') or '0'
        if len(digits) <= 5 and 1 <= int(digits) <= 65535:
            return int(digits)
    return None


def assess_nat(parsed: ParsedConfig, *, selected_scope: SourceScope, scope: dict,
               decisions: NatDecisions | None = None) -> NatAssessment:
    """Record exact source facts, preserving unsupported declarations and operands."""
    if decisions is not None and type(decisions) is not NatDecisions:
        raise NormalizationError('invalid_decision')
    binding = decisions.unscoped_binding if decisions else None
    selection = _inputs(parsed, selected_scope, scope,
        SourceDecisions(decisions.source_sha256, binding) if decisions else None)
    answers = decisions.missing_modes if decisions else ()
    if type(answers) is not tuple or len(answers) + bool(binding) > MAX_DECISIONS:
        raise NormalizationError('invalid_decision')
    tables, items = _inventory(parsed, binding)
    by_table = {t.table_id: t for t in tables}
    settings = [t for t in tables if t.path == _SETTINGS and t.effective_scope == selected_scope]
    answer_map = {}
    for answer in answers:
        if (type(answer) is not MissingModeDecision or type(answer.table_id) is not str
                or type(answer.field_name) is not str or type(answer.value) is not str
                or answer.field_name not in _MODE or answer.value not in _MODE[answer.field_name]):
            raise NormalizationError('invalid_decision')
        target = by_table.get(answer.table_id)
        key = (answer.table_id, answer.field_name)
        if (target not in settings or len(settings) != 1 or key in answer_map
                or any(child.kind == 'edit' for child in target.node.children)
                or any(f.name == answer.field_name for f in target.fields)
                or any(f.node.kind != 'statement' or f.node.tokens[0] != 'set' for f in target.fields)):
            raise NormalizationError('invalid_decision')
        answer_map[key] = answer.value
    active = 'nat' in selection.selected + selection.approved_dependencies
    issues, resources, assessed, facts = [], [], [], []
    generated = references = 0

    def add(code, source):
        if len(issues) >= MAX_ISSUES:
            raise NormalizationError('assessment_limit')
        identity = source.item_id if isinstance(source, InventoryItem) else source.table_id
        issues.append(Issue(code, identity, source.node.span))

    def missing(name, source, accounting, value=None):
        nonlocal generated
        if generated >= MAX_GENERATED_FIELDS:
            raise NormalizationError('assessment_limit')
        generated += 1
        accounting.append(FieldAccounting(name, None, 'blocked', 'operator' if value is not None else 'unknown'))
        if value is None:
            add('missing_' + name.replace('-', '_'), source)

    counts, names, index = defaultdict(int), defaultdict(int), defaultdict(list)
    for t in tables:
        counts[(t.effective_scope, t.path)] += 1
    for i in items:
        path = by_table[i.table_id].path
        names[(i.effective_scope, path, i.key)] += 1
        index[(i.effective_scope, path, i.key)].append(i.item_id)
    mutations = []
    if active:
        for node, code in _scope_mutations(parsed, selected_scope):
            if len(issues) >= MAX_ISSUES:
                raise NormalizationError('assessment_limit')
            issues.append(Issue(code, _identity(parsed, node, ()), node.span))
            mutations.append(node)

    mode_bad = bool(mutations)
    for position, t in enumerate(tables):
        relevant = t.path in _PATHS or t.path == _SETTINGS
        if not active or not relevant or t.effective_scope not in (selected_scope, SourceScope('unresolved')):
            continue
        accounting = [replace(f, disposition='blocked') for f in t.fields]
        if t.effective_scope.kind == 'unresolved':
            add('unresolved_scope', t)
        else:
            add('effective_nat_semantics_unresolved', t)
            if counts[(t.effective_scope, t.path)] > 1:
                add('repeated_table_semantics_unresolved', t)
            if t.path == _SETTINGS:
                seen = set()
                mode_bad |= len(settings) != 1
                if any(child.kind == 'edit' for child in t.node.children):
                    add('mode_mutation_unresolved', t)
                    mode_bad = True
                for f in t.fields:
                    node = f.node
                    if f.name in _MODE:
                        valid = node.kind == 'statement' and len(node.tokens) == 3 and node.tokens[0] == 'set'
                        if valid and node.tokens[2] in _MODE[f.name]:
                            facts.append(ModeFact(t.table_id, f.name, node.tokens[2], 'explicit'))
                        else:
                            add('unsupported_mode_field', t)
                            mode_bad = True
                        if f.name in seen:
                            add('duplicate_mode_field', t)
                            mode_bad = True
                        seen.add(f.name)
                    if node.kind != 'statement' or node.tokens[0] != 'set':
                        add('mode_mutation_unresolved', t)
                        mode_bad = True
                for name in _MODE:
                    if name not in seen:
                        value = answer_map.get((t.table_id, name))
                        missing(name, t, accounting, value)
                        if value is not None:
                            facts.append(ModeFact(t.table_id, name, value, 'operator'))
            elif t.fields:
                add('table_mutation_unresolved', t)
            if t.path in _PATHS and t.path != _VIP:
                add('unsupported_nat_table', t)
        tables[position] = replace(t, fields=tuple(accounting))
    # Only a unique, non-mutated settings table with unique fields can conclude.
    # Raw facts above retain every explicit/operator value in original order.
    mode_values = {fact.field_name: fact.value for fact in facts} if not mode_bad else {}
    declared = constraint = None
    if active and not settings:
        # No synthetic table, ID or source witness is created for absent settings.
        for t in tables:
            if t.path in _PATHS and t.effective_scope == selected_scope:
                add('missing_mode_settings', t)
    if mode_values.get('ngfw-mode') == 'policy-based':
        constraint = 'fortios_7_4_3_policy_based_implies_central'
        for t in settings:
            add('mode_release_applicability_unresolved', t)
            if mode_values.get('central-nat') == 'disable':
                add('contradictory_mode_facts', t)
    elif not mode_bad and mode_values.get('ngfw-mode') == 'profile-based':
        declared = {'enable': 'central', 'disable': 'policy'}.get(mode_values.get('central-nat'))

    def reference(role, name, paths, item):
        nonlocal references
        candidates = []
        if references >= MAX_REFERENCES:
            raise NormalizationError('assessment_limit')
        references += 1
        for path in paths:
            found = index.get((item.effective_scope, path, name), ())
            if references + len(found) > MAX_REFERENCES:
                raise NormalizationError('assessment_limit')
            references += len(found)
            candidates.extend(found)
        state = 'located' if len(candidates) == 1 else 'missing' if not candidates else 'ambiguous'
        if state != 'located':
            add(state + '_reference', item)
        add('dependency_semantics_unresolved', item)
        return NatReference(role, name, tuple(candidates), state)

    order = defaultdict(int)
    for item in items:
        t = by_table[item.table_id]
        if t.path not in _PATHS or not active:
            assessed.append(replace(item, disposition='not_selected' if t.path in _PATHS else 'pending'))
            continue
        if item.effective_scope != selected_scope:
            disposition = 'unresolved_scope' if item.effective_scope.kind == 'unresolved' else 'out_of_scope'
            if disposition == 'unresolved_scope':
                add(disposition, item)
            assessed.append(replace(item, disposition=disposition))
            continue
        before = len(issues)
        values, duplicates, accounting, refs = {}, set(), [], []
        if not item.key:
            add('invalid_declaration_name', item)
        if names[(item.effective_scope, t.path, item.key)] > 1:
            add('duplicate_name', item)
        if counts[(item.effective_scope, t.path)] > 1 or t.fields or mutations:
            add('declaration_context_unresolved', item)
        for f in item.fields:
            node = f.node
            if node.kind != 'statement' or len(node.tokens) < 3 or node.tokens[0] != 'set':
                add('field_mutation_unresolved', item)
            elif f.name in values:
                duplicates.add(f.name)
                add('duplicate_field', item)
            else:
                values[f.name] = node.tokens[2:]
                if t.path == _VIP and f.name not in _ALLOWED:
                    add('unsupported_vip_' + ('filter' if f.name in ('src-filter', 'service', 'srcintf-filter') else 'field'), item)
            accounting.append(replace(f, disposition='blocked'))
        for name in duplicates:
            values.pop(name, None)
        external = mapped = protocol = forward = None
        external_port = mapped_port = None
        translation = None
        if t.path == _VIP:
            for name in _REQUIRED:
                if name not in values:
                    missing(name, item, accounting)
            if values.get('type') != ('static-nat',):
                add('unsupported_vip_type', item)
            external, mapped = _address(values.get('extip', ())), _address(values.get('mappedip', ()))
            for name, value in (('extip', external), ('mappedip', mapped)):
                if value is None:
                    add('nonliteral_' + name, item)
            interface = values.get('extintf', ())
            if len(interface) == 1 and interface[0] and interface[0] != 'any':
                refs.append(reference('extintf', interface[0], (('system', 'interface'),), item))
            else:
                add('unknown_interface_binding', item)
            forward_value = values.get('portforward')
            if forward_value in (('enable',), ('disable',)):
                forward = forward_value[0]
            else:
                add('unknown_portforward', item)
            if forward == 'enable':
                for name in ('protocol', 'extport', 'mappedport'):
                    if name not in values:
                        missing(name, item, accounting)
                if values.get('protocol') in (('tcp',), ('udp',)):
                    protocol = values['protocol'][0]
                else:
                    add('unsupported_vip_protocol', item)
                external_port = _port(values.get('extport', ()))
                mapped_port = _port(values.get('mappedport', ()))
                if external_port is None or mapped_port is None:
                    add('unsupported_vip_port', item)
            elif any(name in values for name in ('protocol', 'extport', 'mappedport')):
                add('inapplicable_port_fields', item)
        else:
            add('unsupported_nat_declaration', item)
            if t.path == ('firewall', 'central-snat-map') and values.get('nat') in (('disable',), ('enable',)):
                translation = 'none' if values['nat'] == ('disable',) else 'enabled'
            if t.path == ('firewall', 'vipgrp'):
                for name in values.get('member', ()):
                    refs.append(reference('member', name, (_VIP, ('firewall', 'vipgrp')), item))
        # Dependency/effective blockers do not invalidate a complete literal declaration.
        resolution = {'missing_reference', 'ambiguous_reference', 'dependency_semantics_unresolved'}
        complete = t.path == _VIP and not any(i.code not in resolution for i in issues[before:])
        resources.append(NatResource(item.item_id, item.table_id, item.key, t.path[-1], order[item.table_id],
            item.source_scope, item.effective_scope, complete, external, mapped, forward, protocol,
            external_port, mapped_port, translation, tuple(refs)))
        order[item.table_id] += 1
        assessed.append(replace(item, disposition='normalized' if complete else 'blocked', fields=tuple(accounting)))
    return NatAssessment(parsed, selected_scope, selection, decisions, tuple(tables), tuple(assessed),
                         tuple(resources), NatMode(tuple(facts), declared, constraint), tuple(issues), bool(issues))


@dataclass(frozen=True, slots=True)
class FlowTuple:
    protocol: str = field(repr=False)
    source_ip: str = field(repr=False)
    source_port: int = field(repr=False)
    destination_ip: str = field(repr=False)
    destination_port: int = field(repr=False)


def conditional_destination_rewrite(vip: NatResource, packet: FlowTuple) -> FlowTuple | None:
    """Conditional literal DNAT only; caller must establish interface/applicability.

    None means no demonstrated rewrite, never deny/permit. No reverse rule follows.
    """
    if type(vip) is not NatResource or type(packet) is not FlowTuple:
        raise NormalizationError('invalid_input')
    if not vip.declaration_complete or packet.destination_ip != vip.external_ip:
        return None
    if vip.portforward == 'enable':
        if packet.protocol != vip.protocol or packet.destination_port != vip.external_port:
            return None
        return replace(packet, destination_ip=vip.mapped_ip, destination_port=vip.mapped_port)
    if vip.portforward == 'disable':
        return replace(packet, destination_ip=vip.mapped_ip)
    return None
