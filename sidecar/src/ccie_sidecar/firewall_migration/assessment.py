"""Protected source-assessment drafts. Representation admission, never execution.

Only Python emits canonical bytes. Source grammar facts are explicit projections;
no original text bytes, object dumps, target bodies or artifact descriptors exist.
"""
from collections import defaultdict
import hashlib
import json
from pathlib import Path
import re

from . import models as core, normalize as n, services as svc, schedules as cal
from .fortios import ParsedConfig, Node, Span, parse_config, MAX_DEPTH

MAX_ASSESSMENT_BYTES = 134217728
MAX_SOURCE_RECORDS = 2_000_000
MAX_INVENTORY_ITEMS = 100_000
_COMPONENTS = ('ipv4_addresses', 'ipv6_addresses', 'protocol_services', 'schedules')
_ERROR = 'Invalid source assessment.'
_SCHEMA = json.loads(Path(__file__).with_name('assessment.schema.json').read_text('utf-8'))
# Fixed local composition, not a schema registry or a new core kind. No core mutation.
for _name in ('scope', 'features', 'feature'):
    _SCHEMA['$defs'][_name] = core._SCHEMA['$defs'][_name]
_VALIDATOR = core._Validator(_SCHEMA)


class AssessmentError(ValueError):
    """Owned text only; never expose source/validator/codec exception context."""


def _reject():
    raise AssessmentError(_ERROR)


def _guard(action):
    try:
        return action()
    except (ValueError, TypeError, UnicodeError, RecursionError, core.ValidationError):
        pass
    # Outside except: even private codec/validator context can retain secrets.
    raise AssessmentError(_ERROR)


def _canonical(value):
    return core._canonical_bytes(value, MAX_ASSESSMENT_BYTES)


def _id(role, value):
    return hashlib.sha256(_canonical({'role': role, 'value': value})).hexdigest()


def _flags():
    return dict(assessment_only=True, effective_resolved=False,
                absolute_resolved=False, execution_admitted=False)


def _context(value):
    return {'kind': value.kind, 'vdom': value.vdom}


def _scope(value):
    return n.SourceScope(value['kind'], value['vdom'])


def _span(value):
    return dict(byte_start=value.byte_start, byte_end=value.byte_end,
                line_start=value.line_start, line_end=value.line_end)


def _span_value(value):
    return Span(value['byte_start'], value['byte_end'], value['line_start'], value['line_end'])


def _time(value):
    if type(value) is cal.WallTime:
        return {'hour': value.hour, 'minute': value.minute}
    if type(value) is cal.WallDateTime:
        return dict(year=value.year, month=value.month, day=value.day,
                    hour=value.hour, minute=value.minute)
    _reject()


def _time_value(value):
    if 'year' in value:
        return cal.WallDateTime(value['year'], value['month'], value['day'], value['hour'], value['minute'])
    return cal.WallTime(value['hour'], value['minute'])


def _port(value):
    return {'first': value.first, 'last': value.last}


def _clause_id(source_hash, item_id, transport, index):
    return _id('source_clause', [source_hash, item_id, transport, index])


def _decision_bucket(component, value, source_hash):
    if value is None:
        return None
    answers = []

    def put(item_id, answer):
        record = {'item_id': item_id, 'answer': answer}
        record['id'] = _id('source_answer', [source_hash, component, record])
        answers.append(record)

    if value.unscoped_binding is not None:
        put(None, {'type': 'unscoped_binding', 'context': _context(value.unscoped_binding)})
    if component in _COMPONENTS[:2]:
        for answer in value.address_types:
            put(answer.item_id, {'type': 'address_type', 'value': answer.value})
    elif component == 'protocol_services':
        for answer in value.protocols:
            put(answer.item_id, {'type': 'transport_protocol', 'value': answer.value})
        for answer in value.source_ports:
            put(answer.item_id, dict(type='source_port', transport=answer.transport,
                clause_index=answer.clause_index, source=_port(answer.source),
                clause_id=_clause_id(source_hash, answer.item_id, answer.transport, answer.clause_index)))
        for answer in value.disabled_transports:
            put(answer.item_id, {'type': 'disabled_transport', 'transport': answer.transport})
        for answer in value.zero_ports:
            put(answer.item_id, dict(type='zero_port', transport=answer.transport,
                clause_index=answer.clause_index, meaning=answer.meaning,
                clause_id=_clause_id(source_hash, answer.item_id, answer.transport, answer.clause_index)))
        for answer in value.network_protocols:
            put(answer.item_id, {'type': 'network_protocol', 'value': answer.value})
        for answer in value.selector_defaults:
            put(answer.item_id, dict(type='selector_default', field_name=answer.field_name, value=answer.value))
        for answer in value.selector_meanings:
            put(answer.item_id, dict(type='selector_meaning', field_name=answer.field_name, meaning=answer.meaning))
        for answer in value.icmp6_fields:
            put(answer.item_id, {'type': 'icmp6_fields', 'meaning': answer.meaning})
    else:
        for answer in value.contexts:
            put(answer.item_id, dict(type='schedule_context', enabled=answer.enabled, timezone_name=answer.timezone_name))
        for answer in value.days:
            put(answer.item_id, {'type': 'missing_days', 'days': list(answer.days)})
        for answer in value.times:
            put(answer.item_id, dict(type='missing_time', field_name=answer.field_name, value=_time(answer.value)))
        for answer in value.recurring_ends:
            put(answer.item_id, {'type': 'recurring_end', 'meaning': answer.meaning})
        for answer in value.group_meanings:
            put(answer.item_id, {'type': 'group_meaning', 'meaning': answer.meaning})
        for answer in value.clock_policies:
            put(answer.item_id, dict(type='clock_policy', verified=answer.verified,
                                    fold_policy=answer.fold_policy, gap_policy=answer.gap_policy))
    return {'source_sha256': value.source_sha256, 'answers': answers}


