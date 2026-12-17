"""Pure bounded source assessment: static IPv4/IPv6 declarations and groups.

Not a compiler, DTO emitter, protected artifact codec or execution authority.
Every source-bearing field is private data, including names, paths and hashes.
"""
from collections import defaultdict, deque
from dataclasses import dataclass, field, replace
import hashlib
from ipaddress import IPv4Address, IPv4Network, IPv6Address, IPv6Network
import json

from .fortios import Node, ParsedConfig, Span
from .models import ContractError, validate_document

MAX_ITEMS = 100_000
MAX_FIELDS = 1_000_000
MAX_REFERENCES = 500_000
MAX_VISITED_NODES = 2_000_000


class NormalizationError(ValueError):
    """Owned error code only, never a source/validator excerpt."""

    def __init__(self, code):
        self.code = code
        super().__init__(f'Invalid address assessment ({code}).')


@dataclass(frozen=True, slots=True)
class SourceScope:
    kind: str = field(repr=False)  # global, vdom, unresolved
    vdom: str | None = field(default=None, repr=False)


@dataclass(frozen=True, slots=True)
class TypeDecision:
    item_id: str = field(repr=False)
    value: str = field(repr=False)


@dataclass(frozen=True, slots=True)
class SourceDecisions:
    source_sha256: str = field(repr=False)
    unscoped_binding: SourceScope | None = field(default=None, repr=False)
    address_types: tuple[TypeDecision, ...] = field(default=(), repr=False)


@dataclass(frozen=True, slots=True)
class FeatureSelection:
    selected: tuple[str, ...]
    excluded: tuple[str, ...]
    approved_dependencies: tuple[str, ...]


@dataclass(frozen=True, slots=True)
class FieldAccounting:
    name: str | None = field(repr=False)
    node: Node | None = field(repr=False)
    disposition: str = 'pending'
    provenance: str = 'explicit'


@dataclass(frozen=True, slots=True)
class TableInventory:
    table_id: str = field(repr=False)
    path: tuple[str, ...] = field(repr=False)
    node: Node = field(repr=False)
    source_scope: SourceScope = field(repr=False)
    effective_scope: SourceScope = field(repr=False)
    scope_provenance: str
    feature: str | None
    fields: tuple[FieldAccounting, ...] = field(repr=False)


@dataclass(frozen=True, slots=True)
class InventoryItem:
    item_id: str = field(repr=False)
    table_id: str = field(repr=False)
    key: str = field(repr=False)
    node: Node = field(repr=False)
    source_scope: SourceScope = field(repr=False)
    effective_scope: SourceScope = field(repr=False)
    scope_provenance: str
    feature: str | None
    disposition: str
    fields: tuple[FieldAccounting, ...] = field(repr=False)
    omitted_defaults: str = 'unknown'


@dataclass(frozen=True, slots=True)
class Issue:
    code: str
    source_id: str = field(repr=False)
    span: Span
    blocking: bool = True


@dataclass(frozen=True, slots=True)
class MemberReference:
    name: str = field(repr=False)
    item_id: str = field(repr=False)


@dataclass(frozen=True, slots=True)
class AddressResource:
    item_id: str = field(repr=False)
    name: str = field(repr=False)
    kind: str
    network: str | None = field(default=None, repr=False)
    range_start: str | None = field(default=None, repr=False)
    range_end: str | None = field(default=None, repr=False)
    members: tuple[MemberReference, ...] = field(default=(), repr=False)


@dataclass(frozen=True, slots=True)
class AddressAssessment:
    source: ParsedConfig = field(repr=False)
    selected_scope: SourceScope = field(repr=False)
    selection: FeatureSelection
    decisions: SourceDecisions | None = field(repr=False)
    tables: tuple[TableInventory, ...] = field(repr=False)
    items: tuple[InventoryItem, ...] = field(repr=False)
    resources: tuple[AddressResource, ...] = field(repr=False)
    issues: tuple[Issue, ...] = field(repr=False)
    blocked: bool
    assessment_only: bool = True


