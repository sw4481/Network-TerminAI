"""In-memory source declarations, never effective forwarding or execution authority.

Source-bearing attributes (including retained ASTs) are private, not log data.
"""
from collections import defaultdict, deque
from dataclasses import dataclass, field, replace
from ipaddress import IPv4Address, IPv4Network

from .fortios import ParsedConfig
from .normalize import (
    SourceScope, SourceDecisions, FeatureSelection, FieldAccounting, TableInventory,
    InventoryItem, Issue, MemberReference, NormalizationError, MAX_REFERENCES,
    _inputs, _inventory, _identity, _scope_mutations,
)

_INTERFACE = ('system', 'interface')
_ZONE = ('system', 'zone')
_ROUTE = ('router', 'static')
_FEATURES = ('interfaces_zones', 'static_routes')
_UNSUPPORTED_ROUTING = {('router', 'policy'), ('router', 'policy6')}


def _feature(table):
    # Local related-semantics blocker, not a new generic inventory category.
    return 'static_routes' if table.path in _UNSUPPORTED_ROUTING else table.feature


_ALLOWED = {
    _INTERFACE: {'type', 'mode', 'status', 'vdom', 'ip', 'interface', 'vlanid'},
    _ZONE: {'interface'},
    _ROUTE: {'dst', 'gateway', 'device', 'status'},
}


@dataclass(frozen=True, slots=True)
class NetworkDecisions:
    source_sha256: str = field(repr=False)
    unscoped_binding: SourceScope | None = field(default=None, repr=False)


@dataclass(frozen=True, slots=True)
class NetworkResource:
    item_id: str = field(repr=False)
    name: str = field(repr=False)
    kind: str
    assigned_scope: SourceScope = field(repr=False)
    mode: str | None = field(default=None, repr=False)
    status: str | None = field(default=None, repr=False)
    address: str | None = field(default=None, repr=False)
    netmask: str | None = field(default=None, repr=False)
    prefix_length: int | None = field(default=None, repr=False)
    vlan_id: int | None = field(default=None, repr=False)
    parent: MemberReference | None = field(default=None, repr=False)
    members: tuple[MemberReference, ...] = field(default=(), repr=False)
    destination: str | None = field(default=None, repr=False)
    gateway: str | None = field(default=None, repr=False)
    device: MemberReference | None = field(default=None, repr=False)


@dataclass(frozen=True, slots=True)
class NetworkAssessment:
    source: ParsedConfig = field(repr=False)
    selected_scope: SourceScope = field(repr=False)
    selection: FeatureSelection
    decisions: NetworkDecisions | None = field(repr=False)
    tables: tuple[TableInventory, ...] = field(repr=False)
    items: tuple[InventoryItem, ...] = field(repr=False)
    resources: tuple[NetworkResource, ...] = field(repr=False)
    issues: tuple[Issue, ...] = field(repr=False)
    blocked: bool
    assessment_only: bool = True
    effective_resolved: bool = False


def _ip_mask(tokens):
    if len(tokens) == 2:
        try:
            address, mask = map(IPv4Address, tokens)
            inverse = (~int(mask)) & 0xFFFFFFFF
            if inverse & (inverse + 1) == 0:
                return str(address), str(mask), int(mask).bit_count()
        except ValueError:
            pass
    return None


def _assignment(item):
    fields = [f for f in item.fields if f.name == 'vdom']
    if len(fields) == 1:
        node = fields[0].node
        if node.kind == 'statement' and len(node.tokens) == 3 and node.tokens[0] == 'set' and node.tokens[2]:
            return SourceScope('vdom', node.tokens[2])
    return None


