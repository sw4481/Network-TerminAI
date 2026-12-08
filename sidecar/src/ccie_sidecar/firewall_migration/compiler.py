"""Private, bounded OFFLINE candidate bodies, never execution/storage authority.

No I/O, target selection, manager identifiers or worker integration. Source names,
addresses, reverse maps and logical identities must stay in protected local data.
"""
from collections import defaultdict, deque
from dataclasses import asdict, dataclass, field, replace

from . import services as _services
import hashlib
from ipaddress import IPv4Address, IPv4Network
import json
import re

from .fortios import ParsedConfig, ParseError, Span, parse_config
from .normalize import (NormalizationError, SourceScope, assess_addresses)

COMPILER_VERSION = 'objects-candidate-1'
DOC_PROFILE = 'cloud-examples-1.17.0'
MAX_RECORDS = 100_000
MAX_REFERENCES = 500_000
MAX_CANDIDATES = 100_000
MAX_NAME_BYTES = 16 * 1024 * 1024
MAX_RECORD_BYTES = 32 * 1024 * 1024
MAX_ISSUES = 500_000
_ADDRESS = ('firewall', 'address')
_GROUP = ('firewall', 'addrgrp')


class CompilationError(ValueError):
    """Fixed compiler-owned rejection; never interpolate source or causes."""

    def __init__(self, code):
        self.code = code
        super().__init__(f'Invalid offline object draft ({code}).')


@dataclass(frozen=True, slots=True)
class _Body:
    name: str = field(repr=False)
    kind: str
    value: str | None = field(default=None, repr=False)

    def to_dict(self):
        """Fresh candidate/header dictionary, not an HTTP request."""
        result = {'name': self.name, 'type': self.kind, 'overridable': False}
        if self.kind in ('Host', 'Network'):
            result['value'] = self.value
        return result


@dataclass(frozen=True, slots=True)
class _Dependency:
    symbol: str = field(repr=False)
    source_id: str | None = field(repr=False)
    draft_id: str | None = field(repr=False)
    kind: str | None


@dataclass(frozen=True, slots=True)
class _Issue:
    code: str
    source_id: str | None = field(repr=False)
    span: Span | None


@dataclass(frozen=True, slots=True)
class _Record:
    source_id: str = field(repr=False)
    table_id: str = field(repr=False)
    draft_id: str = field(repr=False)
    source_name: str = field(repr=False)
    source_scope: SourceScope = field(repr=False)
    effective_scope: SourceScope = field(repr=False)
    table_path: tuple[str, ...] = field(repr=False)
    span: Span
    source_type: str  # fixed classification, never arbitrary source operand
    status: str
    reasons: tuple[str, ...]
    generated_name: str | None = field(repr=False)
    original_ipv4: tuple[str, ...] = field(repr=False)
    canonical_ipv4: str | None = field(repr=False)
    range_endpoints: tuple[str, ...] = field(repr=False)
    dependencies: tuple[_Dependency, ...] = field(repr=False)
    body: _Body | None = field(repr=False)
    admitted: bool = False
    post_ready: bool = field(default=False, init=False)


@dataclass(frozen=True, slots=True)
class _Draft:
    fingerprint: str = field(repr=False)
    source_sha256: str = field(repr=False)
    selected_scope: SourceScope = field(repr=False)
    selection: tuple[tuple[str, ...], ...]
    records: tuple[_Record, ...] = field(repr=False)
    reverse_map: tuple[tuple[str, str, str], ...] = field(repr=False)
    issues: tuple[_Issue, ...] = field(repr=False)
    blocked: bool
    compiler_version: str = field(default=COMPILER_VERSION, init=False)
    doc_profile: str = field(default=DOC_PROFILE, init=False)
    draft: bool = field(default=True, init=False)
    source_only: bool = field(default=True, init=False)
    runnable: bool = field(default=False, init=False)
    target_verified: bool = field(default=False, init=False)
    full_schema_validated: bool = field(default=False, init=False)
    approval: bool = field(default=False, init=False)