def _scope_valid(value, unresolved=False):
    return (type(value) is SourceScope and (
        (value.kind == 'vdom' and type(value.vdom) is str and 0 < len(value.vdom) <= 1_048_576)
        or (value.kind in (('global', 'unresolved') if unresolved else ('global',)) and value.vdom is None)))


def _feature(path):
    if path[:2] in (('firewall', 'address'), ('firewall', 'addrgrp'),
                    ('firewall', 'address6'), ('firewall', 'addrgrp6')):
        return 'network_objects'
    if path[:2] == ('firewall', 'service'):
        return 'service_objects'
    if path[:2] in (('system', 'interface'), ('system', 'zone')):
        return 'interfaces_zones'
    if path[:2] in (('router', 'static'), ('router', 'static6')):
        return 'static_routes'
    if path[:2] in (('firewall', 'policy'), ('firewall', 'policy6'),
                    ('firewall', 'proxy-policy'), ('firewall', 'local-in-policy')):
        return 'access_policies'
    if path[:2] in (('firewall', 'vip'), ('firewall', 'vipgrp'),
                    ('firewall', 'ippool'), ('firewall', 'central-snat-map')):
        return 'nat'
    if path[:1] == ('user',):
        return 'identity'
    if path[:1] in (('ips',), ('antivirus',), ('webfilter',), ('application',)) or path[:2] == ('firewall', 'ssl-ssh-profile'):
        return 'inspection'
    return None


def _identity(source, node, path):
    # Logical source identity, not an artifact identifier or storage claim.
    parts = [source.sha256, node.scope, node.vdom, path, node.tokens,
             node.span.byte_start, node.span.byte_end]
    return hashlib.sha256(json.dumps(parts, ensure_ascii=True, separators=(',', ':')).encode()).hexdigest()


def _fields(nodes):
    return tuple(FieldAccounting(n.tokens[1] if n.kind == 'statement' and len(n.tokens) >= 2 else None, n)
                 for n in nodes if n.kind != 'comment')


def _inventory(parsed, binding):
    tables, items = [], []
    todo = [(node, (), None) for node in reversed(parsed.nodes)]
    visited = fields = 0
    while todo:
        node, path, table = todo.pop()
        visited += 1
        if visited > MAX_VISITED_NODES:
            raise NormalizationError('assessment_limit')
        if node.kind == 'config':
            wrapper = table is None and node.tokens in (('config', 'global'), ('config', 'vdom'))
            path = path if wrapper else path + node.tokens[1:]
            original = SourceScope(node.scope, node.vdom)
            effective = binding if original.kind == 'unresolved' and binding is not None else original
            provenance = 'operator' if effective != original else 'explicit' if original.kind != 'unresolved' else 'unknown'
            accounting = _fields(c for c in node.children if c.kind != 'edit')
            table = TableInventory(_identity(parsed, node, path), path, node, original, effective,
                                   provenance, _feature(path), accounting)
            tables.append(table)
            fields += len(accounting)
        elif node.kind == 'edit' and table is not None and table.path:
            accounting = _fields(node.children)
            items.append(InventoryItem(_identity(parsed, node, path), table.table_id, node.tokens[1], node,
                                       SourceScope(node.scope, node.vdom), table.effective_scope,
                                       table.scope_provenance, table.feature, 'pending', accounting))
            fields += len(accounting)
            if len(items) > MAX_ITEMS:
                raise NormalizationError('assessment_limit')
        if fields > MAX_FIELDS:
            raise NormalizationError('assessment_limit')
        todo.extend((child, path, table) for child in reversed(node.children))
    return tables, items