def _typed_decisions(component, bucket, source_hash):
    if bucket is None:
        return None
    if bucket['source_sha256'] != source_hash:
        _reject()
    groups = defaultdict(list)
    binding = None
    for record in bucket['answers']:
        answer, item = record['answer'], record['item_id']
        tag = answer['type']
        if tag == 'unscoped_binding':
            if item is not None or binding is not None:
                _reject()
            binding = _scope(answer['context'])
        elif item is None:
            _reject()
        elif component in _COMPONENTS[:2] and tag == 'address_type':
            groups['address_types'].append(n.TypeDecision(item, answer['value']))
        elif component == 'protocol_services':
            if tag == 'transport_protocol':
                groups['protocols'].append(svc.ProtocolDecision(item, answer['value']))
            elif tag == 'source_port':
                groups['source_ports'].append(svc.SourcePortDecision(item, answer['transport'],
                    answer['clause_index'], svc.PortRange(answer['source']['first'], answer['source']['last'])))
            elif tag == 'disabled_transport':
                groups['disabled_transports'].append(svc.DisabledTransportDecision(item, answer['transport']))
            elif tag == 'zero_port':
                groups['zero_ports'].append(svc.ZeroPortDecision(item, answer['transport'], answer['clause_index'], answer['meaning']))
            elif tag == 'network_protocol':
                groups['network_protocols'].append(svc.NetworkProtocolDecision(item, answer['value']))
            elif tag == 'selector_default':
                groups['selector_defaults'].append(svc.SelectorDefaultDecision(item, answer['field_name'], answer['value']))
            elif tag == 'selector_meaning':
                groups['selector_meanings'].append(svc.SelectorMeaningDecision(item, answer['field_name'], answer['meaning']))
            elif tag == 'icmp6_fields':
                groups['icmp6_fields'].append(svc.Icmp6FieldsDecision(item, answer['meaning']))
            else:
                _reject()
        elif component == 'schedules':
            if tag == 'schedule_context':
                groups['contexts'].append(cal.ScheduleContextDecision(item, answer['enabled'], answer['timezone_name']))
            elif tag == 'missing_days':
                groups['days'].append(cal.MissingDaysDecision(item, tuple(answer['days'])))
            elif tag == 'missing_time':
                groups['times'].append(cal.MissingTimeDecision(item, answer['field_name'], _time_value(answer['value'])))
            elif tag == 'recurring_end':
                groups['recurring_ends'].append(cal.RecurringEndDecision(item, answer['meaning']))
            elif tag == 'group_meaning':
                groups['group_meanings'].append(cal.GroupMeaningDecision(item, answer['meaning']))
            elif tag == 'clock_policy':
                groups['clock_policies'].append(cal.ClockPolicyDecision(item, answer['verified'], answer['fold_policy'], answer['gap_policy']))
            else:
                _reject()
        else:
            _reject()
    kwargs = {key: tuple(value) for key, value in groups.items()}
    if component in _COMPONENTS[:2]:
        return n.SourceDecisions(source_hash, binding, **kwargs)
    if component == 'protocol_services':
        return svc.ServiceDecisions(source_hash, binding, **kwargs)
    return cal.ScheduleDecisions(source_hash, binding, **kwargs)


def _node_key(node):
    return node.kind, node.span.byte_start, node.span.byte_end


def _path_component(path):
    path = tuple(path)
    if path in (('firewall', 'address'), ('firewall', 'addrgrp')):
        return 'ipv4_addresses'
    if path in (('firewall', 'address6'), ('firewall', 'addrgrp6')):
        return 'ipv6_addresses'
    if path in (('firewall', 'service', 'custom'), ('firewall', 'service', 'group')):
        return 'protocol_services'
    if path in (('firewall', 'schedule', 'recurring'), ('firewall', 'schedule', 'onetime'), ('firewall', 'schedule', 'group')):
        return 'schedules'
    return None


