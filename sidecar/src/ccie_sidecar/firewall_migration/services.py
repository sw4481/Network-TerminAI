"""Source-only static service assessment; no target or execution authority."""
from collections import defaultdict
from dataclasses import dataclass, field, replace

from .fortios import ParsedConfig, Span
from .normalize import (
    SourceScope, FieldAccounting, InventoryItem, TableInventory, FeatureSelection,
    MemberReference, NormalizationError, _inputs, _inventory, _identity,
    _scope_valid, _scope_mutations, _resolve_groups,
)

MAX_PORT_CLAUSES = 500_000
MAX_REFERENCES = 500_000
MAX_DECISIONS = 100_000
_TRANSPORTS = ('tcp', 'udp', 'sctp')
_CUSTOM = ('firewall', 'service', 'custom')
_GROUP = ('firewall', 'service', 'group')


@dataclass(frozen=True, slots=True)
class PortRange:
    first: int = field(repr=False)
    last: int = field(repr=False)


@dataclass(frozen=True, slots=True)
class ProtocolDecision:
    item_id: str = field(repr=False)
    value: str = field(repr=False)


@dataclass(frozen=True, slots=True)
class SourcePortDecision:
    item_id: str = field(repr=False)
    transport: str = field(repr=False)
    clause_index: int
    source: PortRange = field(repr=False)


@dataclass(frozen=True, slots=True)
class DisabledTransportDecision:
    item_id: str = field(repr=False)
    transport: str = field(repr=False)


@dataclass(frozen=True, slots=True)
class ZeroPortDecision:
    item_id: str = field(repr=False)
    transport: str = field(repr=False)
    clause_index: int
    meaning: str = field(repr=False)  # literal, or singleton destination sentinel disabled


@dataclass(frozen=True, slots=True)
class NetworkProtocolDecision:
    item_id: str = field(repr=False)
    value: str = field(repr=False)


@dataclass(frozen=True, slots=True)
class SelectorDefaultDecision:
    item_id: str = field(repr=False)
    field_name: str = field(repr=False)
    value: int = field(repr=False)


@dataclass(frozen=True, slots=True)
class SelectorMeaningDecision:
    item_id: str = field(repr=False)
    field_name: str = field(repr=False)
    meaning: str = field(repr=False)


@dataclass(frozen=True, slots=True)
class Icmp6FieldsDecision:
    item_id: str = field(repr=False)
    meaning: str = field(repr=False)


@dataclass(frozen=True, slots=True)
class ServiceDecisions:
    source_sha256: str = field(repr=False)
    unscoped_binding: SourceScope | None = field(default=None, repr=False)
    protocols: tuple[ProtocolDecision, ...] = field(default=(), repr=False)
    source_ports: tuple[SourcePortDecision, ...] = field(default=(), repr=False)
    disabled_transports: tuple[DisabledTransportDecision, ...] = field(default=(), repr=False)
    zero_ports: tuple[ZeroPortDecision, ...] = field(default=(), repr=False)
    network_protocols: tuple[NetworkProtocolDecision, ...] = field(default=(), repr=False)
    selector_defaults: tuple[SelectorDefaultDecision, ...] = field(default=(), repr=False)
    selector_meanings: tuple[SelectorMeaningDecision, ...] = field(default=(), repr=False)
    icmp6_fields: tuple[Icmp6FieldsDecision, ...] = field(default=(), repr=False)


@dataclass(frozen=True, slots=True)
class PortClause:
    destination: PortRange = field(repr=False)
    source: PortRange = field(repr=False)
    clause_index: int
    field_span: Span
    source_provenance: str
    zero_provenance: str = 'explicit'


@dataclass(frozen=True, slots=True)
class TransportSpec:
    transport: str
    enabled: bool
    provenance: str
    clauses: tuple[PortClause, ...] = field(default=(), repr=False)


@dataclass(frozen=True, slots=True)
class NumericSelector:
    value: int | None = field(repr=False)
    any_value: bool
    provenance: str


@dataclass(frozen=True, slots=True)
class IcmpSelector:
    family: int
    type: NumericSelector = field(repr=False)
    code: NumericSelector = field(repr=False)
    field_provenance: str