def _digest(value):
    return hashlib.sha256(json.dumps(value, ensure_ascii=True, separators=(',', ':'),
                                     sort_keys=True).encode()).hexdigest()


def _name_digest(identity):
    """Private collision-test seam; collisions block, never merge or add counters."""
    return _digest(identity)[:24]


def _name(item, kind):
    slug = re.sub('[^a-z0-9_]+', '_', item.key.lower()).strip('_')[:24] or 'object'
    identity = (COMPILER_VERSION, item.item_id, item.effective_scope.kind,
                item.effective_scope.vdom, kind, item.key)
    return kind.lower() + '_' + slug + '_' + _name_digest(identity)


def _preflight(parsed):
    """Count BEFORE output records/names/refs are allocated; never truncate."""
    edits = refs = names = retained = 0
    todo = list(parsed.nodes)
    while todo:
        node = todo.pop()
        if node.kind == 'edit':
            edits += 1
            names += len(node.tokens[1].encode('utf-8')) + 64
        if node.kind == 'statement' and len(node.tokens) >= 2 and node.tokens[1] == 'member':
            refs += len(node.tokens) - 2
            retained += sum(len(t.encode('utf-8')) + 256 for t in node.tokens[2:])
        retained += 512 if node.kind == 'edit' else 0
        if (edits > min(MAX_RECORDS, 100_000) or refs > min(MAX_REFERENCES, 500_000)
                or names > MAX_NAME_BYTES or retained + names > MAX_RECORD_BYTES):
            raise CompilationError('compiler_limit')
        todo.extend(node.children)
    return retained + names


def _literal(item, path):
    """Only explicit unambiguous operands. Unknown fields never copied."""
    values = defaultdict(list)
    for f in item.fields:
        n = f.node
        if n is not None and n.kind == 'statement' and len(n.tokens) >= 3:
            if path == _GROUP and f.name == 'member':
                values['member'].append(n.tokens[2:])
            elif n.tokens[0] == 'set' and f.name in ('type', 'subnet', 'start-ip', 'end-ip'):
                values[f.name].append(n.tokens[2:])
    if path == _GROUP:
        # Repeated member mutations cannot be reconstructed safely.
        members = tuple(v for group in values['member'] for v in group)
        return 'group', None, (), None, (), members
    if path != _ADDRESS:
        return 'unsupported', None, (), None, (), ()
    kind = values['type']
    if kind == [('ipmask',)] and len(values['subnet']) == 1:
        original = values['subnet'][0]
        if len(original) == 2:
            try:
                ip, mask = IPv4Address(original[0]), IPv4Address(original[1])
                inverse = (~int(mask)) & 0xffffffff
                if inverse & (inverse + 1) == 0:
                    network = IPv4Network((int(ip), int(mask).bit_count()), strict=False)
                    target_kind = 'Host' if network.prefixlen == 32 else 'Network'
                    return ('ipmask', target_kind, original, str(network), (), ())
            except ValueError:
                pass
    if kind == [('iprange',)] and len(values['start-ip']) == len(values['end-ip']) == 1:
        start, end = values['start-ip'][0], values['end-ip'][0]
        if len(start) == len(end) == 1:
            try:
                a, b = IPv4Address(start[0]), IPv4Address(end[0])
                if int(a) <= int(b):
                    return 'iprange', None, (), None, (str(a), str(b)), ()
            except ValueError:
                pass
    classification = kind[0][0] if (len(kind) == 1 and len(kind[0]) == 1 and kind[0][0] in
                                      ('ipmask', 'iprange', 'fqdn', 'dynamic', 'geography',
                                       'interface-subnet', 'wildcard', 'mac')) else 'unsupported'
    return classification, None, (), None, (), ()