def _inventory_facts(parsed, results):
    inventory = {'tables': [], 'items': [], 'statements': [], 'comments': []}
    node_ids = {}
    todo = [(node, None, (), None) for node in reversed(parsed.nodes)]
    while todo:
        node, parent, path, table = todo.pop()
        if node.kind == 'config':
            wrapper = parent is None and node.tokens in (('config', 'global'), ('config', 'vdom'))
            path = path if wrapper else path + node.tokens[1:]
        source_id = n._identity(parsed, node, path)
        node_ids[_node_key(node)] = source_id
        fact = dict(id=source_id, parent_id=parent,
                    source_context={'kind': node.scope, 'vdom': node.vdom}, span=_span(node.span))
        if node.kind in ('config', 'edit'):
            fact.update(opener_span=_span(node.opener_span), close_span=_span(node.close_span), views=[])
        if node.kind == 'config':
            table = source_id
            fact.update(path=list(path), declared_path=list(node.tokens[1:]), feature=n._feature(path))
            inventory['tables'].append(fact)
        elif node.kind == 'edit':
            if table is None:
                _reject()
            fact.update(table_id=table, key=node.tokens[1], key_digest=hashlib.sha256(node.tokens[1].encode('utf-8')).hexdigest(),
                        role='entry' if path else 'scope_declaration', feature=n._feature(path))
            inventory['items'].append(fact)
        elif node.kind == 'statement':
            verb = node.tokens[0]
            fact.update(verb=verb if verb in ('set', 'unset', 'append', 'delete', 'rename', 'clone', 'select', 'purge', 'move') else 'other',
                        field_name=node.tokens[1] if verb in ('set', 'unset', 'append') and len(node.tokens) > 1 else None,
                        argument_count=len(node.tokens) - 1)
            inventory['statements'].append(fact)
        elif node.kind == 'comment':
            inventory['comments'].append(fact)
        else:
            _reject()
        todo.extend((child, source_id, path, table) for child in reversed(node.children))
    if (sum(map(len, inventory.values())) > MAX_SOURCE_RECORDS or
            len(inventory['items']) > MAX_INVENTORY_ITEMS):
        _reject()
    table_maps = [{table.table_id: table for table in result.tables} for result in results]
    item_maps = [{item.item_id: item for item in result.items} for result in results]
    field_names = {fact['id']: fact['field_name'] for fact in inventory['statements']}
    table_paths = {fact['id']: fact['path'] for fact in inventory['tables']}
    for key, maps in (('tables', table_maps), ('items', item_maps)):
        for fact in inventory[key]:
            for component, mapping in zip(_COMPONENTS, maps):
                record = mapping.get(fact['id'])
                if record is None:
                    if key != 'items' or fact['role'] != 'scope_declaration':
                        _reject()
                    continue
                fields = []
                for f in record.fields:
                    source_id = node_ids[_node_key(f.node)] if f.node is not None else None
                    # Only field labels survive, never operands of unknown verbs.
                    name = field_names.get(source_id) if source_id is not None else f.name
                    fields.append(dict(source_id=source_id, name=name, disposition=f.disposition, provenance=f.provenance))
                view = dict(component=component, effective_context=_context(record.effective_scope),
                            scope_provenance=record.scope_provenance, fields=fields)
                if key == 'items':
                    view.update(disposition=record.disposition, omitted_defaults=record.omitted_defaults)
                fact['views'].append(view)
    for fact in inventory['items']:
        component = _path_component(table_paths[fact['table_id']])
        visible = any(v['component'] == component and v['disposition'] not in
                      ('pending', 'not_selected', 'out_of_scope') for v in fact['views'])
        scope_label = fact['role'] == 'scope_declaration' and fact['source_context']['kind'] == 'vdom'
        if not visible and not scope_label:
            fact['key'] = None
    return inventory


def _issues(component, issues, source_hash, field_labels):
    records = []
    for issue in issues:
        transport, index = getattr(issue, 'transport', None), getattr(issue, 'clause_index', None)
        name = getattr(issue, 'field_name', None)
        if name not in field_labels.get(issue.source_id, ()) and name not in ('day', 'start', 'end', 'status', 'timezone'):
            name = None
        records.append(dict(component=component, code=issue.code, source_id=issue.source_id,
            span=_span(issue.span), transport=transport, clause_index=index,
            clause_id=_clause_id(source_hash, issue.source_id, transport, index) if index is not None else None,
            selector_field=getattr(issue, 'selector_field', None), field_name=name,
            resolution_only=getattr(issue, 'resolution_only', False), blocking=issue.blocking))
    # Assessor cycle-set iteration order is not canonical. Preserve every repeated
    # diagnostic using an occurrence ordinal after deterministic detail sorting.
    records.sort(key=lambda r: (r['span']['byte_start'], r['code'], r['transport'] or '',
        -1 if r['clause_index'] is None else r['clause_index'], r['selector_field'] or '',
        r['field_name'] or '', _canonical(r)))
    counts = defaultdict(int)
    for record in records:
        key = _canonical(record)
        record['occurrence'] = counts[key]
        counts[key] += 1
        record['id'] = _id('source_issue', [source_hash, record])
    return records


def _selector(value):
    return dict(value=value.value, any_value=value.any_value, provenance=value.provenance)