def _inputs(parsed, selected_scope, scope, decisions, allowed_types=('ipmask', 'iprange')):
    if type(parsed) is not ParsedConfig or not _scope_valid(selected_scope):
        raise NormalizationError('invalid_input')
    witnesses = 0
    for node in parsed.nodes:
        if selected_scope.kind == 'global':
            witnesses += node.kind == 'config' and node.tokens == ('config', 'global')
        elif node.kind == 'config' and node.tokens == ('config', 'vdom'):
            witnesses += sum(edit.kind == 'edit' and edit.tokens[1] == selected_scope.vdom for edit in node.children)
        if witnesses > 1:
            raise NormalizationError('ambiguous_source_context')
    invalid_scope = False
    try:
        validate_document('scope', scope)
    except ContractError:
        invalid_scope = True
    if invalid_scope:
        raise NormalizationError('invalid_scope')
    selection = FeatureSelection(tuple(scope['selected']), tuple(scope['excluded']), tuple(scope['approved_dependencies']))
    if decisions is not None:
        if type(decisions) is not SourceDecisions or type(decisions.source_sha256) is not str:
            raise NormalizationError('invalid_decision')
        if decisions.source_sha256 != parsed.sha256:
            raise NormalizationError('stale_decision')
        if (decisions.unscoped_binding is not None and not _scope_valid(decisions.unscoped_binding)
                or type(decisions.address_types) is not tuple or len(decisions.address_types) > MAX_ITEMS):
            raise NormalizationError('invalid_decision')
        seen = set()
        for answer in decisions.address_types:
            if (type(answer) is not TypeDecision or type(answer.item_id) is not str
                    or answer.value not in allowed_types or answer.item_id in seen):
                raise NormalizationError('invalid_decision')
            seen.add(answer.item_id)
    return selection


def _address(item, values, add):
    kind = values.get('type', ())
    if not kind:
        add('unknown_address_type', item)
        return None
    if kind == ('ipmask',):
        subnet = values.get('subnet', ())
        valid = False
        if len(subnet) == 2:
            try:
                ip, mask = IPv4Address(subnet[0]), IPv4Address(subnet[1])
                inverse = (~int(mask)) & 0xFFFFFFFF
                valid = (inverse & (inverse + 1)) == 0
                if valid:
                    network = str(IPv4Network((int(ip), int(mask).bit_count()), strict=False))
            except ValueError:
                pass
        if not valid:
            add('invalid_subnet', item)
            return None
        return AddressResource(item.item_id, item.key, 'network', network=network)
    if kind == ('iprange',):
        valid = False
        start, end = values.get('start-ip', ()), values.get('end-ip', ())
        if len(start) == len(end) == 1:
            try:
                first, last = IPv4Address(start[0]), IPv4Address(end[0])
                valid = int(first) <= int(last)
            except ValueError:
                pass
        if not valid:
            add('invalid_range', item)
            return None
        return AddressResource(item.item_id, item.key, 'range', range_start=str(first), range_end=str(last))
    add('unsupported_address_type', item)
    return None


def _ipv6_address(item, values, add):
    kind = values.get('type', ())
    if not kind:
        add('unknown_address_type', item)
        return None
    if kind != ('ipprefix',):
        add('unsupported_address_type', item)
        return None
    prefix = values.get('ip6')
    if prefix is None:
        add('unknown_ipv6_prefix', item)
        return None
    valid = False
    if len(prefix) == 1:
        parts = prefix[0].split('/', 2)
        if (len(parts) == 2 and '%' not in parts[0] and parts[1].isascii()
                and parts[1].isdigit()):
            digits = parts[1].lstrip('0') or '0'
            if len(digits) <= 3 and int(digits) <= 128:
                try:
                    address = IPv6Address(parts[0])
                    subnet = IPv6Network((int(address), int(digits)), strict=False)
                    mapped = subnet.network_address.ipv4_mapped
                    if mapped is not None:
                        value = int(mapped)
                        network = f'::ffff:{value >> 16:x}:{value & 0xffff:x}/{subnet.prefixlen}'
                    else:
                        network = str(subnet)
                    valid = True
                except ValueError:
                    pass
    if not valid:
        add('invalid_ipv6_prefix', item)
        return None
    return AddressResource(item.item_id, item.key, 'ipv6_network', network=network)


