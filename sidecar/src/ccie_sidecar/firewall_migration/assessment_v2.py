"""Explicit protected six-component drafts; never execution or authenticity authority."""
from collections import defaultdict
from copy import deepcopy
import hashlib
import json
from pathlib import Path

from . import assessment as a, networking as net, policies as pol

AssessmentError = a.AssessmentError
_COMPONENTS = (*a._COMPONENTS, 'networking', 'policies')
_FEATURES = a.core._SCHEMA['$defs']['feature']['enum']
_SCHEMA = json.loads(Path(__file__).with_name('assessment_v2.schema.json').read_text('utf-8'))
# Fixed local composition of the unchanged v1 records, not a schema registry.
_new_defs = _SCHEMA['$defs']
_SCHEMA['$defs'] = deepcopy(a._SCHEMA['$defs'])
_SCHEMA['$defs'].update(_new_defs)
_d = _SCHEMA['$defs']
_d['name']['enum'] = list(_COMPONENTS)
_d['table']['properties']['views'].update(minItems=6, maxItems=6)
_d['item']['properties']['views']['maxItems'] = 6
_d['component']['required'].append('blocked_features')
_d['component']['properties']['blocked_features'] = {'$ref': '#/$defs/features'}
_d['definition']['oneOf'].extend([{'$ref': '#/$defs/network_definition'}, {'$ref': '#/$defs/policy_definition'}])
_NEW_CODES = (
    'unsupported_network_table', 'invalid_declaration_name', 'missing_material_field',
    'invalid_vdom_assignment', 'unsupported_interface_type', 'unsupported_interface_mode',
    'invalid_interface_status', 'invalid_interface_ip', 'invalid_vlan_id', 'invalid_parent',
    'invalid_route_destination', 'unaligned_route_destination', 'invalid_gateway',
    'invalid_device', 'invalid_route_status', 'missing_interface', 'ambiguous_interface',
    'incompatible_parent', 'blocked_interface', 'unsupported_policy_table',
    'uncertain_policy_precedence', 'effective_policy_semantics_unresolved',
    'identity_semantics_unresolved', 'nat_semantics_unresolved', 'inspection_semantics_unresolved',
    'unselected_feature_dependency', 'unsupported_field_value', 'unsupported_schedule_selector',
    'missing_reference', 'ambiguous_reference', 'dependency_semantics_unresolved',
)
_d['issue']['properties']['code']['enum'].extend(_NEW_CODES)
_VALIDATOR = a.core._Validator(_SCHEMA)


def _typed_decisions(name, bucket, source_hash):
    if name in a._COMPONENTS:
        return a._typed_decisions(name, bucket, source_hash)
    if bucket is None:
        return None
    if bucket['source_sha256'] != source_hash or len(bucket['answers']) > 1:
        a._reject()
    binding = None
    for record in bucket['answers']:
        if record['item_id'] is not None or record['answer']['type'] != 'unscoped_binding':
            a._reject()
        binding = a._scope(record['answer']['context'])
    return (net.NetworkDecisions if name == 'networking' else pol.PolicyDecisions)(source_hash, binding)


def _bucket(name, value, source_hash):
    if value is None:
        return None
    answers = []
    if value.unscoped_binding is not None:
        record = dict(item_id=None, answer=dict(type='unscoped_binding', context=a._context(value.unscoped_binding)))
        answers.append(dict(id=a._id('source_answer', [source_hash, name, record]), **record))
    return dict(source_sha256=value.source_sha256, answers=answers)


def _blocked_features(name, issues, scope, paths):
    active = scope['selected'] + scope['approved_dependencies']
    affected = set()
    if issues:
        if name in a._COMPONENTS[:2]:
            affected.add('network_objects')
        elif name == 'protocol_services':
            affected.add('service_objects')
        elif name == 'schedules':
            affected.update(('access_policies', 'nat'))
        elif name == 'networking':
            for issue in issues:
                path = paths[issue['source_id']]
                feature = 'static_routes' if path in net._UNSUPPORTED_ROUTING else a.n._feature(path)
                affected.update([feature] if feature in net._FEATURES else net._FEATURES)
        else:
            affected.add('access_policies')
            affected.update(category for category in pol._INTENT
                            if any(q['code'] == category + '_semantics_unresolved' for q in issues))
    return [feature for feature in _FEATURES if feature in active and feature in affected]


