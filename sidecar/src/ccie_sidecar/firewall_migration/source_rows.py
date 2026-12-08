"""Source-only, field-allowlisted FortiOS declarations for the sealed local renderer."""
import hashlib
import json

from . import analysis_protocol as protocol, assessment as a, normalize as n

KEYS = {
    'policies': ('policyId', 'name', 'enabled', 'action', 'from', 'to', 'source', 'destination',
                 'service', 'schedule', 'identity', 'inspection', 'logging'),
    'nat': ('name', 'enabled', 'mode', 'from', 'to', 'originalSource',
            'originalDestination', 'originalService', 'translatedSource',
            'translatedDestination', 'translatedService'),
    'objects': ('name', 'value', 'members'),
    'interfaces': ('name', 'address', 'vdom', 'members'),
    'routes': ('destination', 'gateway', 'interface', 'distance', 'priority', 'vrf'),
}
FEATURE = {'policies': 'access_policies', 'nat': 'nat', 'objects': 'network_objects',
           'interfaces': 'interfaces_zones', 'routes': 'static_routes'}
PATHS = {
    ('firewall', 'policy'): ('policies', 'ipv4-policy'),
    ('firewall', 'policy6'): ('policies', 'ipv6-policy'),
    ('firewall', 'proxy-policy'): ('policies', 'uninterpreted'),
    ('firewall', 'local-in-policy'): ('policies', 'uninterpreted'),
    ('firewall', 'central-snat-map'): ('nat', 'central-snat'),
    ('firewall', 'vip'): ('nat', 'vip'),
    ('firewall', 'address'): ('objects', 'address'),
    ('firewall', 'addrgrp'): ('objects', 'address-group'),
    ('firewall', 'address6'): ('objects', 'ipv6-address'),
    ('firewall', 'addrgrp6'): ('objects', 'ipv6-address-group'),
    ('firewall', 'service', 'custom'): ('objects', 'service'),
    ('firewall', 'service', 'group'): ('objects', 'service-group'),
    ('system', 'interface'): ('interfaces', 'interface'),
    ('system', 'zone'): ('interfaces', 'zone'),
    ('router', 'static'): ('routes', 'static-route'),
    ('router', 'static6'): ('routes', 'static6-route'),
}
# Exactly these source statements can enter renderer cells; never dump an AST or arbitrary fields.
FIELDS = {
    'policies': {'name': ('name',), 'enabled': ('status',), 'action': ('action',),
                 'from': ('srcintf',), 'to': ('dstintf',), 'source': ('srcaddr', 'srcaddr6'),
                 'destination': ('dstaddr', 'dstaddr6'), 'service': ('service',),
                 'schedule': ('schedule',), 'identity': ('users', 'groups', 'fsso',
                   'fsso-agent-for-ntlm', 'identity-based', 'identity-based-policy', 'auth-path',
                   'auth-cert', 'disclaimer', 'ntlm', 'rsso', 'guest-group', 'auth-redirect-addr'),
                 'inspection': ('utm-status', 'inspection-mode', 'profile-type', 'profile-group',
                   'av-profile', 'webfilter-profile', 'dnsfilter-profile', 'ips-sensor',
                   'application-list', 'ssl-ssh-profile', 'ssh-filter-profile', 'emailfilter-profile',
                   'dlp-sensor', 'dlp-profile', 'waf-profile', 'file-filter-profile', 'icap-profile',
                   'voip-profile', 'ips-voip-filter'),
                 'logging': ('logtraffic', 'logtraffic-start')},
    'nat': {'name': ('name',), 'enabled': ('status',), 'mode': ('type', 'nat', 'ippool',
               'portforward', 'protocol', 'fixedport'), 'from': ('srcintf',),
            'to': ('dstintf', 'extintf'), 'originalSource': ('srcaddr', 'srcaddr6', 'orig-addr'),
            'originalDestination': ('dstaddr', 'dstaddr6', 'dst-addr', 'extip'),
            'originalService': ('service', 'extport'),
            'translatedSource': ('natip', 'poolname', 'nat-ippool'),
            'translatedDestination': ('mappedip',), 'translatedService': ('mappedport',)},
    'objects': {'value': ('subnet', 'start-ip', 'end-ip', 'ip6', 'type', 'fqdn',
                          'protocol', 'tcp-portrange', 'udp-portrange', 'sctp-portrange'),
                'members': ('member',)},
    'interfaces': {'address': ('ip', 'ip6'), 'vdom': ('vdom',), 'members': ('interface',)},
    'routes': {'destination': ('dst', 'dst6'), 'gateway': ('gateway', 'gateway6'),
               'interface': ('device',), 'distance': ('distance',),
               'priority': ('priority',), 'vrf': ('vrf',)},
}