def _resource(component, value, policy_refs, source_hash):
    members = [{'name': m.name, 'item_id': m.item_id} for m in value.members]
    if component in _COMPONENTS[:2]:
        if value.kind in ('network', 'ipv6_network'):
            definition = dict(type='ipv4_prefix' if value.kind == 'network' else 'ipv6_prefix', prefix=value.network)
        elif value.kind == 'range':
            definition = dict(type='ipv4_range', start=value.range_start, end=value.range_end)
        elif value.kind in ('group', 'ipv6_group'):
            definition = dict(type='ipv4_group' if value.kind == 'group' else 'ipv6_group', members=members)
        else:
            _reject()
    elif component == 'protocol_services':
        if value.kind == 'group':
            definition = {'type': 'service_group', 'members': members}
        elif value.kind == 'ip_protocol':
            definition = {'type': 'ip_protocol', 'selector': _selector(value.ip_protocol)}
        elif value.kind in ('icmp', 'icmp6'):
            definition = dict(type=value.kind, family=value.icmp.family, type_selector=_selector(value.icmp.type),
                              code_selector=_selector(value.icmp.code), field_provenance=value.icmp.field_provenance)
        elif value.kind == 'service':
            transports = []
            for transport in value.transports:
                clauses = [dict(id=_clause_id(source_hash, value.item_id, transport.transport, c.clause_index),
                    destination=_port(c.destination), source=_port(c.source), clause_index=c.clause_index,
                    field_span=_span(c.field_span), source_provenance=c.source_provenance,
                    zero_provenance=c.zero_provenance) for c in transport.clauses]
                transports.append(dict(transport=transport.transport, enabled=transport.enabled,
                                       provenance=transport.provenance, clauses=clauses))
            definition = {'type': 'port_service', 'transports': transports}
        else:
            _reject()
    else:
        definition = dict(type='schedule_' + value.kind, enabled=value.enabled, boundary_semantics=value.boundary_semantics)
        if value.kind == 'group':
            definition['members'] = members
        else:
            clock = value.clock
            policy = policy_refs.get(value.item_id)
            definition.update(start=_time(value.start), end=_time(value.end), end_provenance=value.end_provenance,
                clock_policy_ref=policy, clock=dict(zone_name=clock.zone_name, dst_semantics=clock.dst_semantics,
                fixed_offset_minutes=clock.fixed_offset_minutes, basis=clock.basis, zone_verified=clock.zone_verified))
            if value.kind == 'recurring':
                definition['days'] = list(value.days)
    return dict(item_id=value.item_id, component=component, definition=definition, **_flags())


def _assemble(parsed, selected, feature_scope, decisions, byte_length, line_count):
    results = (
        n.assess_addresses(parsed, selected_scope=selected, scope=feature_scope, decisions=decisions[0]),
        n.assess_ipv6_addresses(parsed, selected_scope=selected, scope=feature_scope, decisions=decisions[1]),
        svc.assess_protocol_services(parsed, selected_scope=selected, scope=feature_scope, decisions=decisions[2]),
        cal.assess_schedules(parsed, selected_scope=selected, scope=feature_scope, decisions=decisions[3]),
    )
    inventory = _inventory_facts(parsed, results)
    field_labels = defaultdict(set)
    for fact in inventory['statements']:
        if fact['field_name'] is not None:
            field_labels[fact['parent_id']].add(fact['field_name'])
    components, issues, resources = [], [], []
    for component, result, answers in zip(_COMPONENTS, results, decisions):
        bucket = _decision_bucket(component, answers, parsed.sha256)
        questions = _issues(component, result.issues, parsed.sha256, field_labels)
        components.append(dict(name=component, blocked=result.blocked,
            dependency_features=list(getattr(result, 'dependency_features', ())), decisions=bucket,
            issue_ids=[q['id'] for q in questions], **_flags()))
        issues.extend(questions)
        policy_refs = {r['item_id']: r['id'] for r in bucket['answers'] if r['answer']['type'] == 'clock_policy'} if bucket else {}
        resources.extend(_resource(component, r, policy_refs, parsed.sha256) for r in result.resources)
    return dict(version=1, kind='source_assessment', source_sha256=parsed.sha256,
        source_byte_length=byte_length, source_line_count=line_count,
        source_metadata=dict(version=parsed.version, build=parsed.build, completeness=parsed.completeness,
            header_facts=[dict(version=h.version, build=h.build, span=_span(h.span)) for h in parsed.header_facts]),
        selected_context=_context(selected), scope=dict(version=feature_scope['version'], kind=feature_scope['kind'],
            selected=list(feature_scope['selected']), excluded=list(feature_scope['excluded']),
            approved_dependencies=list(feature_scope['approved_dependencies'])),
        inventory=inventory, components=components, resources=resources, issues=issues,
        blocked=any(result.blocked for result in results), **_flags())