@dataclass(frozen=True, slots=True)
class ServiceResource:
    item_id: str = field(repr=False)
    name: str = field(repr=False)
    kind: str
    transports: tuple[TransportSpec, ...] = field(default=(), repr=False)
    members: tuple[MemberReference, ...] = field(default=(), repr=False)
    ip_protocol: NumericSelector | None = field(default=None, repr=False)
    icmp: IcmpSelector | None = field(default=None, repr=False)


@dataclass(frozen=True, slots=True)
class ServiceIssue:
    code: str
    source_id: str = field(repr=False)
    span: Span
    transport: str | None = None
    clause_index: int | None = None
    blocking: bool = True
    selector_field: str | None = field(default=None, repr=False)


@dataclass(frozen=True, slots=True)
class ServiceAssessment:
    source: ParsedConfig = field(repr=False)
    selected_scope: SourceScope = field(repr=False)
    selection: FeatureSelection
    decisions: ServiceDecisions | None = field(repr=False)
    tables: tuple[TableInventory, ...] = field(repr=False)
    items: tuple[InventoryItem, ...] = field(repr=False)
    resources: tuple[ServiceResource, ...] = field(repr=False)
    issues: tuple[ServiceIssue, ...] = field(repr=False)
    blocked: bool
    assessment_only: bool = True


def _port_range(text):
    pieces = text.split('-', 2)
    if len(pieces) not in (1, 2):
        return None
    numbers = []
    for part in pieces:
        if not part or not part.isascii() or not part.isdigit():
            return None
        digits = part.lstrip('0') or '0'
        if len(digits) > 5 or int(digits) > 65535:
            return None
        numbers.append(int(digits))
    first, last = numbers[0], numbers[-1]
    return PortRange(first, last) if first <= last else None


def _clause(text):
    pieces = text.split(':', 2)
    if len(pieces) not in (1, 2):
        return None
    destination = _port_range(pieces[0])
    source = _port_range(pieces[1]) if len(pieces) == 2 else None
    if destination is None or (len(pieces) == 2 and source is None):
        return None
    return destination, source


def _zero(pair):
    return any(port is not None and port.first == port.last == 0 for port in pair)


def _decisions(parsed, decisions, items, tables):
    protocols, sources, disabled, zeros = {}, {}, set(), {}
    if decisions is None:
        return protocols, sources, disabled, zeros
    if type(decisions) is not ServiceDecisions:
        raise NormalizationError('invalid_decision')
    if decisions.source_sha256 != parsed.sha256:
        raise NormalizationError('stale_decision')
    if decisions.unscoped_binding is not None and not _scope_valid(decisions.unscoped_binding):
        raise NormalizationError('invalid_decision')
    groups = (decisions.protocols, decisions.source_ports, decisions.disabled_transports, decisions.zero_ports,
              decisions.network_protocols, decisions.selector_defaults, decisions.selector_meanings, decisions.icmp6_fields)
    if any(type(group) is not tuple for group in groups):
        raise NormalizationError('invalid_decision')
    if sum(map(len, groups)) + (decisions.unscoped_binding is not None) > MAX_DECISIONS:
        raise NormalizationError('assessment_limit')
    kinds = (ProtocolDecision, SourcePortDecision, DisabledTransportDecision, ZeroPortDecision)
    for kind, group in zip(kinds, groups):
        for answer in group:
            if type(answer) is not kind or type(answer.item_id) is not str or answer.item_id not in items:
                raise NormalizationError('invalid_decision')
            item = items[answer.item_id]
            if tables[item.table_id].path != _CUSTOM:
                raise NormalizationError('invalid_decision')
            if kind is ProtocolDecision:
                if (answer.value != 'TCP/UDP/SCTP' or answer.item_id in protocols
                        or any(f.name == 'protocol' for f in item.fields)):
                    raise NormalizationError('invalid_decision')
                protocols[answer.item_id] = answer.value
                continue
            if type(answer.transport) is not str or answer.transport not in _TRANSPORTS:
                raise NormalizationError('invalid_decision')
            fields = [f for f in item.fields if f.name == answer.transport + '-portrange']
            transport_key = (answer.item_id, answer.transport)
            if kind is DisabledTransportDecision:
                if fields or transport_key in disabled:
                    raise NormalizationError('invalid_decision')
                disabled.add(transport_key)
                continue
            if (type(answer.clause_index) is not int or answer.clause_index < 0 or len(fields) != 1
                    or fields[0].node.tokens[0] != 'set'
                    or answer.clause_index >= len(fields[0].node.tokens) - 2):
                raise NormalizationError('invalid_decision')
            key = (*transport_key, answer.clause_index)
            pair = _clause(fields[0].node.tokens[answer.clause_index + 2])
            if pair is None:
                raise NormalizationError('invalid_decision')
            if kind is SourcePortDecision:
                port = answer.source
                if (key in sources or pair[1] is not None or type(port) is not PortRange
                        or type(port.first) is not int or type(port.last) is not int
                        or not 0 <= port.first <= port.last <= 65535):
                    raise NormalizationError('invalid_decision')
                sources[key] = port
            else:
                if (key in zeros or not _zero(pair) or answer.meaning not in ('literal', 'disabled')
                        or answer.meaning == 'disabled' and (pair[1] is not None or len(fields[0].node.tokens) != 3)):
                    raise NormalizationError('invalid_decision')
                zeros[key] = answer.meaning
    if any(zeros.get(key) == 'disabled' for key in sources):
        raise NormalizationError('invalid_decision')
    return protocols, sources, disabled, zeros