def compile_ipv4_objects(parsed, *, selected_scope, scope, decisions=None):
    """Reparse original bytes, assess source admission, return a private frozen draft.

    Only network_objects may be selected; other features must be explicitly
    excluded. The all-excluded case remains accounted but blocked. No loaded
    assessment, AST claims or target-supplied names confer source authority.
    """
    if type(parsed) is not ParsedConfig or type(parsed.source) is not bytes:
        raise CompilationError('invalid_input')
    if type(parsed.sha256) is not str or hashlib.sha256(parsed.source).hexdigest() != parsed.sha256:
        raise CompilationError('source_hash')
    try:
        fresh = parse_config(parsed.source)
        retained_bytes = _preflight(fresh)
        assessment = assess_addresses(fresh, selected_scope=selected_scope, scope=scope, decisions=decisions)
    except (ParseError, NormalizationError) as exc:
        code = exc.code
        # Both parsers/assessors expose fixed owned codes, no raw values.
        raise CompilationError(code) from None
    selection = assessment.selection
    if (selection.approved_dependencies or set(selection.selected) - {'network_objects'}):
        raise CompilationError('objects_only_scope')
    if decisions and decisions.unscoped_binding is not None and decisions.unscoped_binding != selected_scope:
        raise CompilationError('scope_binding')
    active = 'network_objects' in selection.selected
    tables = {t.table_id: t for t in assessment.tables}
    reasons = defaultdict(list)
    if (len(assessment.issues) > MAX_ISSUES
            or retained_bytes + len(assessment.issues) * 256 > MAX_RECORD_BYTES):
        raise CompilationError('compiler_limit')
    issues = [_Issue(i.code, i.source_id, i.span) for i in assessment.issues]
    for i in issues:
        reasons[i.source_id].append(i.code)

    def add(code, source_id=None, span=None):
        if code not in reasons[source_id]:
            if (len(issues) >= MAX_ISSUES
                    or retained_bytes + (len(issues) + 1) * 256 > MAX_RECORD_BYTES):
                raise CompilationError('compiler_limit')
            reasons[source_id].append(code)
            issues.append(_Issue(code, source_id, span))

    # Unknown non-wrapper tables are conservatively object-relevant. Even empty
    # unsupported family tables must not produce a false-clear objects scope.
    unsupported_tables = set()
    for t in assessment.tables:
        relevant = t.feature == 'network_objects' or (t.feature is None and bool(t.path))
        if active and relevant and t.effective_scope in (selected_scope, SourceScope('unresolved')):
            if t.path not in (_ADDRESS, _GROUP):
                unsupported_tables.add(t.table_id)
                add('unsupported_address_table', t.table_id, t.node.span)
    records, member_lists, index = [], {}, defaultdict(list)
    candidate_count = 0
    for item in assessment.items:
        table = tables[item.table_id]
        relevant = item.feature == 'network_objects' or (table.feature is None and bool(table.path))
        status = 'excluded'
        body = name = canonical = None
        original = endpoints = members = ()
        source_type = 'unassessed'
        if relevant and active:
            if item.effective_scope != selected_scope:
                status = 'blocked_no_candidate' if item.effective_scope.kind == 'unresolved' else 'out_of_scope'
                if status == 'blocked_no_candidate':
                    add('unresolved_scope', item.item_id, item.node.span)
            else:
                status = 'blocked_no_candidate'
                source_type, kind, original, canonical, endpoints, members = _literal(item, table.path)
                index[item.key].append(item.item_id)
                if table.path == _GROUP:
                    kind = 'NetworkGroup'
                    member_lists[item.item_id] = members
                if item.table_id in unsupported_tables:
                    add('unsupported_address_table', item.item_id, item.node.span)
                if endpoints:
                    add('range_inclusive_unverified', item.item_id, item.node.span)
                if kind:
                    candidate_count += 1
                    if candidate_count > MAX_CANDIDATES:
                        raise CompilationError('compiler_limit')
                    name = _name(item, kind)
                    value = canonical.split('/')[0] if kind == 'Host' else canonical
                    body = _Body(name, kind, value)
                    status = 'blocked_candidate' if item.disposition != 'normalized' else (
                        'candidate_template' if kind == 'NetworkGroup' else 'candidate')
                elif not reasons[item.item_id]:
                    add('no_explicit_safe_candidate', item.item_id, item.node.span)
        records.append(_Record(item.item_id, item.table_id, 'draft_' + _digest((COMPILER_VERSION, item.item_id)),
                               item.key, item.source_scope, item.effective_scope,
                               table.path if table.path in (_ADDRESS, _GROUP, ('firewall', 'address6'),
                                                            ('firewall', 'addrgrp6')) else ('unsupported',), item.node.span,
                               source_type, status, (), name, original, canonical, endpoints, (), body))
    by_id = {r.source_id: r for r in records}
    names = defaultdict(list)
    for r in records:
        if r.generated_name:
            names[r.generated_name.casefold()].append(r)
    for matches in names.values():
        if len(matches) > 1:
            for r in matches:
                add('candidate_name_collision', r.source_id, r.span)
    reverse, dependencies = defaultdict(list), {}
    for source_id, symbols in member_lists.items():
        refs = []
        for symbol in symbols:
            matches = index[symbol]
            child = by_id[matches[0]] if len(matches) == 1 else None
            kind = child.body.kind if child and child.body else None
            refs.append(_Dependency(symbol, child.source_id if child else None,
                                    child.draft_id if child else None, kind))
            if child:
                reverse[child.source_id].append(source_id)
            if child and child.source_type == 'group':
                add('nested_group_unsupported', source_id, by_id[source_id].span)
            elif not child or kind not in ('Host', 'Network'):
                add('unsupported_dependency', source_id, by_id[source_id].span)
        dependencies[source_id] = tuple(refs)
    invalid = {r.source_id for r in records if reasons[r.source_id] or r.status.startswith('blocked')}
    queue = deque(invalid)
    while queue:
        for parent in reverse[queue.popleft()]:
            add('blocked_dependency', parent, by_id[parent].span)
            if parent not in invalid:
                invalid.add(parent)
                queue.append(parent)
    final = []
    for r in records:
        status = r.status
        if r.source_id in invalid:
            status = 'blocked_candidate' if r.body else 'blocked_no_candidate'
        final.append(replace(r, status=status, reasons=tuple(reasons[r.source_id]),
                             dependencies=dependencies.get(r.source_id, ()),
                             admitted=status in ('candidate', 'candidate_template')))
    if not active:
        add('empty_selection')
    elif not any(r.status not in ('excluded', 'out_of_scope') for r in final):
        add('empty_selected_inventory')
    decisions_key = None if decisions is None else (
        decisions.source_sha256,
        None if decisions.unscoped_binding is None else (decisions.unscoped_binding.kind, decisions.unscoped_binding.vdom),
        tuple((d.item_id, d.value) for d in decisions.address_types))
    selected = (selection.selected, selection.excluded, selection.approved_dependencies)
    fingerprint = _digest((COMPILER_VERSION, DOC_PROFILE, fresh.sha256,
                           (selected_scope.kind, selected_scope.vdom), selected, decisions_key))
    return _Draft(fingerprint, fresh.sha256, selected_scope, selected, tuple(final),
                  tuple((r.source_id, r.source_name, r.generated_name) for r in final if r.generated_name),
                  tuple(issues), bool(issues) or bool(invalid))