def _check_geometry(document):
    inventory = document['inventory']
    if (sum(map(len, inventory.values())) > MAX_SOURCE_RECORDS or len(inventory['items']) > MAX_INVENTORY_ITEMS
            or document['source_line_count'] > document['source_byte_length'] + 1):
        _reject()
    records, children = {}, defaultdict(list)
    for group in ('tables', 'items', 'statements', 'comments'):
        for record in inventory[group]:
            if record['id'] in records:
                _reject()
            records[record['id']] = group, record
            children[record['parent_id']].append(record['id'])
    for source_id, (group, record) in records.items():
        span = record['span']
        if (not 0 <= span['byte_start'] < span['byte_end'] <= document['source_byte_length']
                or not 1 <= span['line_start'] <= span['line_end'] <= document['source_line_count']):
            _reject()
        parent = record['parent_id']
        if parent is not None and (parent not in records or records[parent][0] not in ('tables', 'items')):
            _reject()
        if group == 'items' and (parent is None or records[parent][0] != 'tables' or record['table_id'] != parent):
            _reject()
        if group in ('tables', 'items'):
            first, last = record['opener_span'], record['close_span']
            if (first['byte_start'] != span['byte_start'] or last['byte_end'] != span['byte_end']
                    or first['line_start'] != span['line_start'] or last['line_end'] != span['line_end']
                    or not first['byte_start'] < first['byte_end'] <= last['byte_start'] < last['byte_end']
                    or not first['line_start'] <= first['line_end'] < last['line_start'] <= last['line_end']):
                _reject()
        elif children.get(source_id):
            _reject()
        if group == 'statements' and ((record['verb'] not in ('set', 'unset', 'append') and record['field_name'] is not None)
                or (record['verb'] in ('set', 'unset', 'append') and (record['field_name'] is None) != (record['argument_count'] == 0))):
            _reject()
    for parent, ids in children.items():
        ids.sort(key=lambda key: records[key][1]['span']['byte_start'])
        previous_byte, previous_line = -1, 0
        for source_id in ids:
            span = records[source_id][1]['span']
            if span['byte_start'] < previous_byte or span['line_start'] <= previous_line:
                _reject()
            previous_byte, previous_line = span['byte_end'], span['line_end']
            if parent is not None:
                p = records[parent][1]
                if (span['byte_start'] < p['opener_span']['byte_end'] or span['byte_end'] > p['close_span']['byte_start']
                        or span['line_start'] <= p['opener_span']['line_end'] or span['line_end'] >= p['close_span']['line_start']):
                    _reject()
    states, paths = {}, {}
    dummy = ParsedConfig(b'', document['source_sha256'], (), ())
    todo = [(key, n.SourceScope('unresolved'), (), 0) for key in reversed(children[None])]
    while todo:
        key, context, path, depth = todo.pop()
        if key in states or depth > MAX_DEPTH:
            _reject()
        group, record = records[key]
        tokens = None
        if group == 'tables':
            local = record['declared_path']
            if record['parent_id'] is None and local in (['global'], ['vdom']):
                if local == ['global']:
                    context = n.SourceScope('global')
            else:
                path += tuple(local)
            if record['path'] != list(path) or record['feature'] != n._feature(path):
                _reject()
            tokens = ('config', *local)
        elif group == 'items':
            parent = records[record['parent_id']][1]
            if record['role'] != ('entry' if path else 'scope_declaration') or record['feature'] != n._feature(path):
                _reject()
            if parent['parent_id'] is None and parent['declared_path'] == ['vdom']:
                if record['key'] is None:
                    _reject()
                context = n.SourceScope('vdom', record['key'])
            if record['key'] is not None:
                if hashlib.sha256(record['key'].encode('utf-8')).hexdigest() != record['key_digest']:
                    _reject()
                tokens = ('edit', record['key'])
        if record['source_context'] != _context(context):
            _reject()
        if tokens is not None:
            span = _span_value(record['span'])
            node = Node('config' if group == 'tables' else 'edit', tokens, span, span,
                        scope=context.kind, vdom=context.vdom)
            if n._identity(dummy, node, path) != key:
                _reject()
        states[key], paths[key] = context, path
        todo.extend((child, context, path, depth + 1) for child in reversed(children.get(key, ())))
    if len(states) != len(records):
        _reject()
    headers = document['source_metadata']['header_facts']
    comments = {_canonical(r['span']) for r in inventory['comments'] if r['parent_id'] is None}
    first_statement = min((records[k][1]['span']['byte_start'] for k in children[None] if records[k][0] != 'comments'),
                          default=document['source_byte_length'])
    previous = -1
    for header in headers:
        if (_canonical(header['span']) not in comments or header['span']['byte_end'] > first_statement
                or header['span']['byte_start'] <= previous):
            _reject()
        previous = header['span']['byte_start']
    pairs = {(h['version'], h['build']) for h in headers}
    version, build = next(iter(pairs)) if len(pairs) == 1 else (None, None)
    if (document['source_metadata']['version'], document['source_metadata']['build']) != (version, build):
        _reject()
    return records, children, paths