_SELECTOR_LIMITS = {'protocol-number': 254, 'icmptype': 4_294_967_295, 'icmpcode': 255}


def _numeric(tokens, limit):
    if len(tokens) != 1 or not tokens[0].isascii() or not tokens[0].isdigit():
        return None
    digits = tokens[0].lstrip('0') or '0'
    if len(digits) > len(str(limit)):
        return None
    value = int(digits)
    return value if value <= limit else None


def _protocol_for(item, answers):
    fields = [f for f in item.fields if f.name == 'protocol']
    if not fields:
        return answers.get(item.item_id)
    tokens = fields[0].node.tokens
    return tokens[2] if len(fields) == 1 and len(tokens) == 3 and tokens[0] == 'set' else None


def _network_decisions(decisions, items, tables, port_answers, enabled):
    protocols, defaults, meanings, icmp6 = {}, {}, {}, {}
    if decisions is None:
        return protocols, defaults, meanings, icmp6
    groups = (decisions.network_protocols, decisions.selector_defaults, decisions.selector_meanings, decisions.icmp6_fields)
    if not enabled and any(groups):
        raise NormalizationError('invalid_decision')
    kinds = (NetworkProtocolDecision, SelectorDefaultDecision, SelectorMeaningDecision, Icmp6FieldsDecision)
    for kind, group in zip(kinds, groups):
        for answer in group:
            if (type(answer) is not kind or type(answer.item_id) is not str or answer.item_id not in items
                    or tables[items[answer.item_id].table_id].path != _CUSTOM):
                raise NormalizationError('invalid_decision')
            item = items[answer.item_id]
            if kind is NetworkProtocolDecision:
                if (answer.value not in ('IP', 'ICMP', 'ICMP6') or answer.item_id in protocols
                        or answer.item_id in port_answers[0] or any(f.name == 'protocol' for f in item.fields)):
                    raise NormalizationError('invalid_decision')
                protocols[answer.item_id] = answer.value
                continue
            protocol = _protocol_for(item, protocols)
            if kind is Icmp6FieldsDecision:
                if (protocol != 'ICMP6' or answer.item_id in icmp6
                        or answer.meaning not in ('icmpv6_type_code', 'unknown', 'not_applicable')):
                    raise NormalizationError('invalid_decision')
                icmp6[answer.item_id] = answer.meaning
                continue
            name = answer.field_name
            if (type(name) is not str or name not in _SELECTOR_LIMITS or
                    (protocol == 'IP' and name != 'protocol-number') or
                    (protocol in ('ICMP', 'ICMP6') and name == 'protocol-number') or
                    protocol not in ('IP', 'ICMP', 'ICMP6')):
                raise NormalizationError('invalid_decision')
            key = (answer.item_id, name)
            fields = [f for f in item.fields if f.name == name]
            if kind is SelectorDefaultDecision:
                if (key in defaults or fields or type(answer.value) is not int
                        or not 0 <= answer.value <= _SELECTOR_LIMITS[name]):
                    raise NormalizationError('invalid_decision')
                defaults[key] = answer.value
                continue
            value = defaults.get(key)
            if fields:
                node = fields[0].node
                if len(fields) != 1 or node.tokens[0] != 'set':
                    raise NormalizationError('invalid_decision')
                value = _numeric(node.tokens[2:], _SELECTOR_LIMITS[name])
            ambiguous = value == 0 if name == 'protocol-number' else value is not None and value >= 255
            if (key in meanings or not ambiguous or answer.meaning not in ('literal', 'any')
                    or name == 'icmptype' and value > 255 and answer.meaning == 'literal'):
                raise NormalizationError('invalid_decision')
            meanings[key] = answer.meaning
    if enabled:
        for transport_answers in port_answers[1:]:
            for key in transport_answers:
                if _protocol_for(items[key[0]], protocols) in ('IP', 'ICMP', 'ICMP6'):
                    raise NormalizationError('invalid_decision')
    return protocols, defaults, meanings, icmp6