SERVICE_COMPILER_VERSION = 'services-candidate-1'
_SERVICE_CUSTOM = ('firewall', 'service', 'custom')
_SERVICE_GROUP = ('firewall', 'service', 'group')


@dataclass(frozen=True, slots=True)
class _PortBody:
    name: str = field(repr=False)
    protocol: str
    port: str = field(repr=False)

    def to_dict(self):
        # Local candidate policy: strings, not a claim numeric examples are invalid.
        return {'name': self.name, 'type': 'ProtocolPortObject',
                'protocol': self.protocol, 'port': self.port, 'overridable': False}


@dataclass(frozen=True, slots=True)
class _ServiceComponent:
    transport: str
    clause: _services.PortClause = field(repr=False)
    field_index: int
    source_body: _PortBody | None = field(default=None, repr=False)
    destination_body: _PortBody | None = field(default=None, repr=False)


@dataclass(frozen=True, slots=True)
class _ServiceOperand:
    """Every source clause occurrence, including unresolved/invalid operands."""
    transport: str
    field_index: int
    clause_index: int
    span: Span
    destination: _services.PortRange | None = field(repr=False)
    source: _services.PortRange | None = field(repr=False)
    provenance: str


@dataclass(frozen=True, slots=True)
class _ServiceRecord:
    source_id: str = field(repr=False)
    table_id: str = field(repr=False)
    draft_id: str = field(repr=False)
    source_name: str = field(repr=False)
    source_scope: SourceScope = field(repr=False)
    effective_scope: SourceScope = field(repr=False)
    span: Span
    source_type: str
    status: str
    reasons: tuple[str, ...]
    # Typed source semantics, including blocked SCTP/IP/ICMP selectors; no AST.
    resource: _services.ServiceResource | None = field(repr=False)
    components: tuple[_ServiceComponent, ...] = field(repr=False)
    operands: tuple[_ServiceOperand, ...] = field(repr=False)
    selectors: tuple[tuple[str, int | None, Span], ...] = field(repr=False)
    dependencies: tuple[_Dependency, ...] = field(repr=False)
    generated_name: str | None = field(repr=False)
    admitted: bool = False
    post_ready: bool = field(default=False, init=False)