def _check_relations(document, records, children, paths):
    source_hash = document['source_sha256']
    components = {c['name']: c for c in document['components']}
    issues = document['issues']
    issue_ids = set()
    owned_issues = defaultdict(list)
    for issue in issues:
        if issue['id'] in issue_ids or issue['source_id'] not in records or issue['span'] != records[issue['source_id']][1]['span']:
            _reject()
        issue_ids.add(issue['id'])
        owned_issues[(issue['component'], issue['source_id'])].append(issue)
        preimage = {key: value for key, value in issue.items() if key != 'id'}
        if _id('source_issue', [source_hash, preimage]) != issue['id']:
            _reject()
        index, transport = issue['clause_index'], issue['transport']
        if issue['clause_id'] != (_clause_id(source_hash, issue['source_id'], transport, index) if index is not None else None):
            _reject()
        if index is not None:
            fields = [records[key][1] for key in children[issue['source_id']] if records[key][0] == 'statements'
                      and records[key][1]['field_name'] == str(transport) + '-portrange']
            if not fields or index >= max(f['argument_count'] - 1 for f in fields):
                _reject()
    answer_maps, bindings = {}, {}
    all_answers = set()
    answer_records = {}
    for name, component in components.items():
        expected_ids = [q['id'] for q in issues if q['component'] == name]
        if component['issue_ids'] != expected_ids or component['blocked'] != bool(expected_ids):
            _reject()
        dependencies = [f for f in ('access_policies', 'nat') if f in document['scope']['selected'] + document['scope']['approved_dependencies']]
        if component['dependency_features'] != (dependencies if name == 'schedules' else []):
            _reject()
        bucket = component['decisions']
        answers, binding = {}, None
        if bucket is not None:
            if bucket['source_sha256'] != source_hash:
                _reject()
            limit = n.MAX_ITEMS + 1 if name in _COMPONENTS[:2] else svc.MAX_DECISIONS if name == 'protocol_services' else cal.MAX_DECISIONS
            if len(bucket['answers']) > limit:
                _reject()
            for record in bucket['answers']:
                answer, item_id = record['answer'], record['item_id']
                identity = _id('source_answer', [source_hash, name, {'item_id': item_id, 'answer': answer}])
                if record['id'] != identity or identity in all_answers:
                    _reject()
                all_answers.add(identity)
                answer_records[identity] = (name, record)
                tag = answer['type']
                if tag == 'unscoped_binding':
                    if item_id is not None or binding is not None:
                        _reject()
                    binding = answer['context']
                    continue
                if item_id not in records or records[item_id][0] != 'items' or _path_component(paths[item_id]) != name:
                    _reject()
                key = (item_id, tag, answer.get('field_name'), answer.get('transport'), answer.get('clause_index'))
                if key in answers:
                    _reject()
                answers[key] = record
                path = paths[item_id]
                if name in _COMPONENTS[:2] and (path != ('firewall', 'address' if name == 'ipv4_addresses' else 'address6')
                        or answer.get('value') not in (('ipmask', 'iprange') if name == 'ipv4_addresses' else ('ipprefix',))):
                    _reject()
                if name == 'protocol_services' and path != svc._CUSTOM:
                    _reject()
                if name == 'schedules':
                    if tag in ('missing_days', 'recurring_end') and path[-1] != 'recurring':
                        _reject()
                    if tag == 'group_meaning' and path[-1] != 'group':
                        _reject()
                    if tag in ('missing_time', 'clock_policy') and path[-1] == 'group':
                        _reject()
                    if tag == 'schedule_context' and ((path[-1] == 'group' and answer['timezone_name'] is not None)
                            or answer['timezone_name'] is not None and cal._zone(answer['timezone_name']) is None):
                        _reject()
                    if tag == 'clock_policy':
                        context = answers.get((item_id, 'schedule_context', None, None, None))
                        clock = cal._zone(context['answer']['timezone_name']) if context else None
                        if (clock is None or clock.dst_semantics == 'fixed_clock'
                                or answer['verified'] and (answer['fold_policy'] is None or answer['gap_policy'] is None)):
                            _reject()
                field_names = {records[key][1]['field_name'] for key in children[item_id] if records[key][0] == 'statements'}
                overridden = ('type' if tag == 'address_type' else 'protocol' if tag in ('transport_protocol', 'network_protocol') else
                              answer.get('field_name') if tag in ('selector_default', 'missing_time') else
                              'day' if tag == 'missing_days' else str(answer.get('transport')) + '-portrange' if tag == 'disabled_transport' else None)
                if overridden is not None and overridden in field_names:
                    _reject()
                if tag == 'schedule_context' and ({'status', 'timezone'} & field_names):
                    _reject()
                if tag in ('source_port', 'zero_port'):
                    if answer['clause_id'] != _clause_id(source_hash, item_id, answer['transport'], answer['clause_index']):
                        _reject()
                    candidates = [records[key][1] for key in children[item_id] if records[key][0] == 'statements'
                                  and records[key][1]['field_name'] == answer['transport'] + '-portrange']
                    if len(candidates) != 1 or candidates[0]['verb'] != 'set' or answer['clause_index'] >= candidates[0]['argument_count'] - 1:
                        _reject()
                    if tag == 'source_port' and answer['source']['first'] > answer['source']['last']:
                        _reject()
                if tag == 'selector_default' and answer['value'] > svc._SELECTOR_LIMITS[answer['field_name']]:
                    _reject()
                if tag == 'missing_time' and not cal._typed_time(_time_value(answer['value']), paths[item_id][-1]):
                    _reject()
        answer_maps[name], bindings[name] = answers, binding
        # Fixed constructors also reject answer variants from a different component.
        _typed_decisions(name, bucket, source_hash)
    views = {}
    for source_id, (kind, record) in records.items():
        if kind not in ('tables', 'items'):
            continue
        names = [v['component'] for v in record['views']]
        expected_names = [] if kind == 'items' and record['role'] == 'scope_declaration' else list(_COMPONENTS)
        if names != expected_names:
            _reject()
        expected_refs = [key for key in children[source_id] if records[key][0] in ('tables', 'statements')]
        for view in record['views']:
            name = view['component']
            original, binding = record['source_context'], bindings[name]
            effective = binding if original['kind'] == 'unresolved' and binding is not None else original
            provenance = 'operator' if effective != original else 'explicit' if original['kind'] != 'unresolved' else 'unknown'
            if view['effective_context'] != effective or view['scope_provenance'] != provenance:
                _reject()
            explicit = [f['source_id'] for f in view['fields'] if f['source_id'] is not None]
            if explicit != expected_refs:
                _reject()
            for field in view['fields']:
                ref = field['source_id']
                if ref is not None:
                    source = records[ref]
                    expected_name = source[1]['field_name'] if source[0] == 'statements' else None
                    if field['name'] != expected_name or field['provenance'] != 'explicit':
                        _reject()
                elif field['name'] not in ('type', 'protocol', 'tcp-portrange', 'udp-portrange', 'sctp-portrange',
                        'protocol-number', 'icmptype', 'icmpcode', 'day', 'start', 'end', 'status', 'timezone') or field['provenance'] == 'explicit':
                    _reject()
            if kind == 'items':
                views[(name, source_id)] = view
                if view['disposition'] == 'blocked' and not owned_issues[(name, source_id)]:
                    _reject()
        if kind == 'items':
            component = _path_component(paths[source_id])
            visible = any(v['component'] == component and v['disposition'] not in
                          ('pending', 'not_selected', 'out_of_scope') for v in record['views'])
            scope_label = record['role'] == 'scope_declaration' and record['source_context']['kind'] == 'vdom'
            if (record['key'] is not None) != (visible or scope_label):
                _reject()
    resources = {}
    for resource in document['resources']:
        item_id, name, definition = resource['item_id'], resource['component'], resource['definition']
        if item_id in resources or item_id not in records or records[item_id][0] != 'items' or _path_component(paths[item_id]) != name:
            _reject()
        item = records[item_id][1]
        view = views[(name, item_id)]
        active = ('network_objects' in document['scope']['selected'] + document['scope']['approved_dependencies']) if name in _COMPONENTS[:2] else (
            'service_objects' in document['scope']['selected'] + document['scope']['approved_dependencies'] if name == 'protocol_services' else bool(components[name]['dependency_features']))
        if (not active or item['key'] is None or view['effective_context'] != document['selected_context']
                or view['disposition'] not in ('normalized', 'assessed_unresolved')):
            _reject()
        tag = definition['type']
        expected_path = {
            'ipv4_prefix': ('firewall', 'address'), 'ipv4_range': ('firewall', 'address'), 'ipv4_group': ('firewall', 'addrgrp'),
            'ipv6_prefix': ('firewall', 'address6'), 'ipv6_group': ('firewall', 'addrgrp6'),
            'port_service': svc._CUSTOM, 'ip_protocol': svc._CUSTOM, 'icmp': svc._CUSTOM, 'icmp6': svc._CUSTOM,
            'service_group': svc._GROUP, 'schedule_recurring': cal._BASE + ('recurring',),
            'schedule_onetime': cal._BASE + ('onetime',), 'schedule_group': cal._BASE + ('group',),
        }[tag]
        if paths[item_id] != expected_path:
            _reject()
        if tag.startswith('schedule_'):
            context = answer_maps[name].get((item_id, 'schedule_context', None, None, None))
            if context is None or definition['enabled'] != context['answer']['enabled']:
                _reject()
            if tag != 'schedule_group':
                zone = context['answer']['timezone_name']
                intent = cal._zone(zone)
                if intent is None or definition['clock']['zone_name'] != zone or definition['clock']['fixed_offset_minutes'] != intent.fixed_offset_minutes:
                    _reject()
        if tag in ('ipv4_prefix', 'ipv6_prefix'):
            parser = n.IPv4Network if tag == 'ipv4_prefix' else n.IPv6Network
            if '%' in definition['prefix'] or str(parser(definition['prefix'], strict=True)) != definition['prefix']:
                _reject()
        elif tag == 'ipv4_range':
            if int(n.IPv4Address(definition['start'])) > int(n.IPv4Address(definition['end'])):
                _reject()
        elif tag == 'port_service':
            if [t['transport'] for t in definition['transports']] != list(svc._TRANSPORTS):
                _reject()
            if not any(t['enabled'] for t in definition['transports']):
                _reject()
            for transport in definition['transports']:
                if transport['enabled'] != bool(transport['clauses']):
                    _reject()
                if [c['clause_index'] for c in transport['clauses']] != list(range(len(transport['clauses']))):
                    _reject()
                for clause in transport['clauses']:
                    if clause['id'] != _clause_id(source_hash, item_id, transport['transport'], clause['clause_index']):
                        _reject()
                    if any(clause[key]['first'] > clause[key]['last'] for key in ('source', 'destination')):
                        _reject()
                    fields = [records[key][1] for key in children[item_id] if records[key][0] == 'statements'
                              and records[key][1]['field_name'] == transport['transport'] + '-portrange']
                    if len(fields) != 1 or clause['field_span'] != fields[0]['span'] or clause['clause_index'] >= fields[0]['argument_count'] - 1:
                        _reject()
        elif tag in ('ip_protocol', 'icmp', 'icmp6'):
            if tag == 'ip_protocol':
                selectors = [('protocol-number', definition['selector'])]
                if definition['selector']['value'] is not None and definition['selector']['value'] > 254:
                    _reject()
            else:
                if definition['family'] != (4 if tag == 'icmp' else 6):
                    _reject()
                selectors = [('icmptype', definition['type_selector']), ('icmpcode', definition['code_selector'])]
            for field_name, selector in selectors:
                if selector['any_value'] != (selector['value'] is None):
                    _reject()
                if selector['any_value']:
                    answer = answer_maps[name].get((item_id, 'selector_meaning', field_name, None, None))
                    if answer is None or answer['answer']['meaning'] != 'any' or selector['provenance'] != 'operator':
                        _reject()
        elif tag in ('schedule_recurring', 'schedule_onetime'):
            kind = 'recurring' if tag == 'schedule_recurring' else 'onetime'
            start, end = _time_value(definition['start']), _time_value(definition['end'])
            if not cal._typed_time(start, kind) or not cal._typed_time(end, kind):
                _reject()
            order = lambda value: (getattr(value, 'year', 0), getattr(value, 'month', 0), getattr(value, 'day', 0), value.hour, value.minute)
            if order(start) >= order(end):
                _reject()
            policy_ref = definition['clock_policy_ref']
            if policy_ref is not None:
                policy = answer_records.get(policy_ref)
                if policy is None or policy[0] != name or policy[1]['item_id'] != item_id or policy[1]['answer']['type'] != 'clock_policy':
                    _reject()
        resources[item_id] = resource
    reverse, degree = defaultdict(list), {}
    for item_id, resource in resources.items():
        definition = resource['definition']
        if 'members' not in definition:
            continue
        degree[item_id] = 0
        for member in definition['members']:
            child = resources.get(member['item_id'])
            if (child is None or child['component'] != resource['component']
                    or records[member['item_id']][1]['key'] != member['name']):
                _reject()
            reverse[member['item_id']].append(item_id)
            if 'members' in child['definition']:
                degree[item_id] += 1
    queue = [key for key, count in degree.items() if count == 0]
    visited = 0
    while queue:
        visited += 1
        for parent in reverse[queue.pop()]:
            degree[parent] -= 1
            if degree[parent] == 0:
                queue.append(parent)
    if visited != len(degree):
        _reject()
    for (component, source_id), view in views.items():
        if view['disposition'] in ('normalized', 'assessed_unresolved') and (source_id not in resources or resources[source_id]['component'] != component):
            _reject()
    if document['blocked'] != any(c['blocked'] for c in components.values()):
        _reject()