def _network_resource(item, values, answers, accounting, add):
    _, defaults, meanings, icmp6 = answers
    protocol = values['protocol'][0]

    def selector(name, missing):
        key = (item.item_id, name)
        tokens = values.get(name)
        provenance = 'explicit'
        if tokens is None:
            value = defaults.get(key)
            if value is None:
                add(missing, item, selector_field=name)
                accounting.append(FieldAccounting(name, None, 'blocked', 'unknown'))
                return None
            provenance = 'operator'
            accounting.append(FieldAccounting(name, None, 'normalized', 'operator'))
        else:
            value = _numeric(tokens, _SELECTOR_LIMITS[name])
            if value is None:
                add('invalid_protocol_number' if name == 'protocol-number' else 'invalid_icmp_selector',
                    item, selector_field=name)
                return None
        ambiguous = value == 0 if name == 'protocol-number' else value >= 255
        meaning = meanings.get(key)
        if ambiguous and meaning is None:
            add('unknown_extended_icmp_type' if value > 255 else 'unknown_selector_sentinel',
                item, selector_field=name)
            return None
        return NumericSelector(None if meaning == 'any' else value, meaning == 'any',
                               'operator' if meaning is not None else provenance)

    if protocol == 'IP':
        number = selector('protocol-number', 'unknown_protocol_number')
        return ServiceResource(item.item_id, item.key, 'ip_protocol', ip_protocol=number) if number else None
    icmp_type = selector('icmptype', 'unknown_icmp_type')
    code = selector('icmpcode', 'unknown_icmp_code')
    verified = protocol == 'ICMP' or icmp6.get(item.item_id) == 'icmpv6_type_code'
    if not verified:
        add('unknown_icmp6_field_semantics', item)
    if icmp_type is None or code is None or not verified:
        return None
    semantics = IcmpSelector(4 if protocol == 'ICMP' else 6, icmp_type, code,
                             'explicit' if protocol == 'ICMP' else 'operator')
    return ServiceResource(item.item_id, item.key, 'icmp' if protocol == 'ICMP' else 'icmp6', icmp=semantics)