@dataclass(frozen=True, slots=True)
class _ServiceDraft:
    fingerprint: str = field(repr=False)
    source_sha256: str = field(repr=False)
    selected_scope: SourceScope = field(repr=False)
    selection: tuple[tuple[str, ...], ...]
    records: tuple[_ServiceRecord, ...] = field(repr=False)
    issues: tuple[_Issue, ...] = field(repr=False)
    blocked: bool
    compiler_version: str = field(default=SERVICE_COMPILER_VERSION, init=False)
    doc_profile: str = field(default=DOC_PROFILE, init=False)
    draft: bool = field(default=True, init=False)
    source_only: bool = field(default=True, init=False)
    runnable: bool = field(default=False, init=False)
    target_verified: bool = field(default=False, init=False)
    full_schema_validated: bool = field(default=False, init=False)
    approval: bool = field(default=False, init=False)


def _service_preflight(parsed):
    retained = _preflight(parsed)
    components = references = candidates = selectors = grammar = 0
    todo = list(parsed.nodes)
    while todo:
        n = todo.pop()
        # Bound assessment field accounting and duplicate/unknown/mutation
        # issues too, before the assessor allocates them (not after dedup).
        grammar += 1
        retained += 2048
        if n.kind == 'edit':
            candidates += 1  # conservative allowance for a possible group header
        if n.kind == 'statement' and len(n.tokens) >= 2:
            count = max(0, len(n.tokens) - 2)
            if n.tokens[1] in ('tcp-portrange', 'udp-portrange', 'sctp-portrange'):
                components += count
                candidates += 2 * count
            if n.tokens[1] == 'member':
                references += count
            if n.tokens[1] in _services._SELECTOR_LIMITS:
                selectors += 1  # every occurrence, including repeated/malformed mutations
        if (grammar * 8 + components * 3 + references * 2 > MAX_ISSUES
                or candidates > MAX_CANDIDATES or components + selectors + references > MAX_RECORDS
                or references > MAX_REFERENCES or candidates * 64 > MAX_NAME_BYTES
                or retained + components * 2048 + (references + selectors) * 512 + candidates * 256 > MAX_RECORD_BYTES):
            raise CompilationError('compiler_limit')
        todo.extend(n.children)
    return retained + components * 2048 + (references + selectors) * 512 + candidates * 256