def _verified_original(parsed):
    if type(parsed) is not ParsedConfig or type(parsed.source) is not bytes:
        _reject()
    if hashlib.sha256(parsed.source).hexdigest() != parsed.sha256:
        _reject()
    return parse_config(parsed.source)  # Never trust caller-fabricated AST metadata.


def _validated_bytes(document, expected_source_sha256=None, original_source=None):
    encoded = _canonical(document)
    _VALIDATOR.validate(document)
    core.validate_document('scope', document['scope'])
    if expected_source_sha256 is not None and (type(expected_source_sha256) is not str or
            re.fullmatch(r'[a-f0-9]{64}', expected_source_sha256) is None or
            expected_source_sha256 != document['source_sha256']):
        _reject()
    if [component['name'] for component in document['components']] != list(_COMPONENTS):
        _reject()
    records, children, paths = _check_geometry(document)
    _check_relations(document, records, children, paths)
    if original_source is not None:
        parsed = _verified_original(original_source)
        if parsed.sha256 != document['source_sha256']:
            _reject()
        decisions = tuple(_typed_decisions(c['name'], c['decisions'], parsed.sha256) for c in document['components'])
        raw = parsed.source
        expected = _assemble(parsed, _scope(document['selected_context']), document['scope'], decisions,
                             len(raw), raw.count(b'\n') + raw.count(b'\r') - raw.count(b'\r\n') + 1)
        if _canonical(expected) != encoded:
            _reject()
    return encoded