def _network_resource(value):
    return dict(type='network_declaration', kind=value.kind, assigned_context=a._context(value.assigned_scope),
        mode=value.mode, status=value.status, address=value.address, netmask=value.netmask,
        prefix_length=value.prefix_length, vlan_id=value.vlan_id,
        parent_id=value.parent.item_id if value.parent else None, member_ids=[m.item_id for m in value.members],
        destination=value.destination, gateway=value.gateway, device_id=value.device.item_id if value.device else None)


def _policy_resource(value):
    return dict(type='policy_declaration', table_id=value.table_id, family=value.family, order=value.order,
        action=value.action, status=value.status, logging=value.logging, logging_start=value.logging_start,
        negations=[dict(field_name=k, value=v) for k, v in value.negations],
        references=[dict(role=r.role, state=r.state, candidate_ids=list(r.item_ids)) for r in value.references],
        intents=[dict(category=i.category, field_name=i.field_name) for i in value.intents])


def _assemble(parsed, selected, scope, decisions):
    raw = parsed.source
    document = a._assemble(parsed, selected, scope, decisions[:4], len(raw),
                           raw.count(b'\n') + raw.count(b'\r') - raw.count(b'\r\n') + 1)
    # Geometry/lineage comes from the unchanged four-assessor projection.
    _, _, paths = a._check_geometry(document)
    results = (
        net.assess_networking(parsed, selected_scope=selected, scope=scope, decisions=decisions[4]),
        pol.assess_policies(parsed, selected_scope=selected, scope=scope, decisions=decisions[5]),
    )
    source_ids = {(kind, fact['span']['byte_start'], fact['span']['byte_end']): fact['id']
                  for group, kind in (('tables', 'config'), ('statements', 'statement'))
                  for fact in document['inventory'][group]}
    labels = {r['id']: r['field_name'] for r in document['inventory']['statements']}
    for name, result, decision in zip(_COMPONENTS[4:], results, decisions[4:]):
        table_map = {t.table_id: t for t in result.tables}
        item_map = {i.item_id: i for i in result.items}
        for group, mapping in (('tables', table_map), ('items', item_map)):
            for fact in document['inventory'][group]:
                record = mapping.get(fact['id'])
                if record is None:  # VDOM declaration edits are not semantic inventory items.
                    continue
                fields = []
                blocked_policy = (name == 'policies' and record.feature == 'access_policies'
                    and 'access_policies' in scope['selected'] + scope['approved_dependencies']
                    and (record.effective_scope == selected or record.effective_scope.kind == 'unresolved'))
                for field in record.fields:
                    ref = source_ids[a._node_key(field.node)] if field.node else None
                    fields.append(dict(source_id=ref, name=labels.get(ref) if ref else field.name,
                                       disposition='blocked' if blocked_policy else field.disposition,
                                       provenance=field.provenance))
                view = dict(component=name, effective_context=a._context(record.effective_scope),
                            scope_provenance=record.scope_provenance, fields=fields)
                if group == 'items':
                    view.update(disposition=record.disposition, omitted_defaults=record.omitted_defaults)
                fact['views'].append(view)
        questions = a._issues(name, result.issues, parsed.sha256, {})
        document['components'].append(dict(name=name, blocked=result.blocked, dependency_features=[],
            decisions=_bucket(name, decision, parsed.sha256), issue_ids=[q['id'] for q in questions], **a._flags()))
        document['issues'].extend(questions)
        project = _network_resource if name == 'networking' else _policy_resource
        document['resources'].extend(dict(item_id=r.item_id, component=name, definition=project(r), **a._flags())
                                     for r in result.resources)
    document['version'] = 2
    document['blocked'] = any(c['blocked'] for c in document['components'])
    for component in document['components']:
        component['blocked_features'] = _blocked_features(component['name'],
            [q for q in document['issues'] if q['component'] == component['name']], scope, paths)
    document['blocked_features'] = [f for f in _FEATURES if any(f in c['blocked_features'] for c in document['components'])]
    return document