def _resolve_groups(candidates, members, index, by_id, add, invalid):
    reverse, degree, references = defaultdict(list), {}, 0
    for item_id, names in members.items():
        item, resolved = by_id[item_id], []
        degree[item_id] = 0
        for name in names:
            references += 1
            if references > MAX_REFERENCES:
                raise NormalizationError('assessment_limit')
            matches = index.get((item.effective_scope, name), ())
            if len(matches) != 1:
                add('missing_member' if not matches else 'ambiguous_member', item)
                continue
            child = matches[0].item_id
            resolved.append(MemberReference(name, child))
            reverse[child].append(item_id)
            if child in members:
                degree[item_id] += 1
            if child not in candidates:
                add('blocked_member', item)
        candidates[item_id] = replace(candidates[item_id], members=tuple(resolved))
    # Leaf elimination is linear and never expands a group into its members.
    queue = deque(item_id for item_id, count in degree.items() if count == 0)
    removed = set()
    while queue:
        item_id = queue.popleft()
        removed.add(item_id)
        for parent in reverse[item_id]:
            degree[parent] -= 1
            if degree[parent] == 0:
                queue.append(parent)
    for item_id in degree.keys() - removed:
        add('cyclic_group_dependency', by_id[item_id])
    queue = deque(invalid)
    propagated = set(invalid)
    while queue:
        for parent in reverse[queue.popleft()]:
            if parent not in propagated:
                propagated.add(parent)
                add('blocked_member', by_id[parent])
                queue.append(parent)


def _scope_mutations(parsed, selected_scope):
    """Yield ambiguous root/wrapper commands for both source assessors."""
    for root in parsed.nodes:
        if root.kind == 'statement':
            yield root, 'ambiguous_source_semantics'
        elif root.tokens in (('config', 'global'), ('config', 'vdom')):
            for child in root.children:
                if child.kind == 'statement':
                    yield child, 'ambiguous_scope_semantics'
            if root.tokens == ('config', 'vdom'):
                for edit in root.children:
                    if edit.kind == 'edit' and edit.tokens[1] == selected_scope.vdom:
                        for child in edit.children:
                            if child.kind == 'statement':
                                yield child, 'ambiguous_scope_semantics'