def assess_networking(parsed: ParsedConfig, *, selected_scope: SourceScope, scope: dict,
                      decisions: NetworkDecisions | None = None) -> NetworkAssessment:
    """Assess exact physical/VLAN, zone and IPv4 static source declarations only.

    Global interface wrapper location is not a VDOM assignment. Unwrapped
    exports still require a source-bound binding, even with explicit set vdom.
    Only parser-produced ASTs are supported, not untrusted normalized payloads.
    """
    if decisions is not None and type(decisions) is not NetworkDecisions:
        raise NormalizationError('invalid_decision')
    binding = decisions.unscoped_binding if decisions else None
    # Reuse exact source-hash, scope and frozen selection validation; no defaults.
    selection = _inputs(parsed, selected_scope, scope,
                        SourceDecisions(decisions.source_sha256, binding) if decisions else None)
    tables, items = _inventory(parsed, binding)
    by_table = {t.table_id: t for t in tables}
    active = set(selection.selected + selection.approved_dependencies) & set(_FEATURES)
    issues, invalid = [], set()

    def add(code, source):
        source_id = source.item_id if isinstance(source, InventoryItem) else source.table_id
        issues.append(Issue(code, source_id, source.node.span))
        invalid.add(source_id)

    ambiguous_scope = False
    if active:
        for node, code in _scope_mutations(parsed, selected_scope):
            issues.append(Issue(code, _identity(parsed, node, ()), node.span))
            ambiguous_scope = True

    # Assignment changes the interface's domain only, never the table's wrapper.
    assigned = {}
    for item in items:
        if by_table[item.table_id].path == _INTERFACE:
            assigned[item.item_id] = _assignment(item)
        assigned.setdefault(item.item_id, None)
    items = [replace(i, effective_scope=assigned[i.item_id] or SourceScope('unresolved'),
                     scope_provenance='explicit' if assigned[i.item_id] else 'unknown')
             if by_table[i.table_id].path == _INTERFACE and i.effective_scope.kind == 'global' else i
             for i in items]
    ambiguous_tables = set()
    for table in tables:
        if _feature(table) not in active:
            continue
        interface_table = table.path == _INTERFACE
        relevant = table.effective_scope == selected_scope or (interface_table and table.effective_scope.kind == 'global')
        if table.effective_scope.kind == 'unresolved':
            add('unresolved_scope', table)
        if relevant and table.fields:
            add('ambiguous_table_semantics', table)
            ambiguous_tables.add((table.effective_scope, table.path))
        if table.effective_scope == selected_scope and table.path not in _ALLOWED:
            add('unsupported_network_table', table)

    candidates, refs, index, names = {}, {}, defaultdict(list), defaultdict(list)
    assessed, reference_count = [], 0
    for item in items:
        table = by_table[item.table_id]
        path = table.path
        feature = _feature(table)
        if feature not in active:
            assessed.append(replace(item, disposition='not_selected' if feature in _FEATURES else 'pending'))
            continue
        if item.effective_scope.kind == 'unresolved':
            add('unresolved_scope', item)
            assessed.append(replace(item, disposition='unresolved_scope'))
            continue
        if item.effective_scope != selected_scope:
            assessed.append(replace(item, disposition='out_of_scope'))
            continue
        if path not in _ALLOWED:
            add('unsupported_network_table', item)
            assessed.append(replace(item, disposition='blocked'))
            continue
        if not item.key:
            add('invalid_declaration_name', item)
        names[(item.effective_scope, 'route' if path == _ROUTE else 'interface_zone', item.key)].append(item)
        if path == _INTERFACE:
            index[(item.effective_scope, item.key)].append(item)
        if ambiguous_scope:
            add('ambiguous_scope_semantics', item)
        if (table.effective_scope, path) in ambiguous_tables:
            add('ambiguous_table_semantics', item)
        values, accounting = {}, []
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
            disposition = 'normalized' if f.name in _ALLOWED[path] else 'blocked'
            if disposition == 'blocked':
                add('unsupported_field', item)
            accounting.append(replace(f, disposition=disposition))

        def required(name):
            value = values.get(name)
            if value is None:
                add('missing_material_field', item)
                accounting.append(FieldAccounting(name, None, 'blocked', 'unknown'))
                return ()
            return value

        resource = NetworkResource(item.item_id, item.key, 'zone', item.effective_scope)
        references = []
        if path == _INTERFACE:
            kind, mode, status = required('type'), required('mode'), required('status')
            required('vdom')
            if assigned[item.item_id] != item.effective_scope:
                add('invalid_vdom_assignment', item)
            if kind not in (('physical',), ('vlan',)):
                add('unsupported_interface_type', item)
            if mode != ('static',):
                add('unsupported_interface_mode', item)
            if status not in (('up',), ('down',)):
                add('invalid_interface_status', item)
            ip = _ip_mask(required('ip'))
            if ip is None:
                add('invalid_interface_ip', item)
            resource = replace(resource, kind='physical' if kind == ('physical',) else 'vlan',
                               mode=mode[0] if len(mode) == 1 else None,
                               status=status[0] if len(status) == 1 else None,
                               address=ip[0] if ip else None, netmask=ip[1] if ip else None,
                               prefix_length=ip[2] if ip else None)
            if kind == ('vlan',):
                parent, tag = required('interface'), required('vlanid')
                digits = (tag[0].lstrip('0') or '0') if len(tag) == 1 else ''
                if not digits.isascii() or not digits.isdigit() or len(digits) > 4 or not 1 <= int(digits) <= 4094:
                    add('invalid_vlan_id', item)
                else:
                    resource = replace(resource, vlan_id=int(digits))
                if len(parent) != 1 or not parent[0]:
                    add('invalid_parent', item)
                else:
                    references.append(('parent', parent[0]))
            elif 'interface' in values or 'vlanid' in values:
                add('incompatible_field', item)
        elif path == _ZONE:
            members = required('interface')
            if not members or any(not m for m in members):
                add('missing_member', item)
            if len(set(members)) != len(members):
                add('duplicate_member', item)
            references.extend(('members', member) for member in members)
        else:
            destination, gateway = _ip_mask(required('dst')), required('gateway')
            device, status = required('device'), required('status')
            if destination is None:
                add('invalid_route_destination', item)
            else:
                network = IPv4Network((destination[0], destination[2]), strict=False)
                if str(network.network_address) != destination[0]:
                    add('unaligned_route_destination', item)
                resource = replace(resource, destination=str(network))
            valid_gateway = False
            if len(gateway) == 1:
                try:
                    resource = replace(resource, gateway=str(IPv4Address(gateway[0])))
                    valid_gateway = True
                except ValueError:
                    pass
            if not valid_gateway:
                add('invalid_gateway', item)
            if len(device) != 1 or not device[0]:
                add('invalid_device', item)
            else:
                references.append(('device', device[0]))
            if status not in (('enable',), ('disable',)):
                add('invalid_route_status', item)
            resource = replace(resource, kind='static_route', status=status[0] if len(status) == 1 else None)
        reference_count += len(references)
        if reference_count > MAX_REFERENCES:
            raise NormalizationError('assessment_limit')
        candidates[item.item_id] = resource
        refs[item.item_id] = references
        assessed.append(replace(item, fields=tuple(accounting)))

    for matches in names.values():
        if len(matches) > 1:
            for item in matches:
                add('duplicate_name', item)
    by_id = {i.item_id: i for i in items}
    reverse = defaultdict(list)
    for item_id, references in refs.items():
        resource, members = candidates[item_id], []
        for role, name in references:
            matches = index.get((by_id[item_id].effective_scope, name), ())
            if len(matches) != 1:
                add('missing_interface' if not matches else 'ambiguous_interface', by_id[item_id])
                continue
            child = candidates[matches[0].item_id]
            if role == 'parent' and child.kind != 'physical':
                add('incompatible_parent', by_id[item_id])
            reference = MemberReference(name, child.item_id)
            reverse[child.item_id].append(item_id)
            if role == 'members':
                members.append(reference)
            else:
                resource = replace(resource, **{role: reference})
        candidates[item_id] = replace(resource, members=tuple(members))
    queue, propagated = deque(invalid), set(invalid)
    while queue:
        for parent in reverse[queue.popleft()]:
            if parent not in propagated:
                add('blocked_interface', by_id[parent])
                propagated.add(parent)
                queue.append(parent)
    assessed = [replace(i, disposition='blocked', fields=tuple(
                    replace(f, disposition='blocked') if f.disposition == 'normalized' else f for f in i.fields))
                if i.item_id in invalid and i.disposition != 'unresolved_scope' else
                replace(i, disposition='normalized') if i.item_id in candidates else i for i in assessed]
    resources = tuple(candidates[i.item_id] for i in items if i.item_id in candidates and i.item_id not in invalid)
    return NetworkAssessment(parsed, selected_scope, selection, decisions, tuple(tables), tuple(assessed),
                             resources, tuple(issues), bool(issues))