def _v1_projection(document):
    base = deepcopy(document)
    base['version'] = 1
    del base['blocked_features']
    base['components'] = base['components'][:4]
    for component in base['components']:
        del component['blocked_features']
    for group in ('tables', 'items'):
        for record in base['inventory'][group]:
            record['views'] = record['views'][:4]
    base['resources'] = [r for r in base['resources'] if r['component'] in a._COMPONENTS]
    base['issues'] = [q for q in base['issues'] if q['component'] in a._COMPONENTS]
    base['blocked'] = any(c['blocked'] for c in base['components'])
    return base


def _check_extra_relations(document, records, children, paths):
    source_hash = document['source_sha256']
    selected, scope = document['selected_context'], document['scope']
    active = scope['selected'] + scope['approved_dependencies']
    views, owned_issues, decisions = {}, defaultdict(list), []
    seen_issues = {q['id'] for q in document['issues'] if q['component'] in a._COMPONENTS}
    for issue in document['issues']:
        if issue['component'] in a._COMPONENTS:
            continue
        ref = issue['source_id']
        preimage = {k: v for k, v in issue.items() if k != 'id'}
        if (ref not in records or issue['span'] != records[ref][1]['span'] or issue['id'] in seen_issues
                or issue['id'] != a._id('source_issue', [source_hash, preimage])
                or any(issue[k] is not None for k in ('transport', 'clause_index', 'clause_id', 'selector_field', 'field_name'))
                or issue['resolution_only']):
            a._reject()
        seen_issues.add(issue['id'])
        owned_issues[(issue['component'], ref)].append(issue)
    for component in document['components']:
        name = component['name']
        questions = [q for q in document['issues'] if q['component'] == name]
        if (component['blocked_features'] != _blocked_features(name, questions, scope, paths)
                or component['issue_ids'] != [q['id'] for q in questions] or component['blocked'] != bool(questions)):
            a._reject()
        if name in a._COMPONENTS:
            continue
        if component['dependency_features']:
            a._reject()
        decision = _typed_decisions(name, component['decisions'], source_hash)
        decisions.append(decision)
        if _bucket(name, decision, source_hash) != component['decisions']:
            a._reject()
        binding = a._context(decision.unscoped_binding) if decision and decision.unscoped_binding else None
        for ref, (group, fact) in records.items():
            if group not in ('tables', 'items'):
                continue
            expected_names = [] if group == 'items' and fact['role'] == 'scope_declaration' else list(_COMPONENTS)
            if [v['component'] for v in fact['views']] != expected_names:
                a._reject()
            if not expected_names:
                continue
            view = fact['views'][_COMPONENTS.index(name)]
            original = fact['source_context']
            effective = binding if original['kind'] == 'unresolved' and binding else original
            provenance = 'operator' if effective != original else 'explicit' if original['kind'] != 'unresolved' else 'unknown'
            # Global interface placement and explicit VDOM assignment are distinct facts.
            if group == 'items' and name == 'networking' and paths[ref] == net._INTERFACE and effective['kind'] == 'global':
                effective = view['effective_context']
                if effective['kind'] not in ('vdom', 'unresolved'):
                    a._reject()
                provenance = 'explicit' if effective['kind'] == 'vdom' else 'unknown'
                if effective['kind'] == 'vdom' and not any(records[c][0] == 'statements' and
                        records[c][1]['field_name'] == 'vdom' for c in children[ref]):
                    a._reject()
            if view['effective_context'] != effective or view['scope_provenance'] != provenance:
                a._reject()
            refs = [c for c in children[ref] if records[c][0] in ('tables', 'statements')]
            if [f['source_id'] for f in view['fields'] if f['source_id'] is not None] != refs:
                a._reject()
            virtual = set().union(*net._ALLOWED.values()) if name == 'networking' else set(pol._SCALARS) | set(pol._SELECTORS) | {'nat', 'utm-status'}
            for field in view['fields']:
                child = field['source_id']
                label = records[child][1].get('field_name') if child else field['name']
                if (field['name'] != label or child is not None and field['provenance'] != 'explicit'
                        or child is None and (label not in virtual or field['provenance'] != 'unknown')):
                    a._reject()
            feature = ('static_routes' if paths[ref] in net._UNSUPPORTED_ROUTING else fact['feature']) if name == 'networking' else fact['feature']
            relevant = feature in (net._FEATURES if name == 'networking' else ('access_policies',))
            if (name == 'policies' and relevant and feature in active
                    and (effective == selected or effective['kind'] == 'unresolved')
                    and any(field['disposition'] != 'blocked' for field in view['fields'])):
                a._reject()
            if group == 'items':
                if not relevant or feature not in active:
                    allowed = ('not_selected',) if relevant else ('pending',)
                elif effective['kind'] == 'unresolved':
                    allowed = ('unresolved_scope',)
                elif effective != selected:
                    allowed = ('out_of_scope',)
                else:
                    allowed = ('blocked', 'normalized') if name == 'networking' else ('blocked',)
                if view['disposition'] not in allowed:
                    a._reject()
                views[(name, ref)] = view
                if view['disposition'] in ('blocked', 'unresolved_scope') and not owned_issues[(name, ref)]:
                    a._reject()
            elif name == 'policies' and feature == 'access_policies' and feature in active:
                codes = {q['code'] for q in owned_issues[(name, ref)]}
                if (effective == selected and 'effective_policy_semantics_unresolved' not in codes
                        or effective['kind'] == 'unresolved' and 'unresolved_scope' not in codes):
                    a._reject()
    if document['blocked_features'] != [f for f in _FEATURES if any(f in c['blocked_features'] for c in document['components'])]:
        a._reject()
    if document['blocked'] != any(c['blocked'] for c in document['components']):
        a._reject()
    candidate_index = defaultdict(list)
    for ref, (group, fact) in sorted(records.items(), key=lambda pair: pair[1][1]['span']['byte_start']):
        if group == 'items' and ('policies', ref) in views:
            context = views[('policies', ref)]['effective_context']
            candidate_index[(context['kind'], context['vdom'], paths[ref], fact['key_digest'])].append(ref)
    extras = {}
    orders = defaultdict(list)
    for resource in document['resources']:
        name, ref, definition = resource['component'], resource['item_id'], resource['definition']
        if name in a._COMPONENTS:
            continue
        if (ref in extras or ref not in records or records[ref][0] != 'items'
                or records[ref][1]['role'] != 'entry' or (name, ref) not in views):
            a._reject()
        extras[ref] = resource
        view, path = views[(name, ref)], paths[ref]
        if view['effective_context'] != selected:
            a._reject()
        if name == 'networking':
            if (definition['type'] != 'network_declaration' or view['disposition'] != 'normalized'
                    or a.n._feature(path) not in active or definition['assigned_context'] != selected
                    or path != {'physical': net._INTERFACE, 'vlan': net._INTERFACE,
                                'zone': net._ZONE, 'static_route': net._ROUTE}[definition['kind']]):
                a._reject()
            _check_network_definition(definition)
        else:
            if (definition['type'] != 'policy_declaration' or view['disposition'] != 'blocked'
                    or 'access_policies' not in active or path not in pol._PATHS
                    or definition['family'] != pol._PATHS[path] or definition['table_id'] != records[ref][1]['table_id']
                    or not any(q['code'] == 'dependency_semantics_unresolved' for q in owned_issues[(name, ref)])):
                a._reject()
            orders[definition['table_id']].append((records[ref][1]['span']['byte_start'], definition['order']))
            _check_policy_definition(definition, ref, records, paths, views, candidate_index)
            if ('network_objects' not in active
                    and any(r['role'] in ('srcaddr', 'dstaddr')
                            and (not r['candidate_ids'] or any(paths[child] != ('firewall', 'vip')
                                 for child in r['candidate_ids'])) for r in definition['references'])
                    and not any(q['code'] == 'unselected_feature_dependency' for q in owned_issues[(name, ref)])):
                a._reject()
            if any(paths[child] == ('firewall', 'vip') for r in definition['references']
                   for child in r['candidate_ids']):
                codes = {q['code'] for q in owned_issues[(name, ref)]}
                if ('nat_semantics_unresolved' not in codes
                        or 'nat' not in active and 'unselected_feature_dependency' not in codes):
                    a._reject()
    for values in orders.values():
        if [order for _, order in sorted(values)] != list(range(len(values))):
            a._reject()
    for (name, ref), view in views.items():
        if view['disposition'] in ('normalized', 'assessed_unresolved'):
            if name != 'networking' or ref not in extras or extras[ref]['component'] != name:
                a._reject()
        if name == 'policies' and paths[ref] in pol._PATHS and view['disposition'] == 'blocked':
            if ref not in extras or extras[ref]['component'] != name:
                a._reject()
    for ref, resource in extras.items():
        if resource['component'] != 'networking':
            continue
        d = resource['definition']
        references = [(d['parent_id'], 'physical')] if d['parent_id'] else []
        references += [(i, None) for i in d['member_ids']]
        references += [(d['device_id'], None)] if d['device_id'] else []
        for child, kind in references:
            target = extras.get(child)
            if (target is None or target['component'] != 'networking' or target['definition']['kind'] not in ('physical', 'vlan')
                    or kind and target['definition']['kind'] != kind or child == ref):
                a._reject()
    return tuple(decisions)