def _assess_addresses(parsed, *, selected_scope, scope, decisions, ipv6=False):
    address_path = ('firewall', 'address6' if ipv6 else 'address')
    group_path = ('firewall', 'addrgrp6' if ipv6 else 'addrgrp')
    allowed_types = ('ipprefix',) if ipv6 else ('ipmask', 'iprange')
    selection = _inputs(parsed, selected_scope, scope, decisions, allowed_types)
    tables, items = _inventory(parsed, decisions.unscoped_binding if decisions else None)
    tables_by_id = {table.table_id: table for table in tables}
    by_id = {item.item_id: item for item in items}
    defaults = {d.item_id: d.value for d in decisions.address_types} if decisions else {}
    for item_id in defaults:
        if (item_id not in by_id or tables_by_id[by_id[item_id].table_id].path != address_path
                or any(f.name == 'type' for f in by_id[item_id].fields)):
            raise NormalizationError('invalid_decision')
    active = 'network_objects' in selection.selected + selection.approved_dependencies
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

    ambiguous_tables = set()
    for table in tables:
        if table.feature != 'network_objects' or not active:
            continue
        if table.effective_scope.kind == 'unresolved':
            if table.path[:2] in (address_path, group_path):
                add('unresolved_scope', table)
        elif table.effective_scope == selected_scope and table.path in (address_path, group_path):
            if any(f.node.kind != 'comment' for f in table.fields):
                add('ambiguous_table_semantics', table)
                ambiguous_tables.add((table.effective_scope, table.path))

    candidates, members, index = {}, {}, defaultdict(list)
    assessed = []
    for item in items:
        table = tables_by_id[item.table_id]
        relevant = item.feature == 'network_objects' and active
        selected = relevant and item.effective_scope == selected_scope
        disposition = 'pending'
        if item.feature == 'network_objects' and not active:
            disposition = 'not_selected'
        elif relevant and not selected:
            disposition = 'unresolved_scope' if item.effective_scope.kind == 'unresolved' else 'out_of_scope'
        if not selected:
            assessed.append(replace(item, disposition=disposition))
            continue
        if ipv6 and table.path in (('firewall', 'address'), ('firewall', 'addrgrp')):
            assessed.append(item)  # Other family stays inventoried, never a reference fallback.
            continue
        if table.path not in (address_path, group_path):
            add('unsupported_address_table', item)
            assessed.append(replace(item, disposition='blocked'))
            continue
        index[(item.effective_scope, item.key)].append(item)
        if ambiguous_scope:
            add('ambiguous_scope_semantics', item)
        if (table.effective_scope, table.path) in ambiguous_tables:
            add('ambiguous_table_semantics', item)
        values, accounting = {}, []
        metadata = {'comment', 'uuid', 'color'}
        allowed = {'member'} if table.path == group_path else (
            {'type', 'ip6'} if ipv6 else {'type', 'subnet', 'start-ip', 'end-ip'})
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
            if f.name in metadata:
                operands = values[f.name]
                # Bounds inspected for address/addrgrp only, not the IPv6 tables.
                valid = True
                if not ipv6 and f.name in {'comment', 'color'}:
                    valid = len(operands) == 1
                    if valid and f.name == 'comment':
                        valid = len(operands[0]) <= 255
                    elif valid and f.name == 'color':
                        color = operands[0]
                        digits = color.lstrip('0') or '0'
                        valid = (color.isascii() and color.isdecimal()
                                 and len(digits) <= 2 and int(digits) <= 32)
                if not valid:
                    add('ambiguous_field_semantics', item)
                accounting.append(replace(f, disposition='retained_metadata' if valid else 'blocked'))
            elif f.name in allowed:
                accounting.append(replace(f, disposition='normalized'))
            else:
                add('unsupported_field', item)
                accounting.append(replace(f, disposition='blocked'))
        if item.item_id in defaults:
            values['type'] = (defaults[item.item_id],)
            accounting.append(FieldAccounting('type', None, 'normalized', 'operator'))
        if table.path == group_path:
            names = values.get('member', ())
            if not names:
                add('missing_member', item)
            if len(set(names)) != len(names):
                add('duplicate_member', item)
            members[item.item_id] = names
            resource = AddressResource(item.item_id, item.key, 'ipv6_group' if ipv6 else 'group')
        else:
            resource = _ipv6_address(item, values, add) if ipv6 else _address(item, values, add)
            used = {'type', 'ip6'} if ipv6 else (
                {'type', 'subnet'} if values.get('type') == ('ipmask',) else {'type', 'start-ip', 'end-ip'})
            if (set(values) - metadata) - used:
                add('incompatible_field', item)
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
                replace(item, disposition='normalized') if item.item_id in candidates else item
                for item in assessed]
    resources = tuple(candidates[item.item_id] for item in items if item.item_id in candidates and item.item_id not in invalid)
    return AddressAssessment(parsed, selected_scope, selection, decisions, tuple(tables), tuple(assessed),
                             resources, tuple(issues), bool(issues))


def assess_addresses(parsed: ParsedConfig, *, selected_scope: SourceScope, scope: dict,
                     decisions: SourceDecisions | None = None) -> AddressAssessment:
    """Assess IPv4 declarations; other source stays inventoried, not admitted.

    Scope is the frozen eight-feature selection document; input must be a
    parser-produced AST. This is not untrusted normalized-payload admission.
    """
    return _assess_addresses(parsed, selected_scope=selected_scope, scope=scope, decisions=decisions)


def assess_ipv6_addresses(parsed: ParsedConfig, *, selected_scope: SourceScope, scope: dict,
                          decisions: SourceDecisions | None = None) -> AddressAssessment:
    """Assess explicit IPv6 ipprefix declarations and symbolic addrgrp6 groups.

    Other-family declarations stay pending and never resolve IPv6 members.
    """
    return _assess_addresses(parsed, selected_scope=selected_scope, scope=scope, decisions=decisions, ipv6=True)