def _transports(item, values, answers, accounting, add, count):
    _, sources, disabled, zeros = answers
    result = []
    for transport in _TRANSPORTS:
        name = transport + '-portrange'
        clauses = values.get(name)
        if clauses is None:
            answered = (item.item_id, transport) in disabled
            if not answered:
                add('unknown_transport_default', item, transport)
            accounting.append(FieldAccounting(name, None, 'normalized' if answered else 'blocked',
                                              'operator' if answered else 'unknown'))
            if answered:
                result.append(TransportSpec(transport, False, 'operator'))
            continue
        count += len(clauses)
        if count > MAX_PORT_CLAUSES:
            raise NormalizationError('assessment_limit')
        parsed_clauses = []
        field_node = next(f.node for f in item.fields if f.name == name)
        sentinel = False
        for index, text in enumerate(clauses):
            pair = _clause(text)
            if pair is None:
                add('invalid_port_clause', item, transport, index)
                continue
            key = (item.item_id, transport, index)
            meaning = zeros.get(key)
            if _zero(pair) and meaning is None:
                add('unknown_zero_port', item, transport, index)
            if meaning == 'disabled':
                sentinel = True
                continue
            destination, source = pair
            provenance = 'explicit'
            if source is None:
                source = sources.get(key)
                provenance = 'operator'
                if source is None:
                    add('unknown_source_port', item, transport, index)
                    continue
            parsed_clauses.append(PortClause(destination, source, index, field_node.span, provenance,
                                              'operator' if meaning == 'literal' else 'explicit'))
        result.append(TransportSpec(transport, not sentinel, 'operator' if sentinel else 'explicit',
                                    tuple(parsed_clauses)))
    return tuple(result), count