def _check_network_definition(d):
    kind = d['kind']
    if kind in ('physical', 'vlan'):
        if (d['mode'] != 'static' or d['status'] not in ('up', 'down')
                or net._ip_mask((d['address'], d['netmask'])) != (d['address'], d['netmask'], d['prefix_length'])
                or d['address'] is None or d['member_ids'] or any(d[k] is not None for k in ('destination', 'gateway', 'device_id'))
                or (kind == 'vlan') != (d['vlan_id'] is not None and d['parent_id'] is not None)
                or kind == 'physical' and (d['vlan_id'] is not None or d['parent_id'] is not None)):
            a._reject()
    elif kind == 'zone':
        if (not d['member_ids'] or len(set(d['member_ids'])) != len(d['member_ids'])
                or any(d[k] is not None for k in ('mode', 'status', 'address', 'netmask', 'prefix_length', 'vlan_id',
                                                 'parent_id', 'destination', 'gateway', 'device_id'))):
            a._reject()
    else:
        if (d['status'] not in ('enable', 'disable') or d['device_id'] is None or d['member_ids']
                or any(d[k] is not None for k in ('mode', 'address', 'netmask', 'prefix_length', 'vlan_id', 'parent_id'))
                or d['destination'] is None or str(net.IPv4Network(d['destination'], strict=True)) != d['destination']
                or d['gateway'] is None or str(net.IPv4Address(d['gateway'])) != d['gateway']):
            a._reject()