def build_assessment(parsed, *, selected_scope, scope, address_decisions=None,
                     ipv6_decisions=None, service_decisions=None, schedule_decisions=None):
    """Project one real protected source through all four full staged assessors."""
    def produce():
        if type(parsed) is not ParsedConfig or type(parsed.source) is not bytes:
            _reject()
        if hashlib.sha256(parsed.source).hexdigest() != parsed.sha256:
            _reject()
        # Do not trust caller-constructed AST fields: original bytes remain local.
        verified = parse_config(parsed.source)
        document = _assemble(verified, selected_scope, scope,
            (address_decisions, ipv6_decisions, service_decisions, schedule_decisions),
            len(parsed.source), parsed.source.count(b'\n') + parsed.source.count(b'\r') - parsed.source.count(b'\r\n') + 1)
        _validated_bytes(document)
        return document
    return _guard(produce)


def _json_bytes(raw):
    if type(raw) not in (str, bytes) or len(raw) > MAX_ASSESSMENT_BYTES:
        _reject()
    if type(raw) is bytes:
        return raw
    size = 0
    for ch in raw:
        number = ord(ch)
        if 0xD800 <= number <= 0xDFFF:
            _reject()
        size += 1 if number < 0x80 else 2 if number < 0x800 else 3 if number < 0x10000 else 4
        if size > MAX_ASSESSMENT_BYTES:
            _reject()
    return raw.encode('utf-8')


def load_assessment(raw_json, *, expected_source_sha256=None, original_source=None):
    """Strict draft structure; optional protected-original reprojection, not trust."""
    def load():
        document = json.loads(_json_bytes(raw_json).decode('utf-8'),
                              object_pairs_hook=core._unique, parse_constant=core._reject)
        _validated_bytes(document, expected_source_sha256, original_source)
        return document
    return _guard(load)


def validate_assessment(document, *, expected_source_sha256=None, original_source=None):
    """Validate draft structure; original-source comparison requires local bytes."""
    _guard(lambda: _validated_bytes(document, expected_source_sha256, original_source))


def canonical_assessment_bytes(document):
    """Only Python produces these bytes; this does not issue a capability."""
    return _guard(lambda: _validated_bytes(document))


def assessment_digest(document):
    return hashlib.sha256(canonical_assessment_bytes(document)).hexdigest()