def _fields(item, category, kind, policy_nat=False):
    allowed = {name for names in FIELDS[category].values() for name in names}
    if category == 'policies':
        allowed.add('name')
    negation_cells = ({'srcaddr-negate': 'source', 'dstaddr-negate': 'destination',
                       'service-negate': 'service'} if category == 'policies' else
                      {'srcaddr-negate': 'originalSource', 'dstaddr-negate': 'originalDestination',
                       'service-negate': 'originalService'} if policy_nat else {})
    statements = {}
    negations = {}
    for field in item.fields:
        node = field.node
        if node is None or node.kind != 'statement' or len(node.tokens) < 2:
            continue
        if node.tokens[1] in negation_cells and node.tokens[0] in ('set', 'unset'):
            value = (node.tokens[2] if node.tokens[0] == 'set' and len(node.tokens) == 3
                     else 'unset' if node.tokens == ('unset', node.tokens[1]) else 'unknown')
            negations.setdefault(negation_cells[node.tokens[1]], []).append(
                f'{node.tokens[1]}: {value}')
        if node.tokens[1] in allowed and node.tokens == ('unset', node.tokens[1]):
            statements.setdefault(node.tokens[1], []).append('unset')
        elif len(node.tokens) >= 3 and node.tokens[0] == 'set' and node.tokens[1] in allowed:
            operands = node.tokens[2:]
            statements.setdefault(node.tokens[1], []).append(
                operands[0] if len(operands) == 1 else json.dumps(operands, ensure_ascii=False))
    cells = {}
    for cell in KEYS[category]:
        names = FIELDS[category].get(cell, ())
        values = ([item.key] if cell == 'policyId' else
                  [statements['name'][-1]] if cell == 'name' and category == 'policies' and statements.get('name')
                  else [item.key] if cell == 'name' else
                  [f'{name}: {value}' if cell in ('identity', 'inspection', 'logging', 'mode', 'value') else value
                   for name in names for value in statements.get(name, ())])
        cells[cell] = (values[0] if len(values) == 1 else json.dumps(values, ensure_ascii=False)
                       if values else 'Not specified')
        if cell in negations:
            cells[cell] += ' | ' + ' | '.join(negations[cell])
    return cells


def project(parsed, raw_inputs, binding, category, offset, limit, query):
    inputs = protocol.load_analysis_inputs(raw_inputs, expected_source_sha256=parsed.sha256)
    authoritative = dict(sourceSha256=parsed.sha256,
        contextKey=hashlib.sha256(a._canonical(inputs['selected_context'])).hexdigest(),
        assessmentDigest=binding['assessmentDigest'])
    if binding != authoritative:
        raise ValueError('invalid_binding')
    selected = inputs['scope']['selected'] + inputs['scope']['approved_dependencies']
    scope = inputs['selected_context']
    if FEATURE[category] not in selected and not (category == 'objects' and 'service_objects' in selected):
        return dict(binding=authoritative, category=category, offset=offset, limit=limit,
                    total=0, matched=0, scope='not_selected', rows=[])
    tables, inventory = n._inventory(parsed, None)
    table_paths = {table.table_id: table.path for table in tables}
    total = matched = 0
    rows = []
    table_order = {}
    needle = query.casefold()
    for item in inventory:
        table_order[item.table_id] = table_order.get(item.table_id, 0) + 1
        path = table_paths.get(item.table_id)
        if path is None:
            continue
        category_kind = PATHS.get(path)
        if category_kind is None and category == 'nat' and path in (('firewall', 'vipgrp'),
                ('firewall', 'vip6'), ('firewall', 'vipgrp6'), ('firewall', 'ippool'), ('firewall', 'ippool6')):
            category_kind = ('nat', 'uninterpreted')
        if category_kind is None or category_kind[0] != category:
            if category != 'nat' or path not in (('firewall', 'policy'), ('firewall', 'policy6')):
                continue
            intent = ('nat', 'ippool', 'poolname', 'fixedport', 'natip')
            if not any(f.name in intent for f in item.fields):
                continue
            nat_directives = [f.node.tokens for f in item.fields if f.name == 'nat' and f.node]
            enabled = nat_directives == [('set', 'nat', 'enable')]
            category_kind = ('nat', 'policy-snat' if enabled else 'uninterpreted')
        if category == 'objects' and ('service_objects' if path[:2] == ('firewall', 'service')
                                      else 'network_objects') not in selected:
            continue
        component = ('networking' if category in ('interfaces', 'routes') else
                     'policies' if category == 'policies' or category_kind[1] == 'policy-snat' else
                     'nat' if category == 'nat' else
                     'protocol_services' if path[:2] == ('firewall', 'service') else
                     'ipv6_addresses' if path in (('firewall', 'address6'), ('firewall', 'addrgrp6')) else
                     'ipv4_addresses')
        bucket = inputs['component_decisions'].get(component)
        bound = any(r['answer']['type'] == 'unscoped_binding' for r in bucket['answers']) if bucket else False
        source_scope = item.source_scope
        in_scope = (source_scope.kind == scope['kind'] and source_scope.vdom == scope['vdom']) or (
            source_scope.kind == 'unresolved' and bound)
        if (not in_scope and category == 'interfaces' and path == ('system', 'interface')
                and source_scope.kind == 'global' and scope['kind'] == 'vdom'):
            # An explicit interface VDOM declaration is a source fact, not inferred assignment.
            in_scope = any(f.name == 'vdom' and f.node is not None and
                           f.node.tokens == ('set', 'vdom', scope['vdom']) for f in item.fields)
        if not in_scope:
            continue
        total += 1
        kind = category_kind[1]
        cells = _fields(item, category, kind, category == 'nat' and
                        path in (('firewall', 'policy'), ('firewall', 'policy6')))
        limited = [key for key, value in cells.items() if len(value) > 512]
        for key in limited:
            cells[key] = cells[key][:512]
        if needle and not any(needle in value.casefold() for value in cells.values()):
            continue
        matched += 1
        if matched <= offset or len(rows) >= limit:
            continue
        row_id = hashlib.sha256(json.dumps([parsed.sha256, authoritative['contextKey'], item.item_id,
            kind], separators=(',', ':')).encode()).hexdigest()
        rows.append(dict(id='r_' + row_id, type=kind, order=table_order[item.table_id],
                         cells=cells, limitedFields=limited))
    return dict(binding=authoritative, category=category, offset=offset, limit=limit,
                total=total, matched=matched, scope='selected', rows=rows)