def compile_service_objects(parsed, *, selected_scope, scope, decisions=None):
    """Separate service-only offline draft. Exact pairs are NOT access rules.

    Source assessment is authoritative for admission. Its bounded typed helpers
    also retain valid components of blocked services, never admitting a subset.
    """
    if type(parsed) is not ParsedConfig or type(parsed.source) is not bytes:
        raise CompilationError('invalid_input')
    if type(parsed.sha256) is not str or hashlib.sha256(parsed.source).hexdigest() != parsed.sha256:
        raise CompilationError('source_hash')
    try:
        fresh = parse_config(parsed.source)
        retained = _service_preflight(fresh)
        a = _services.assess_protocol_services(fresh, selected_scope=selected_scope, scope=scope,
                                               decisions=decisions)
    except (ParseError, NormalizationError) as exc:
        raise CompilationError(exc.code) from None
    if a.selection.approved_dependencies or set(a.selection.selected) - {'service_objects'}:
        raise CompilationError('services_only_scope')
    if decisions and decisions.unscoped_binding is not None and decisions.unscoped_binding != selected_scope:
        raise CompilationError('scope_binding')
    active = 'service_objects' in a.selection.selected
    tables = {t.table_id: t for t in a.tables}
    _, original_items = _services._inventory(fresh, decisions.unscoped_binding if decisions else None)
    items = {i.item_id: i for i in original_items}
    dispositions = {i.item_id: i.disposition for i in a.items}
    issues, reasons = [], defaultdict(list)

    def add(code, source_id=None, span=None):
        if code in reasons[source_id]:
            return
        if len(issues) >= MAX_ISSUES or retained + (len(issues) + 1) * 256 > MAX_RECORD_BYTES:
            raise CompilationError('compiler_limit')
        reasons[source_id].append(code)
        issues.append(_Issue(code, source_id, span))

    for issue in a.issues:
        add(issue.code, issue.source_id, issue.span)
    for t in a.tables:
        relevant = t.feature == 'service_objects' or (t.feature is None and bool(t.path))
        if active and relevant and t.effective_scope in (selected_scope, SourceScope('unresolved')):
            if t.path not in (_SERVICE_CUSTOM, _SERVICE_GROUP):
                add('unsupported_service_table', t.table_id, t.node.span)
    answers = _services._decisions(fresh, decisions, items, tables)
    network_answers = _services._network_decisions(decisions, items, tables, answers, True)
    resources = {r.item_id: r for r in a.resources}
    records, symbols, index = [], {}, defaultdict(list)
    for i in original_items:
        table = tables[i.table_id]
        relevant = i.feature == 'service_objects' or (table.feature is None and bool(table.path))
        status, resource, parts = 'excluded', None, ()
        operands, selectors = [], []
        kind = 'unassessed'
        if active and relevant:
            status = 'out_of_scope'
            if i.effective_scope.kind == 'unresolved':
                status = 'blocked_no_candidate'
                add('unresolved_scope', i.item_id, i.node.span)
            elif i.effective_scope == selected_scope:
                status = 'blocked_no_candidate'
                index[i.key].append(i.item_id)
                resource = resources.get(i.item_id)
                values = {}
                for f in i.fields:
                    n = f.node
                    if n and n.kind == 'statement' and len(n.tokens) >= 3 and n.tokens[0] == 'set':
                        if f.name in ('protocol', 'tcp-portrange', 'udp-portrange', 'sctp-portrange',
                                      'protocol-number', 'icmptype', 'icmpcode'):
                            values[f.name] = n.tokens[2:]
                if table.path == _SERVICE_CUSTOM:
                    for field_index, f in enumerate(i.fields):
                        n = f.node
                        if n.kind != 'statement':
                            continue
                        if f.name in ('tcp-portrange', 'udp-portrange', 'sctp-portrange'):
                            for clause_index, token in enumerate(n.tokens[2:]):
                                pair = _services._clause(token)
                                if pair and any(p is not None and p.first == 0 for p in pair):
                                    add('zero_port_unverified', i.item_id, n.span)
                                operands.append(_ServiceOperand(f.name[:-10], field_index, clause_index,
                                    n.span, pair[0] if pair else None, pair[1] if pair else None,
                                    'unresolved_mutation' if n.tokens[0] != 'set' else
                                    'explicit' if pair and pair[1] is not None else 'unresolved'))
                        elif f.name in _services._SELECTOR_LIMITS:
                            selectors.append((f.name, _services._numeric(n.tokens[2:], _services._SELECTOR_LIMITS[f.name]), n.span))
                protocol = _services._protocol_for(i, network_answers[0]) or answers[0].get(i.item_id)
                if table.path == _SERVICE_GROUP:
                    kind = 'group'
                    # Preserve every member mutation and order, even if invalid.
                    symbols[i.item_id] = tuple(v for f in i.fields if f.name == 'member'
                                              for v in f.node.tokens[2:])
                elif table.path == _SERVICE_CUSTOM:
                    if protocol == 'TCP/UDP/SCTP':
                        # Build from ordered occurrences, not last-write field values
                        # or the assessor's fixed transport order. Admission still
                        # requires the original whole-source assessment to pass.
                        ordered, by_transport = [], defaultdict(list)
                        for operand in operands:
                            key = (i.item_id, operand.transport, operand.clause_index)
                            source_port = operand.source or answers[1].get(key)
                            if (operand.destination is None or source_port is None
                                    or answers[3].get(key) == 'disabled'):
                                continue
                            mutation = i.fields[operand.field_index].node.tokens[0] != 'set'
                            provenance = ('unresolved_mutation' if mutation else
                                          'explicit' if operand.source is not None else 'operator')
                            clause = _services.PortClause(operand.destination, source_port,
                                operand.clause_index, operand.span, provenance,
                                'operator' if answers[3].get(key) == 'literal' else 'explicit')
                            ordered.append(_ServiceComponent(operand.transport, clause, operand.field_index))
                            by_transport[operand.transport].append(clause)
                        parts = tuple(ordered)
                        transports = []
                        present = set()
                        for f in i.fields:
                            if f.name not in ('tcp-portrange', 'udp-portrange', 'sctp-portrange'):
                                continue
                            transport = f.name[:-10]
                            if transport in present:
                                continue
                            present.add(transport)
                            disabled = answers[3].get((i.item_id, transport, 0)) == 'disabled'
                            provenance = ('operator' if disabled else 'explicit'
                                          if f.node.tokens[0] == 'set' else 'unresolved_mutation')
                            transports.append(_services.TransportSpec(transport, not disabled,
                                provenance, tuple(by_transport[transport])))
                        for transport in ('tcp', 'udp', 'sctp'):
                            if transport not in present and (i.item_id, transport) in answers[2]:
                                transports.append(_services.TransportSpec(transport, False, 'operator'))
                        resource = _services.ServiceResource(i.item_id, i.key, 'service', tuple(transports))
                    elif resource is None and protocol in ('IP', 'ICMP', 'ICMP6'):
                        values['protocol'] = (protocol,)
                        resource = _services._network_resource(i, values, network_answers, [],
                            lambda code, item, **kwargs: add(code, item.item_id, item.node.span))
                    kind = resource.kind if resource else {'IP': 'ip_protocol', 'ICMP': 'icmp', 'ICMP6': 'icmp6'}.get(protocol, 'unsupported')
                    if resource and resource.kind == 'service':
                        for t in resource.transports:
                            if t.enabled and t.transport not in ('tcp', 'udp'):
                                add('unsupported_transport', i.item_id, i.node.span)
                        for part in parts:
                            if part.clause.source_provenance != 'explicit':
                                add('source_port_not_explicit', i.item_id, part.clause.field_span)
                            pair = (part.clause.source, part.clause.destination)
                            if any(p.first != p.last for p in pair):
                                add('port_interval_unverified', i.item_id, part.clause.field_span)
                            if any(p.first == 0 for p in pair):
                                add('zero_port_unverified', i.item_id, part.clause.field_span)
                        if not parts:
                            add('empty_service', i.item_id, i.node.span)
                    else:
                        add('unsupported_service_selector', i.item_id, i.node.span)
                else:
                    add('unsupported_service_table', i.item_id, i.node.span)
                if dispositions[i.item_id] != 'normalized':
                    add('source_not_admitted', i.item_id, i.node.span)
                if not reasons[i.item_id]:
                    status = 'candidate_template' if kind == 'group' else 'candidate'
        records.append(_ServiceRecord(i.item_id, i.table_id,
            'draft_' + _digest((SERVICE_COMPILER_VERSION, i.item_id)), i.key, i.source_scope,
            i.effective_scope, i.node.span, kind, status, (), resource, parts,
            tuple(operands), tuple(selectors), (), None))
    by_id = {r.source_id: r for r in records}
    dependencies, reverse = {}, defaultdict(list)
    for source_id, members in symbols.items():
        deps = []
        for symbol in members:
            matches = index[symbol]
            child = by_id[matches[0]] if len(matches) == 1 else None
            deps.append(_Dependency(symbol, child.source_id if child else None,
                                    child.draft_id if child else None, child.source_type if child else None))
            if child:
                reverse[child.source_id].append(source_id)
            if child and child.source_type == 'group':
                add('nested_group_unsupported', source_id, by_id[source_id].span)
            elif not child or child.source_type != 'service':
                add('unsupported_dependency', source_id, by_id[source_id].span)
        dependencies[source_id] = tuple(deps)
    # Names include role AND clause identity; digest collisions never merge pairs.
    names, prepared = defaultdict(list), []
    for r in records:
        parts, group_name = [], None
        if r.status in ('candidate', 'candidate_template') and not reasons[r.source_id]:
            def name(role, transport='', clause_index=-1, field_index=-1):
                identity = (SERVICE_COMPILER_VERSION, r.source_id, role, transport, field_index, clause_index)
                value = 'svc_' + role + '_' + _name_digest(identity)
                names[value.casefold()].append(r.source_id)
                return value
            if r.source_type == 'group':
                group_name = name('group')
            for p in r.components:
                parts.append(replace(p,
                    source_body=_PortBody(name('source', p.transport, p.clause.clause_index, p.field_index), p.transport.upper(), str(p.clause.source.first)),
                    destination_body=_PortBody(name('destination', p.transport, p.clause.clause_index, p.field_index), p.transport.upper(), str(p.clause.destination.first))))
        prepared.append(replace(r, components=tuple(parts) if parts else r.components, generated_name=group_name))
    for matches in names.values():
        if len(matches) > 1:
            for source_id in matches:
                add('candidate_name_collision', source_id, by_id[source_id].span)
    invalid = {r.source_id for r in records if reasons[r.source_id] or r.status.startswith('blocked')}
    queue = deque(invalid)
    while queue:
        for parent in reverse[queue.popleft()]:
            add('blocked_dependency', parent, by_id[parent].span)
            if parent not in invalid:
                invalid.add(parent)
                queue.append(parent)
    final = []
    for r in prepared:
        blocked = r.source_id in invalid
        final.append(replace(r, status='blocked_no_candidate' if blocked else r.status,
            reasons=tuple(reasons[r.source_id]), dependencies=dependencies.get(r.source_id, ()),
            components=tuple(replace(p, source_body=None, destination_body=None) for p in r.components) if blocked else r.components,
            generated_name=None if blocked else r.generated_name,
            admitted=not blocked and r.status in ('candidate', 'candidate_template')))
    if not active:
        add('empty_selection')
    elif not any(r.status not in ('excluded', 'out_of_scope') for r in records):
        add('empty_selected_inventory')
    selected = (a.selection.selected, a.selection.excluded, a.selection.approved_dependencies)
    fingerprint = _digest((SERVICE_COMPILER_VERSION, DOC_PROFILE, fresh.sha256,
                           (selected_scope.kind, selected_scope.vdom), selected,
                           asdict(decisions) if decisions else None))
    return _ServiceDraft(fingerprint, fresh.sha256, selected_scope, selected, tuple(final),
                         tuple(issues), bool(issues) or bool(invalid))