def _check_policy_definition(d, ref, records, paths, views, candidate_index):
    if [r['field_name'] for r in d['negations']] != [k for k in ('srcaddr-negate', 'dstaddr-negate', 'service-negate')
                                                         if any(r['field_name'] == k for r in d['negations'])]:
        a._reject()
    roles = {role: index for index, role in enumerate(pol._SELECTORS)}
    if [roles[r['role']] for r in d['references']] != sorted(roles[r['role']] for r in d['references']):
        a._reject()
    for intent in d['intents']:
        if pol._INTENT_FIELDS.get(intent['field_name']) != intent['category']:
            a._reject()
    address = (('firewall', 'address'), ('firewall', 'addrgrp')) if d['family'] == 'ipv4' else (
        ('firewall', 'address6'), ('firewall', 'addrgrp6'))
    namespaces = dict(srcintf=(net._INTERFACE, net._ZONE), dstintf=(net._INTERFACE, net._ZONE),
        srcaddr=address, dstaddr=address + ((('firewall', 'vip'),) if d['family'] == 'ipv4' else ()),
        service=(a.svc._CUSTOM, a.svc._GROUP),
        schedule=tuple(a.cal._BASE + (k,) for k in ('recurring', 'onetime', 'group')))
    for reference in d['references']:
        candidates = reference['candidate_ids']
        if reference['state'] != ('missing' if not candidates else 'located' if len(candidates) == 1 else 'ambiguous'):
            a._reject()
        for child in candidates:
            if (child not in records or records[child][0] != 'items' or paths[child] not in namespaces[reference['role']]
                    or views[('policies', child)]['effective_context'] != views[('policies', ref)]['effective_context']):
                a._reject()
        if candidates:
            context = views[('policies', ref)]['effective_context']
            digest = records[candidates[0]][1]['key_digest']
            expected = [child for path in namespaces[reference['role']]
                        for child in candidate_index[(context['kind'], context['vdom'], path, digest)]]
            if candidates != expected:
                a._reject()