def _assess_services(parsed, *, selected_scope, scope, decisions, network=False):
    """Shared source engine; public entrypoints choose the staged protocol set."""
    selection = _inputs(parsed, selected_scope, scope, None)
    if decisions is not None and type(decisions) is not ServiceDecisions:
        raise NormalizationError('invalid_decision')
    tables, items = _inventory(parsed, decisions.unscoped_binding if decisions else None)
    tables_by_id = {table.table_id: table for table in tables}
    by_id = {item.item_id: item for item in items}
    answers = _decisions(parsed, decisions, by_id, tables_by_id)
    network_answers = _network_decisions(decisions, by_id, tables_by_id, answers, network)
    protocols, _, _, _ = answers
    active = 'service_objects' in selection.selected + selection.approved_dependencies
    issues, invalid = [], set()

    def add(code, source, transport=None, clause_index=None, selector_field=None):
        source_id = source.item_id if isinstance(source, InventoryItem) else source.table_id
        issues.append(ServiceIssue(code, source_id, source.node.span, transport, clause_index,
                                   selector_field=selector_field))
        invalid.add(source_id)

    ambiguous_scope, ambiguous_tables = False, set()
    if active:
        for node, code in _scope_mutations(parsed, selected_scope):
            issues.append(ServiceIssue(code, _identity(parsed, node, ()), node.span))
            ambiguous_scope = True
    for table in tables:
        if table.feature != 'service_objects' or not active:
            continue
        if table.effective_scope.kind == 'unresolved':
            add('unresolved_scope', table)
        elif table.effective_scope == selected_scope and table.path in (_CUSTOM, _GROUP) and table.fields:
            add('ambiguous_table_semantics', table)
            ambiguous_tables.add((table.effective_scope, table.path))
    candidates, members, index = {}, {}, defaultdict(list)
    assessed, clause_count, reference_count = [], 0, 0
    for item in items:
        table = tables_by_id[item.table_id]
        relevant = item.feature == 'service_objects' and active
        selected = relevant and item.effective_scope == selected_scope
        disposition = 'pending'
        if item.feature == 'service_objects' and not active:
            disposition = 'not_selected'
        elif relevant and not selected:
            disposition = 'unresolved_scope' if item.effective_scope.kind == 'unresolved' else 'out_of_scope'
        if not selected:
            assessed.append(replace(item, disposition=disposition))
            continue
        if table.path not in (_CUSTOM, _GROUP):
            add('unsupported_service_table', item)
            assessed.append(replace(item, disposition='blocked'))
            continue
        index[(item.effective_scope, item.key)].append(item)
        if ambiguous_scope:
            add('ambiguous_scope_semantics', item)
        if (table.effective_scope, table.path) in ambiguous_tables:
            add('ambiguous_table_semantics', item)
        values, accounting = {}, []
        allowed = {'member'} if table.path == _GROUP else {'protocol', *(t + '-portrange' for t in _TRANSPORTS)}
        if network and table.path == _CUSTOM:
            allowed.update(_SELECTOR_LIMITS)
        for f in item.fields:
            node = f.node
            if node.kind != 'statement' or len(node.tokens) < 3 or node.tokens[0] != 'set':
                add('ambiguous_field_semantics', item)
                accounting.append(replace(f, disposition='blocked'))
                continue
            if f.name in values:
                add('duplicate_field', item)
                accounting.append(replace(f, disposition='blocked'))
                continue
            values[f.name] = node.tokens[2:]
            if f.name in {'comment', 'uuid', 'color'}:
                accounting.append(replace(f, disposition='retained_metadata'))
            elif f.name in allowed:
                accounting.append(replace(f, disposition='normalized'))
            else:
                add('unsupported_field', item)
                accounting.append(replace(f, disposition='blocked'))
        if table.path == _GROUP:
            names = values.get('member', ())
            reference_count += len(names)
            if reference_count > MAX_REFERENCES:
                raise NormalizationError('assessment_limit')
            if not names:
                add('missing_member', item)
            if len(set(names)) != len(names):
                add('duplicate_member', item)
            members[item.item_id] = names
            candidates[item.item_id] = ServiceResource(item.item_id, item.key, 'group')
        else:
            answered_protocol = network_answers[0].get(item.item_id, protocols.get(item.item_id))
            if answered_protocol is not None:
                values['protocol'] = (answered_protocol,)
                accounting.append(FieldAccounting('protocol', None, 'normalized', 'operator'))
            protocol = values.get('protocol')
            if protocol is None:
                add('unknown_protocol', item)
                accounting.append(FieldAccounting('protocol', None, 'blocked', 'unknown'))
            elif protocol != ('TCP/UDP/SCTP',) and not (network and protocol in (('IP',), ('ICMP',), ('ICMP6',))):
                add('unsupported_protocol', item)
            if network and protocol is not None:
                numeric_fields = {'protocol-number'} if protocol == ('IP',) else (
                    {'icmptype', 'icmpcode'} if protocol in (('ICMP',), ('ICMP6',)) else set())
                port_fields = {t + '-portrange' for t in _TRANSPORTS}
                material = set(values) & (set(_SELECTOR_LIMITS) | port_fields)
                permitted = port_fields if protocol == ('TCP/UDP/SCTP',) else numeric_fields
                if material - permitted:
                    add('incompatible_field', item)
            if protocol is None or protocol == ('TCP/UDP/SCTP',):
                transports, clause_count = _transports(item, values, answers, accounting, add, clause_count)
                if not any(t.enabled and t.clauses for t in transports):
                    add('empty_service', item)
                candidates[item.item_id] = ServiceResource(item.item_id, item.key, 'service', transports)
            elif network and protocol in (('IP',), ('ICMP',), ('ICMP6',)):
                resource = _network_resource(item, values, network_answers, accounting, add)
                if resource is not None:
                    candidates[item.item_id] = resource
        assessed.append(replace(item, fields=tuple(accounting)))
    for matches in index.values():
        if len(matches) > 1:
            for item in matches:
                add('duplicate_name', item)
    _resolve_groups(candidates, members, index, by_id, add, invalid)
    assessed = [replace(item, disposition='blocked', fields=tuple(
                    replace(f, disposition='blocked') if f.disposition == 'normalized' else f
                    for f in item.fields)) if item.item_id in invalid else
                replace(item, disposition='normalized') if item.item_id in candidates else item for item in assessed]
    resources = tuple(candidates[item.item_id] for item in items if item.item_id in candidates and item.item_id not in invalid)
    return ServiceAssessment(parsed, selected_scope, selection, decisions, tuple(tables), tuple(assessed),
                             resources, tuple(issues), bool(issues))


def assess_services(parsed: ParsedConfig, *, selected_scope: SourceScope, scope: dict,
                    decisions: ServiceDecisions | None = None) -> ServiceAssessment:
    """Transport-only staged assessment; not complete service source coverage."""
    return _assess_services(parsed, selected_scope=selected_scope, scope=scope, decisions=decisions)


def assess_protocol_services(parsed: ParsedConfig, *, selected_scope: SourceScope, scope: dict,
                             decisions: ServiceDecisions | None = None) -> ServiceAssessment:
    """Assess transport plus IP/ICMP selector declarations, never target bodies."""
    return _assess_services(parsed, selected_scope=selected_scope, scope=scope, decisions=decisions, network=True)