def _validated_bytes(document, expected_source_sha256=None, original_source=None):
    encoded = a._canonical(document)
    _VALIDATOR.validate(document)
    if [c['name'] for c in document['components']] != list(_COMPONENTS):
        a._reject()
    base = _v1_projection(document)
    a._validated_bytes(base, expected_source_sha256)
    # Index the actual six-view records, after v1 has validated their common geometry.
    _, children, paths = a._check_geometry(base)
    records = {r['id']: (group, r) for group, rows in document['inventory'].items() for r in rows}
    extra_decisions = _check_extra_relations(document, records, children, paths)
    if original_source is not None:
        parsed = a._verified_original(original_source)
        if parsed.sha256 != document['source_sha256']:
            a._reject()
        decisions = tuple(a._typed_decisions(c['name'], c['decisions'], parsed.sha256)
                          for c in document['components'][:4]) + extra_decisions
        expected = _assemble(parsed, a._scope(document['selected_context']), document['scope'], decisions)
        if a._canonical(expected) != encoded:
            a._reject()
    return encoded


def build_assessment_v2(parsed, *, selected_scope, scope, address_decisions=None, ipv6_decisions=None,
                        service_decisions=None, schedule_decisions=None, networking_decisions=None, policy_decisions=None):
    """Reparse owned bytes and run exactly six assessors with the same frozen scope."""
    def produce():
        verified = a._verified_original(parsed)
        body = _assemble(verified, selected_scope, scope, (address_decisions, ipv6_decisions,
            service_decisions, schedule_decisions, networking_decisions, policy_decisions))
        _validated_bytes(body)
        return body
    return a._guard(produce)


def load_assessment_v2(raw_json, *, expected_source_sha256=None, original_source=None):
    """Representation only; optional exact original reprojection is not approval."""
    def load():
        body = json.loads(a._json_bytes(raw_json).decode('utf-8'), object_pairs_hook=a.core._unique,
                          parse_constant=a.core._reject)
        _validated_bytes(body, expected_source_sha256, original_source)
        return body
    return a._guard(load)


def validate_assessment_v2(document, *, expected_source_sha256=None, original_source=None):
    a._guard(lambda: _validated_bytes(document, expected_source_sha256, original_source))


def canonical_assessment_v2_bytes(document):
    return a._guard(lambda: _validated_bytes(document))


def assessment_v2_digest(document):
    return hashlib.sha256(canonical_assessment_v2_bytes(document)).hexdigest()
