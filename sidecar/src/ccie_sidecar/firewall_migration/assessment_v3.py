"""Explicit nine-slice protected drafts. Representation is not authority.

Known private addresses remain sensitive. Only fixed allowlist projectors below
may cross the body boundary; never serialize assessor dataclasses generically.
"""
from collections import defaultdict
from copy import deepcopy
import hashlib
import json
from pathlib import Path

from . import assessment as a, assessment_v2 as v2, nat, identity, inspection

AssessmentError = a.AssessmentError
_COMPONENTS = (*v2._COMPONENTS, 'nat', 'identity', 'inspection')
_NEW = _COMPONENTS[6:]
_FEATURES = v2._FEATURES
MAX_BYTES = 134217728
MAX_QUESTIONS = 300000
MAX_REQUIREMENTS = 1100000
MAX_EDGES = 1500000
_NAT_CODES = '''unresolved_scope effective_nat_semantics_unresolved repeated_table_semantics_unresolved
mode_mutation_unresolved unsupported_mode_field duplicate_mode_field table_mutation_unresolved unsupported_nat_table
missing_central_nat missing_ngfw_mode missing_mode_settings mode_release_applicability_unresolved contradictory_mode_facts
missing_reference ambiguous_reference dependency_semantics_unresolved invalid_declaration_name duplicate_name
 declaration_context_unresolved field_mutation_unresolved duplicate_field unsupported_vip_filter unsupported_vip_field
missing_type missing_extip missing_mappedip missing_extintf missing_portforward missing_protocol missing_extport missing_mappedport
unsupported_vip_type nonliteral_extip nonliteral_mappedip unknown_interface_binding unknown_portforward
unsupported_vip_protocol unsupported_vip_port inapplicable_port_fields unsupported_nat_declaration
ambiguous_scope_semantics ambiguous_source_semantics'''.split()
_ID_CODES = '''unresolved_scope duplicate_table unsupported_policy_kind unsupported_identity_table ambiguous_table_semantics
duplicate_identity_item unsupported_identity_field identity_field_mutation duplicate_identity_field missing_identity_value
unsupported_identity_value empty_identity_reference invalid_identity_reference_arity duplicate_identity_reference
identity_reference_missing identity_reference_ambiguous unsupported_individual_or_ntlm_path
unsupported_heterogeneous_identity_path relationship_requires_reimport empty_directory_group incomplete_match_structure
unsupported_group_identity_mode missing_group_relationship missing_fsso_agent_relationship missing_collector_declaration
invalid_collector_declaration live_user_ip_maps_unverified unsupported_identity_mode unsupported_policy_identity_selector
unverified_policy6_identity_applicability incomplete_ldap_declaration directory_product_not_verified
ambiguous_scope_semantics ambiguous_source_semantics'''.split()
_INS_CODES = '''unresolved_table_semantics unresolved_scope duplicate_table_context uncertain_declaration_context
invalid_declaration_name duplicate_declaration unselected_inspection_dependency unsupported_policy_inspection_semantics
unsupported_nested_material unsupported_protection_role unsupported_material_field duplicate_field unresolved_field_mutation
invalid_literal reference_unresolved reference_ambiguous reference_missing missing_material_control
contradictory_profile_architecture inspection_architecture_mismatch ambiguous_scope_semantics ambiguous_source_semantics'''.split()
_CODES = dict(nat=_NAT_CODES, identity=_ID_CODES, inspection=_INS_CODES)
_QCODES = dict(nat=['missing_nat_mode'], identity=['missing_identity_value', 'missing_identity_relationship',
    'relationship_requires_reimport', 'directory_product_attestation'], inspection=[
    'missing_material_control', 'reference_unresolved', 'reference_ambiguous', 'reference_missing',
    'unsupported_policy_inspection_semantics', 'inspection_architecture_mismatch'])
_ID_KINDS = list(dict.fromkeys(identity._PATHS.values())) + ['unsupported_policy', 'unsupported_identity']
_INS_KINDS = list(dict.fromkeys(inspection._PATHS.values()))
_NAT_KINDS = ['settings', 'vip', 'vipgrp', 'ippool', 'central-snat-map', 'vip6', 'vipgrp6', 'ippool6']
_ID_FIELDS = sorted(set().union(*(set(d) for d in identity._ENUMS.values()),
    *(set(d) for d in identity._PRESENCE.values()), *(set(d) for d in identity._OMITTED.values()),
    {name for _, name in identity._ROLES}, identity._OTHER_POLICY, identity._UNSUPPORTED_POLICY,
    {'group-name', 'groups', 'users', 'fsso-groups', 'fsso-agent-for-ntlm'}))
_INS_FIELDS = sorted(set(inspection._CONTROLS) | set(inspection._ROLES) | inspection._EXTRA_ROLES | {'status', 'feature-set'})
_NAT_FIELDS = sorted(set(nat._MODE) | nat._ALLOWED | {'nat', 'member'})
_FIELDS = dict(nat=_NAT_FIELDS, identity=_ID_FIELDS, inspection=_INS_FIELDS)
_ENUM_VALUES = sorted(set().union(*(set(c) for d in identity._ENUMS.values() for c in d.values()),
    *(set(c) for c in inspection._POLICY_ENUMS.values()), *(set(c) for c in nat._MODE.values()),
    {'active_directory', 'other', 'unknown'}))
_REQUIREMENT_CODES = list(identity._REQUIREMENTS) + list(inspection._COMMON_REQUIREMENTS) + [
    f + '_actions_order_failure' for f in ('file_malware', 'intrusion', 'application', 'url_dns')] + [
    'tls_architecture_privacy_trust_failure_exclusions']


def _object(properties):
    return dict(type='object', additionalProperties=False, required=list(properties), properties=properties)


def _array(items, cap, **kwargs):
    return dict(type='array', items=items, maxItems=cap, **kwargs)


def _enum(values):
    return {'enum': list(values)}


def _ref(name):
    return {'$ref': '#/$defs/' + name}


_SCHEMA = json.loads(Path(__file__).with_name('assessment_v3.schema.json').read_text('utf-8'))
_SCHEMA['$defs'] = deepcopy(v2._SCHEMA['$defs'])
_d = _SCHEMA['$defs']
_id, _span, _bool = _ref('id'), _ref('span'), {'type': 'boolean'}
_nullable = {'anyOf': [_id, {'type': 'null'}]}
_flags = {key: dict(type='boolean', const=value) for key, value in a._flags().items()}
_provenance = _enum(['EXPLICIT', 'OPERATOR', 'UNKNOWN', 'EXPLICIT_FORTIOS_7_6_4_CLI', 'explicit', 'operator', 'unknown'])
_field_codes = sorted(set(_ID_FIELDS + _INS_FIELDS + _NAT_FIELDS))
_d['v3_field'] = _object(dict(id=_id, code=_enum([None] + _field_codes), span=_span,
    disposition=_enum(['blocked', 'omitted_unknown', 'omitted_sensitive', 'presence_only', 'separate_slice',
        'nested_match_accounted', 'mutation_unresolved', 'operator_missing_value', 'operator_missing_relationship',
        'unsupported_subtree', 'unsupported_material', 'unsupported_policy_material', 'other_slice',
        'literal', 'unresolved', 'operator_literal', 'missing']), provenance=_provenance))
_d['v3_fact'] = _object(dict(code=_enum(_field_codes), value=_enum(_ENUM_VALUES), provenance=_provenance,
                            span={'anyOf': [_span, {'type': 'null'}]}))
_roles = sorted({r for r, _ in identity._ROLES.values()} | set(inspection._ROLES) |
                {'opaque_directory_group', 'match_structure', 'extintf', 'member'})
_namespaces = sorted(set(inspection._ROLES.values()) | {('system', 'interface'), ('firewall', 'vip'),
                     ('firewall', 'vipgrp'), ()})
_d['v3_reference'] = _object(dict(id=_id, role=_enum(_roles), namespace=_enum([list(p) for p in _namespaces]),
    candidate_ids=_array(_id, 500000, uniqueItems=True), state=_enum([
        'located', 'missing', 'ambiguous', 'unresolved', 'directory_unverified']),
    span=_span, provenance=_provenance))
_common = dict(table_id=_id, kind=_enum(_ID_KINDS + _INS_KINDS + _NAT_KINDS),
    source_context=_ref('context'), effective_context=_ref('context'),
    scope_provenance=_enum(['explicit', 'operator', 'unknown']), span=_span,
    fields=_array(_ref('v3_field'), 1000010))
_d['v3_table'] = _object(dict(_common))
_base = dict(_common, type={'const': 'owned_declaration'}, order={'type': 'integer', 'minimum': 0, 'maximum': 100000},
    facts=_array(_ref('v3_fact'), 100000), references=_array(_ref('v3_reference'), 500000), declaration_complete=_bool)
_d['identity_definition'] = _object(dict(_base,
    directory_membership=_enum(['not_established', 'configured_unverified']),
    search_authentication=_enum(['not_established', 'configured_unverified']),
    user_ip_acquisition=_enum(['not_established', 'configured_unverified']), enforcement={'const': 'not_established'},
    directory_product=_enum(['unknown', 'active_directory', 'other']), directory_provenance=_enum(['UNKNOWN', 'OPERATOR']),
    target_binding_resolved={'type': 'boolean', 'const': False}))
_d['inspection_definition'] = _object(dict(_base,
    disposition=_enum(['selected', 'dependency_observation_only']),
    effective_protection_resolved={'type': 'boolean', 'const': False},
    target_equivalence_resolved={'type': 'boolean', 'const': False}))
_d['nat_definition'] = _object(dict(type={'const': 'nat_declaration'}, table_id=_id, kind=_enum(_NAT_KINDS[1:]),
    order={'type': 'integer', 'minimum': 0, 'maximum': 100000}, source_context=_ref('context'),
    effective_context=_ref('context'), declaration_complete=_bool, fields=_array(_ref('v3_field'), 1000010),
    external_ip={'anyOf': [{'type': 'string', 'maxLength': 15}, {'type': 'null'}]},
    mapped_ip={'anyOf': [{'type': 'string', 'maxLength': 15}, {'type': 'null'}]},
    portforward=_enum([None, 'enable', 'disable']), protocol=_enum([None, 'tcp', 'udp']),
    external_port={'anyOf': [{'type': 'integer', 'minimum': 1, 'maximum': 65535}, {'type': 'null'}]},
    mapped_port={'anyOf': [{'type': 'integer', 'minimum': 1, 'maximum': 65535}, {'type': 'null'}]},
    source_translation=_enum([None, 'none', 'enabled']), references=_array(_ref('v3_reference'), 500000)))
_d['v3_resource'] = {'oneOf': [_ref('resource')] + [_object(dict(item_id=_id, component={'const': name},
    definition=_ref(name + '_definition'), **_flags)) for name in _NEW]}
_d['v3_issue'] = {'oneOf': [_ref('issue')] + [_object(dict(id=_id, component={'const': name},
    code=_enum(_CODES[name]), source_id=_id, span=_span, blocking=_bool,
    occurrence={'type': 'integer', 'minimum': 0, 'maximum': 100000})) for name in _NEW]}
_d['v3_question'] = _object(dict(id=_id, component=_enum(_NEW), source_id=_id,
    code=_enum(sum(_QCODES.values(), [])), field_name=_enum([None] + _field_codes + ['directory_product']),
    span=_span, ordinal={'anyOf': [{'type': 'integer', 'minimum': 0, 'maximum': 100000}, {'type': 'null'}]},
    choices=_array(_enum(_ENUM_VALUES), 16, uniqueItems=True),
    candidate_ids=_array(_id, 500000, uniqueItems=True), requires_reimport=_bool, answered=_bool))
_d['v3_requirement'] = _object(dict(id=_id, component=_enum(['identity', 'inspection']), source_id=_id,
    code=_enum(_REQUIREMENT_CODES), family=_enum(['identity', 'inspection', 'file_malware', 'intrusion',
        'application', 'url_dns', 'tls', 'profile_group']), span=_span, resolved={'type': 'boolean', 'const': False}))
_d['v3_mode'] = _object(dict(facts=_array(_object(dict(table_id=_id, field_name=_enum(nat._MODE),
    value=_enum(sum((list(v) for v in nat._MODE.values()), [])), provenance=_enum(['explicit', 'operator']))), 200000),
    declared_mode=_enum([None, 'policy', 'central']),
    constraint=_enum([None, 'fortios_7_4_3_policy_based_implies_central']),
    effective_resolved={'type': 'boolean', 'const': False}))
# New decision alternatives never mutate the six frozen buckets or their schemas.
_answer_common = _object(dict(type={'const': 'unscoped_binding'}, context=_ref('selected_context')))
_answer_schemas = {
    'nat': [_object(dict(type={'const': 'missing_mode'}, field_name=_enum(nat._MODE), value=_enum(_ENUM_VALUES), question_id=_id))],
    'identity': [
        _object(dict(type={'const': 'missing_identity_value'}, field_name=_enum(['group-type', 'type', 'group-member-check']), value=_enum(_ENUM_VALUES), question_id=_id)),
        _object(dict(type={'const': 'identity_relationship'}, question_id=_id, candidate_id=_id)),
        _object(dict(type={'const': 'directory_attestation'}, value=_enum(['active_directory', 'other', 'unknown']), question_id=_id))],
    'inspection': [_object(dict(type={'const': 'missing_control'}, field_code=_enum(inspection._CONTROLS), value=_enum(_ENUM_VALUES), question_id=_id))],
}
for _name in _NEW:
    _d[_name + '_decisions'] = _object(dict(source_sha256=_id, answers=_array(_object(dict(
        id=_id, item_id=_nullable, answer={'oneOf': [_answer_common] + _answer_schemas[_name]})), 100000)))
_common_component = dict(blocked=_bool, blocked_features=_ref('features'), dependency_features={'const': []},
    issue_ids=_array(_id, 100000, uniqueItems=True), question_ids=_array(_id, 100000, uniqueItems=True),
    requirement_ids=_array(_id, 1000000, uniqueItems=True), tables=_array(_ref('v3_table'), 2000000), **_flags)
_new_components = []
for _name in _NEW:
    _props = dict(_common_component, name={'const': _name}, decisions={'anyOf': [_ref(_name + '_decisions'), {'type': 'null'}]})
    if _name == 'nat':
        _props['mode'] = _ref('v3_mode')
    elif _name == 'identity':
        _props['target_binding_resolved'] = {'type': 'boolean', 'const': False}
    else:
        _props.update(explicit_facts_complete=_bool, effective_protection_resolved={'type': 'boolean', 'const': False},
                      target_equivalence_resolved={'type': 'boolean', 'const': False})
    _new_components.append(_object(_props))
_d['v3_component'] = {'oneOf': [_ref('component')] + _new_components}
_VALIDATOR = a.core._Validator(_SCHEMA)


def _guard(action):
    try:
        return action()
    except (ValueError, TypeError, UnicodeError, RecursionError, LookupError, AttributeError, a.core.ValidationError):
        pass
    raise AssessmentError('Invalid source assessment.')


def _bounded(value):
    # Charge before deepcopy, expansion, schema traversal or canonical allocation.
    size = 0

    def charge(amount):
        nonlocal size
        size += amount
        if size > MAX_BYTES:
            a._reject()

    def string(value):
        charge(2)
        for char in value:
            code = ord(char)
            if 0xD800 <= code <= 0xDFFF:
                a._reject()
            charge(2 if char in '\"\\\\\b\f\n\r\t' else 6 if code < 32 else
                   1 if code < 128 else 2 if code < 2048 else 3 if code < 65536 else 4)

    def visit(node, depth):
        if depth > 32:
            a._reject()
        if type(node) is dict:
            charge(2 + max(0, len(node) - 1) + len(node))
            for key, child in node.items():
                if type(key) is not str:
                    a._reject()
                string(key)
                visit(child, depth + 1)
        elif type(node) is list:
            charge(2 + max(0, len(node) - 1))
            for child in node:
                visit(child, depth + 1)
        elif type(node) is str:
            string(node)
        elif node is None:
            charge(4)
        elif type(node) is bool:
            charge(4 if node else 5)
        elif type(node) is int:
            charge(len(str(node)))
        else:
            a._reject()

    visit(value, 0)


def _qid(source_hash, name, owner, code, field=None, suffix=''):
    return a._id('source_question_v3', [source_hash, name, owner, code, field, suffix])


def _question(source_hash, name, owner, code, field, span, choices=(), candidates=(), reimport=False, answered=False, suffix=''):
    return dict(id=_qid(source_hash, name, owner, code, field, suffix), component=name, source_id=owner,
                code=code, field_name=field, span=a._span(span), choices=list(choices),
                candidate_ids=list(candidates), requires_reimport=reimport, answered=answered,
                ordinal=int(suffix) if suffix else None)


def _bucket(name, value, source_hash):
    if name in a._COMPONENTS:
        return a._decision_bucket(name, value, source_hash)
    if name in v2._COMPONENTS:
        return v2._bucket(name, value, source_hash)
    if value is None:
        return None
    expected = dict(nat=nat.NatDecisions, identity=identity.IdentityDecisions,
                    inspection=inspection.InspectionDecisions)[name]
    if type(value) is not expected or value.source_sha256 != source_hash:
        a._reject()
    records = []

    def put(owner, answer):
        record = dict(item_id=owner, answer=answer)
        records.append(dict(id=a._id('source_answer', [source_hash, name, record]), **record))

    if value.unscoped_binding is not None:
        put(None, dict(type='unscoped_binding', context=a._context(value.unscoped_binding)))
    if name == 'nat':
        for answer in value.missing_modes:
            put(answer.table_id, dict(type='missing_mode', field_name=answer.field_name, value=answer.value,
                question_id=_qid(source_hash, name, answer.table_id, 'missing_nat_mode', answer.field_name)))
    elif name == 'identity':
        for answer in value.missing_values:
            put(answer.item_id, dict(type='missing_identity_value', field_name=answer.field_name, value=answer.value,
                question_id=_qid(source_hash, name, answer.item_id, 'missing_identity_value', answer.field_name)))
        for answer in value.relationships:
            # The assessor accepts exactly this closed relationship question kind.
            suffix = ':q:missing_identity_relationship:server-name:'
            if not answer.question_id.endswith(suffix):
                a._reject()
            owner = answer.question_id[:-len(suffix)]
            put(owner, dict(type='identity_relationship', candidate_id=answer.candidate_id,
                question_id=_qid(source_hash, name, owner, 'missing_identity_relationship', 'server-name')))
        for answer in value.directory_attestations:
            put(answer.item_id, dict(type='directory_attestation', value=answer.value,
                question_id=_qid(source_hash, name, answer.item_id, 'directory_product_attestation', 'directory_product')))
    else:
        for answer in value.missing_values:
            put(answer.item_id, dict(type='missing_control', field_code=answer.field_code, value=answer.value,
                question_id=_qid(source_hash, name, answer.item_id, 'missing_material_control', answer.field_code)))
    return dict(source_sha256=value.source_sha256, answers=records)


def _typed_decisions(name, bucket, source_hash):
    if name in v2._COMPONENTS:
        return v2._typed_decisions(name, bucket, source_hash)
    if bucket is None:
        return None
    a.core._Validator(dict(_ref(name + '_decisions'), **{'$defs': _d})).validate(bucket)
    if bucket['source_sha256'] != source_hash:
        a._reject()
    binding, groups, seen, seen_questions = None, defaultdict(list), set(), set()
    for record in bucket['answers']:
        owner, answer = record['item_id'], record['answer']
        tag = answer['type']
        if record['id'] in seen or record['id'] != a._id('source_answer', [source_hash, name, dict(item_id=owner, answer=answer)]):
            a._reject()
        seen.add(record['id'])
        if tag != 'unscoped_binding':
            if answer['question_id'] in seen_questions:
                a._reject()
            seen_questions.add(answer['question_id'])
            if tag == 'missing_mode' and answer['value'] not in nat._MODE[answer['field_name']]:
                a._reject()
            if tag == 'missing_control' and answer['value'] not in inspection._CONTROLS[answer['field_code']]:
                a._reject()
            if tag == 'missing_identity_value' and not any(
                    answer['value'] in fields.get(answer['field_name'], ()) for fields in identity._ENUMS.values()):
                a._reject()
        if tag == 'unscoped_binding':
            if owner is not None or binding is not None:
                a._reject()
            binding = a._scope(answer['context'])
        elif owner is None:
            a._reject()
        elif name == 'nat' and tag == 'missing_mode':
            groups['missing_modes'].append(nat.MissingModeDecision(owner, answer['field_name'], answer['value']))
        elif name == 'identity' and tag == 'missing_identity_value':
            groups['missing_values'].append(identity.MissingValueDecision(owner, answer['field_name'], answer['value']))
        elif name == 'identity' and tag == 'identity_relationship':
            groups['relationships'].append(identity.RelationshipDecision(
                owner + ':q:missing_identity_relationship:server-name:', answer['candidate_id']))
        elif name == 'identity' and tag == 'directory_attestation':
            groups['directory_attestations'].append(identity.DirectoryAttestation(owner, answer['value']))
        elif name == 'inspection' and tag == 'missing_control':
            groups['missing_values'].append(inspection.MissingInspectionValue(owner, answer['field_code'], answer['value']))
        else:
            a._reject()
    cls = dict(nat=nat.NatDecisions, identity=identity.IdentityDecisions, inspection=inspection.InspectionDecisions)[name]
    value = cls(source_hash, binding, **{key: tuple(rows) for key, rows in groups.items()})
    if _bucket(name, value, source_hash) != bucket:
        a._reject()
    return value


def _owned_common(record):
    return dict(table_id=record.table_id, kind=record.kind, source_context=a._context(record.source_scope),
                effective_context=a._context(record.effective_scope), scope_provenance=record.scope_provenance,
                span=a._span(record.span))


def _owned_fields(name, fields, source_hash):
    if name == 'identity':
        return [dict(id=a._id('source_field_v3', [source_hash, name, f.field_id]), code=f.name,
            span=a._span(f.span), disposition=f.disposition, provenance=f.provenance) for f in fields]
    return [dict(id=a._id('source_field_v3', [source_hash, name, f.field_id]), code=f.code,
        span=a._span(f.span), disposition=f.disposition, provenance=f.provenance) for f in fields]


def _owned_resource(name, r, source_hash):
    definition = dict(_owned_common(r), type='owned_declaration', order=r.order,
        fields=_owned_fields(name, r.fields, source_hash), declaration_complete=r.declaration_complete)
    if name == 'identity':
        definition.update(facts=[dict(code=f.field_name, value=f.value, provenance=f.provenance, span=None) for f in r.facts],
            references=[dict(id=a._id('source_reference_v3', [source_hash, name, ref.reference_id]),
                role=ref.role, namespace=[], candidate_ids=list(ref.candidate_ids), state=ref.state,
                span=a._span(ref.span), provenance=ref.provenance) for ref in r.references],
            directory_membership=r.directory_membership, search_authentication=r.search_authentication,
            user_ip_acquisition=r.user_ip_acquisition, enforcement=r.enforcement,
            directory_product=r.directory_product, directory_provenance=r.directory_provenance,
            target_binding_resolved=False)
    else:
        definition.update(facts=[dict(code=f.code, value=f.value, provenance=f.provenance, span=a._span(f.span)) for f in r.facts],
            references=[dict(id=a._id('source_reference_v3', [source_hash, name, ref.reference_id]),
                role=ref.role, namespace=list(ref.namespace), candidate_ids=list(ref.candidate_ids), state=ref.state,
                span=a._span(ref.span), provenance=ref.provenance) for ref in r.references],
            disposition=r.disposition, effective_protection_resolved=False, target_equivalence_resolved=False)
    return dict(item_id=r.item_id, component=name, definition=definition, **a._flags())


def _nat_fields(fields, source_hash, owner, opener_span):
    return [dict(id=a._id('source_field_v3', [source_hash, 'nat', owner, pos]),
        code=f.name if f.name in _NAT_FIELDS else None,
        span=a._span(f.node.span if f.node else opener_span), disposition='blocked', provenance=f.provenance)
        for pos, f in enumerate(fields)]


def _nat_resource(r, source_hash, span, item):
    return dict(item_id=r.item_id, component='nat', definition=dict(type='nat_declaration',
        table_id=r.table_id, kind=r.kind, order=r.order, source_context=a._context(r.source_scope),
        effective_context=a._context(r.effective_scope), declaration_complete=r.declaration_complete,
        fields=_nat_fields(item.fields, source_hash, r.item_id, item.node.opener_span),
        external_ip=r.external_ip, mapped_ip=r.mapped_ip, portforward=r.portforward, protocol=r.protocol,
        external_port=r.external_port, mapped_port=r.mapped_port, source_translation=r.source_translation,
        references=[dict(id=a._id('source_reference_v3', [source_hash, 'nat', r.item_id, pos]),
            role=ref.role, namespace=list(('system', 'interface') if ref.role == 'extintf' else ('firewall', 'vip')),
            candidate_ids=list(ref.item_ids), state=ref.state, span=span, provenance='EXPLICIT')
            for pos, ref in enumerate(r.references)]), **a._flags())


def _diagnostics(name, rows, source_hash):
    records = [dict(component=name, code=r.code, source_id=r.source_id, span=a._span(r.span), blocking=r.blocking) for r in rows]
    records.sort(key=lambda r: (r['span']['byte_start'], r['code'], a._canonical(r)))
    counts = defaultdict(int)
    for record in records:
        key = a._canonical(record)
        record['occurrence'] = counts[key]
        counts[key] += 1
        record['id'] = a._id('source_issue_v3', [source_hash, record])
    return records


def _requirements(name, rows, source_hash):
    result = []
    for row in rows:
        record = dict(component=name, source_id=row.policy_id if name == 'identity' else row.item_id,
            code=row.code, family='identity' if name == 'identity' else row.family, span=a._span(row.span), resolved=False)
        record['id'] = a._id('source_requirement_v3', [source_hash, record])
        result.append(record)
    return result


def _affected(name, document):
    affected = {name}
    if (name == 'identity' and any(r['component'] == name for r in document['requirements'])
            or name == 'inspection' and any(r['component'] == name and r['definition']['kind'].endswith('_policy')
                                           for r in document['resources'])):
        affected.add('access_policies')
    return affected


def _assemble(parsed, selected, scope, decisions):
    for decision in decisions:
        if decision is not None and decision.unscoped_binding not in (None, selected):
            a._reject()
    document = v2._assemble(parsed, selected, scope, decisions[:6])
    records = {r['id']: r for rows in document['inventory'].values() for r in rows}
    active = scope['selected'] + scope['approved_dependencies']
    results = (
        nat.assess_nat(parsed, selected_scope=selected, scope=scope, decisions=decisions[6]),
        identity.assess_identity(parsed, selected_scope=selected, scope=scope, decisions=decisions[7]),
        inspection.assess_inspection(parsed, selected_scope=selected, scope=scope, decisions=decisions[8]),
    )
    document.update(version=3, source_coverage_complete=False, questions=[], requirements=[])
    for name, result, decision in zip(_NEW, results, decisions[6:]):
        questions = []
        component = dict(name=name, blocked=False, blocked_features=[], dependency_features=[],
            decisions=_bucket(name, decision, parsed.sha256), issue_ids=[], question_ids=[], requirement_ids=[], tables=[], **a._flags())
        if name == 'nat':
            component['mode'] = dict(facts=[dict(table_id=f.table_id, field_name=f.field_name, value=f.value,
                provenance=f.provenance) for f in result.mode.facts], declared_mode=result.mode.declared_mode,
                constraint=result.mode.constraint, effective_resolved=False)
            for table in result.tables:
                if table.path not in nat._PATHS | {nat._SETTINGS} or table.effective_scope not in (selected, a.n.SourceScope('unresolved')) or 'nat' not in active:
                    continue
                fields = _nat_fields(table.fields, parsed.sha256, table.table_id, table.node.opener_span)
                component['tables'].append(dict(table_id=table.table_id, kind=table.path[-1],
                    source_context=a._context(table.source_scope), effective_context=a._context(table.effective_scope),
                    scope_provenance=table.scope_provenance, span=a._span(table.node.span), fields=fields))
                for f in table.fields:
                    if f.node is None and f.name in nat._MODE:
                        questions.append(_question(parsed.sha256, name, table.table_id, 'missing_nat_mode', f.name,
                            table.node.opener_span, nat._MODE[f.name], answered=f.provenance == 'operator'))
            nat_items = {i.item_id: i for i in result.items}
            document['resources'].extend(_nat_resource(r, parsed.sha256, records[r.item_id]['span'], nat_items[r.item_id]) for r in result.resources)
        else:
            component['tables'] = [dict(_owned_common(t), fields=_owned_fields(name, t.fields, parsed.sha256)) for t in result.tables]
            document['resources'].extend(_owned_resource(name, r, parsed.sha256) for r in result.resources)
            for q in result.questions:
                field = q.field_name if name == 'identity' else q.field_code
                suffix = ''
                if name == 'identity' and q.code == 'relationship_requires_reimport':
                    suffix = q.question_id.rsplit(':', 1)[-1]
                elif name == 'inspection' and q.code not in ('missing_material_control',):
                    suffix = q.question_id.rsplit(':', 1)[-1]
                questions.append(_question(parsed.sha256, name, q.item_id, q.code, field, q.span,
                    q.choices, q.candidate_ids, q.requires_reimport, q.answered, suffix))
            document['requirements'].extend(_requirements(name, result.requirements, parsed.sha256))
            if name == 'identity':
                component['target_binding_resolved'] = False
                for r in result.resources:
                    if r.kind == 'ldap':
                        questions.append(_question(parsed.sha256, name, r.item_id, 'directory_product_attestation',
                            'directory_product', r.span, ('active_directory', 'other', 'unknown'),
                            answered=r.directory_provenance == 'OPERATOR'))
                if decision:
                    kinds = {r.item_id: r.kind for r in result.resources}
                    for answer in decision.missing_values:
                        r = records[answer.item_id]
                        questions.append(_question(parsed.sha256, name, answer.item_id, 'missing_identity_value',
                            answer.field_name, a._span_value(r['opener_span']),
                            identity._ENUMS[kinds[answer.item_id]][answer.field_name], answered=True))
            else:
                component.update(explicit_facts_complete=result.explicit_facts_complete,
                    effective_protection_resolved=False, target_equivalence_resolved=False)
        issues = _diagnostics(name, result.issues, parsed.sha256)
        component['blocked'] = any(q['blocking'] for q in issues)
        affected = _affected(name, document)
        component['blocked_features'] = [f for f in _FEATURES if f in active and f in affected and component['blocked']]
        component['issue_ids'] = [q['id'] for q in issues]
        component['question_ids'] = [q['id'] for q in questions]
        component['requirement_ids'] = [r['id'] for r in document['requirements'] if r['component'] == name]
        document['components'].append(component)
        document['issues'].extend(issues)
        document['questions'].extend(questions)
    document['blocked'] = any(c['blocked'] for c in document['components'])
    document['blocked_features'] = [f for f in _FEATURES if any(f in c['blocked_features'] for c in document['components'])]
    return document


def _v2_projection(document):
    base = {key: deepcopy(value) for key, value in document.items()
            if key not in ('source_coverage_complete', 'questions', 'requirements')}
    base['version'] = 2
    base['components'] = base['components'][:6]
    for group in ('resources', 'issues'):
        base[group] = [r for r in base[group] if r['component'] in v2._COMPONENTS]
    base['blocked'] = any(c['blocked'] for c in base['components'])
    base['blocked_features'] = [f for f in _FEATURES if any(f in c['blocked_features'] for c in base['components'])]
    return base


def _contains(parent, child):
    return (parent['byte_start'] <= child['byte_start'] < child['byte_end'] <= parent['byte_end']
            and parent['line_start'] <= child['line_start'] <= child['line_end'] <= parent['line_end'])


def _relations(document):
    source_hash = document['source_sha256']
    inventory = document['inventory']
    records = {r['id']: (group, r) for group, rows in inventory.items() for r in rows}
    _, _, paths = a._check_geometry(v2._v1_projection(_v2_projection(document)))
    active = document['scope']['selected'] + document['scope']['approved_dependencies']
    children, orders, counts = defaultdict(list), {}, defaultdict(int)
    for ref, (group, row) in records.items():
        if group not in ('comments', 'items'):
            children[row['parent_id']].append(row)
        if group == 'items' and row['role'] != 'scope_declaration':
            orders[ref] = counts[row['table_id']]
            counts[row['table_id']] += 1
    for rows in children.values():
        rows.sort(key=lambda r: r['span']['byte_start'])
    resource_index = {}
    for resource in document['resources']:
        key = (resource['component'], resource['item_id'])
        if key in resource_index:
            a._reject()
        resource_index[key] = resource
    all_ids = set()
    for group, role in (('issues', 'source_issue_v3'), ('requirements', 'source_requirement_v3')):
        for row in document[group]:
            if row['component'] not in _NEW:
                continue
            ref = records.get(row['source_id'])
            preimage = {k: v for k, v in row.items() if k != 'id'}
            if (ref is None or not _contains(ref[1]['span'], row['span']) or row['id'] in all_ids
                    or row['id'] != a._id(role, [source_hash, preimage])):
                a._reject()
            if group == 'requirements' and (row['span'] != ref[1]['span']
                    or (row['component'], row['source_id']) not in resource_index):
                a._reject()
            all_ids.add(row['id'])
    question_index = {}
    for q in document['questions']:
        owner = records.get(q['source_id'])
        if (owner is None or q['id'] in all_ids or q['id'] in question_index
                or q['id'] != _qid(source_hash, q['component'], q['source_id'], q['code'],
                                   q['field_name'], '' if q['ordinal'] is None else str(q['ordinal']))
                or not _contains(owner[1]['span'], q['span']) or q['code'] not in _QCODES[q['component']]):
            a._reject()
        question_index[q['id']] = q
        for cid in q['candidate_ids']:
            if cid not in records or records[cid][0] != 'items':
                a._reject()
    edge_count = 0
    for component in document['components'][6:]:
        name = component['name']
        issues = [q for q in document['issues'] if q['component'] == name]
        issues_by_source = defaultdict(list)
        for q in issues:
            issues_by_source[q['source_id']].append(q)
        questions = [q for q in document['questions'] if q['component'] == name]
        requirements = [r for r in document['requirements'] if r['component'] == name]
        blocked = any(q['blocking'] for q in issues)
        affected = _affected(name, document)
        if (component['blocked'] != blocked or component['issue_ids'] != [q['id'] for q in issues]
                or component['question_ids'] != [q['id'] for q in questions]
                or component['requirement_ids'] != [r['id'] for r in requirements]
                or component['blocked_features'] != [f for f in _FEATURES if f in active and f in affected and blocked]):
            a._reject()
        if name == 'inspection' and component['explicit_facts_complete'] != (not issues):
            a._reject()
        decision = _typed_decisions(name, component['decisions'], source_hash)
        if decision and decision.unscoped_binding not in (None, a._scope(document['selected_context'])):
            a._reject()
        bucket = component['decisions']
        answers_by_question = {r['answer']['question_id']: r for r in bucket['answers']
                               if r['answer']['type'] != 'unscoped_binding'} if bucket else {}
        if bucket and len(answers_by_question) != sum(r['answer']['type'] != 'unscoped_binding' for r in bucket['answers']):
            a._reject()
        for q in questions:
            if q['answered'] != (q['id'] in answers_by_question):
                a._reject()
        if bucket:
            for row in bucket['answers']:
                answer = row['answer']
                if answer['type'] == 'unscoped_binding':
                    if not any(r['source_context']['kind'] == 'unresolved' for r in component['tables']):
                        a._reject()
                    continue
                q = question_index.get(answer['question_id'])
                if (q is None or q['component'] != name or q['source_id'] != row['item_id']
                        or not q['answered'] or q['requires_reimport']):
                    a._reject()
                if 'value' in answer and answer['value'] not in q['choices']:
                    a._reject()
                if 'candidate_id' in answer and answer['candidate_id'] not in q['candidate_ids']:
                    a._reject()
        candidate_index = defaultdict(list)
        bound_context = a._context(decision.unscoped_binding) if decision and decision.unscoped_binding else None
        for item in inventory['items']:
            context = bound_context if bound_context and item['source_context']['kind'] == 'unresolved' else item['source_context']
            candidate_index[(a._canonical(context), paths[item['id']], item['key_digest'])].append(item['id'])
        tables = {}
        previous = -1
        for table in component['tables']:
            tid = table['table_id']
            ref = records.get(tid)
            if (ref is None or ref[0] != 'tables' or tid in tables or table['span'] != ref[1]['span']
                    or table['source_context'] != ref[1]['source_context'] or table['span']['byte_start'] <= previous):
                a._reject()
            expected = a._context(decision.unscoped_binding) if decision and decision.unscoped_binding and table['source_context']['kind'] == 'unresolved' else table['source_context']
            provenance = 'operator' if expected != table['source_context'] else 'unknown' if expected['kind'] == 'unresolved' else 'explicit'
            if table['effective_context'] != expected or table['scope_provenance'] != provenance:
                a._reject()
            previous = table['span']['byte_start']
            tables[tid] = table
            expected_kind = paths[tid][-1] if name == 'nat' else (
                identity._PATHS.get(paths[tid], 'unsupported_policy' if a.n._feature(paths[tid]) == 'access_policies' else 'unsupported_identity')
                if name == 'identity' else inspection._PATHS.get(paths[tid]))
            if table['kind'] != expected_kind:
                a._reject()
            _fields(name, table['fields'], table['span'], children[tid], ref[1])
        owned = [r for r in document['resources'] if r['component'] == name]
        previous = -1
        for resource in owned:
            owner, d = resource['item_id'], resource['definition']
            ref = records.get(owner)
            table = tables.get(d['table_id'])
            if (ref is None or ref[0] != 'items' or table is None or ref[1]['table_id'] != d['table_id']
                    or ref[1]['source_context'] != d['source_context'] or d['effective_context'] != table['effective_context']
                    or ref[1]['span']['byte_start'] <= previous):
                a._reject()
            previous = ref[1]['span']['byte_start']
            if d['kind'] != table['kind'] or d['order'] != orders[owner] + (0 if name == 'nat' else 1):
                a._reject()
            if name == 'nat':
                _nat_relations(d)
                _fields(name, d['fields'], ref[1]['span'], children[owner], ref[1])
                if d['declaration_complete'] and any(q['code'] not in (
                        'missing_reference', 'ambiguous_reference', 'dependency_semantics_unresolved') for q in issues_by_source[owner]):
                    a._reject()
            else:
                if d['span'] != ref[1]['span'] or d['scope_provenance'] != table['scope_provenance']:
                    a._reject()
                _fields(name, d['fields'], d['span'], children[owner], ref[1])
                _fact_relations(name, d, document['source_metadata']['version'])
                if d['declaration_complete'] and any(q['blocking'] for q in issues_by_source[owner]):
                    a._reject()
            field_spans = {(f['code'], a._canonical(f['span'])) for f in d['fields']}
            for reference in d['references']:
                _reference_shape(name, d, reference, field_spans)
                edge_count += 1 + len(reference['candidate_ids'])
                if edge_count > MAX_EDGES or not _contains(ref[1]['span'], reference['span']):
                    a._reject()
                candidates = reference['candidate_ids']
                state = reference['state']
                if name == 'nat' and reference['span'] != ref[1]['span']:
                    a._reject()
                if reference['id'] in all_ids:
                    a._reject()
                all_ids.add(reference['id'])
                if name == 'identity' and reference['role'] == 'match_structure':
                    if len(candidates) != 1:
                        a._reject()
                    child = records.get(candidates[0])
                    child_table = records.get(child[1].get('table_id')) if child else None
                    if (child is None or child_table is None or child_table[1]['parent_id'] != owner
                            or reference['span'] != child[1]['span']):
                        a._reject()
                if state not in ('unresolved', 'directory_unverified') and state != ('missing' if not candidates else 'located' if len(candidates) == 1 else 'ambiguous'):
                    a._reject()
                for cid in candidates:
                    target = records.get(cid)
                    if target is None or target[0] != 'items':
                        a._reject()
                    _reference_scope(name, d, reference, target[1], paths, resource_index)
                _candidate_relations(name, d, reference, records, candidate_index)
        _mandatory_issues(name, component, owned, issues, questions, document)
        _missing_material_relations(name, owned, issues, questions, children, records)
        _question_relations(name, component, questions, owned, records, document)
        if name == 'nat':
            _mode_relations(component, issues)
        _coverage(name, component, owned, records, paths, document, requirements)
    if document['blocked'] != any(c['blocked'] for c in document['components']):
        a._reject()
    if document['blocked_features'] != [f for f in _FEATURES if any(f in c['blocked_features'] for c in document['components'])]:
        a._reject()


def _missing_material_relations(name, owned, issues, questions, children, records):
    if name not in ('identity', 'inspection'):
        return
    code = 'missing_identity_value' if name == 'identity' else 'missing_material_control'
    by_owner, issue_counts, blocking_codes = defaultdict(list), defaultdict(int), defaultdict(set)
    expected_diagnostics = set()
    for q in questions:
        if q['code'] == code:
            by_owner[q['source_id']].append(q)
    for issue in issues:
        if issue['code'] == code:
            issue_counts[issue['source_id']] += 1
        if issue['blocking']:
            blocking_codes[issue['source_id']].add(issue['code'])
    for resource in owned:
        owner, d = resource['item_id'], resource['definition']
        required = {field for kind, field in identity._MISSING if kind == d['kind']} if name == 'identity' else (
            set(inspection._CONTROLS) if d['kind'] in ('ipv4_policy', 'ipv6_policy') else set())
        # Source statements, not removable generated fields, determine absence.
        # A config subtree has no normalizer field name. Other mutation verbs
        # retain their physical field code, since common inventory redacts it.
        statements = [row for row in children[owner] if 'verb' in row]
        present = {row['field_name'] for row in statements}
        counts = defaultdict(int)
        for row in statements:
            counts[row['field_name']] += 1
        physical = {a._canonical(f['span']): f for f in d['fields'] if f['provenance'] == 'EXPLICIT'}
        fact_codes = {f['code'] for f in d['facts']}
        for row in statements:
            field = row['field_name']
            if field not in required:
                continue
            f = physical.get(a._canonical(row['span']))
            expected_disposition = ('presence_only' if row['verb'] == 'set' else 'mutation_unresolved') if name == 'identity' else (
                'literal' if row['verb'] == 'set' and row['argument_count'] == 2 and counts[field] == 1 else 'unresolved')
            if f is None or f['code'] != field or f['disposition'] != expected_disposition:
                a._reject()
            if name == 'identity':
                if counts[field] > 1 and 'duplicate_identity_field' not in blocking_codes[owner]:
                    a._reject()
                if row['verb'] == 'set' and field not in fact_codes and not (
                        {'unsupported_identity_value', 'duplicate_identity_field'} & blocking_codes[owner]):
                    a._reject()
        opaque_mutations = {a._canonical(row['span']) for row in statements
                            if row['verb'] not in ('set', 'unset', 'append')}
        mutation_disposition = 'mutation_unresolved' if name == 'identity' else 'unresolved'
        present.update(f['code'] for f in d['fields'] if opaque_mutations and f['provenance'] == 'EXPLICIT'
                       and f['disposition'] == mutation_disposition and a._canonical(f['span']) in opaque_mutations)
        expected = required - present
        missing = by_owner[owner]
        if len(missing) != len(expected) or {q['field_name'] for q in missing} != expected:
            a._reject()
        unanswered = sum(not q['answered'] for q in missing)
        if issue_counts[owner] != unanswered:
            a._reject()
        if name == 'identity' and unanswered:
            witness = records.get(owner)
            if witness is None or witness[0] != 'items':
                a._reject()
            opener = a._canonical(witness[1]['opener_span'])
            expected_diagnostics.update((owner, opener, True, ordinal) for ordinal in range(unanswered))
    if name == 'identity':
        missing_issues = [issue for issue in issues if issue['code'] == code]
        actual_diagnostics = {(issue['source_id'], a._canonical(issue['span']), issue['blocking'], issue['occurrence'])
                              for issue in missing_issues}
        if len(actual_diagnostics) != len(missing_issues) or actual_diagnostics != expected_diagnostics:
            a._reject()


def _mandatory_issues(name, component, owned, issues, questions, document):
    by_owner = defaultdict(list)
    question_codes = defaultdict(set)
    for q in questions:
        question_codes[q['source_id']].add(q['code'])
    for issue in issues:
        by_owner[issue['source_id']].append(issue)
    issue_codes = {owner: {(q['code'], q['blocking']) for q in rows} for owner, rows in by_owner.items()}

    def require(owner, code, blocking=True):
        if (code, blocking) not in issue_codes.get(owner, set()):
            a._reject()

    if name == 'nat':
        for table in component['tables']:
            require(table['table_id'], 'unresolved_scope' if table['effective_context']['kind'] == 'unresolved'
                    else 'effective_nat_semantics_unresolved')
    for resource in owned:
        d, owner = resource['definition'], resource['item_id']
        if name == 'nat':
            for f in d['fields']:
                if f['provenance'] != 'explicit':
                    if f['provenance'] != 'unknown' or f['code'] not in nat._REQUIRED + ('protocol', 'extport', 'mappedport'):
                        a._reject()
                    require(owner, 'missing_' + f['code'].replace('-', '_'))
        if name == 'identity':
            if d['kind'] == 'ldap':
                require(owner, 'directory_product_not_verified', False)
                if 'directory_product_attestation' not in question_codes[owner]:
                    a._reject()
            if d['kind'] == 'fsso':
                require(owner, 'live_user_ip_maps_unverified', False)
            if d['kind'] in ('individual_user', 'peer', 'radius', 'external_auth', 'unsupported_identity'):
                require(owner, 'unsupported_identity_mode')
            if d['kind'] == 'unsupported_policy':
                require(owner, 'unsupported_policy_kind')
            for f in d['fields']:
                if f['disposition'] == 'omitted_unknown':
                    require(owner, 'unsupported_identity_field')
                elif f['disposition'] == 'mutation_unresolved':
                    require(owner, 'identity_field_mutation')
        elif name == 'inspection':
            if d['kind'] == 'unsupported_policy':
                require(owner, 'unsupported_policy_inspection_semantics')
                if 'unsupported_policy_inspection_semantics' not in question_codes[owner]:
                    a._reject()
            for f in d['fields']:
                code = {'unsupported_subtree': 'unsupported_nested_material',
                        'unsupported_material': 'unsupported_protection_role' if f['code'] in inspection._EXTRA_ROLES
                            or d['kind'] == 'profile-group' and f['code'] == 'profile-group' else 'unsupported_material_field',
                        'missing': 'missing_material_control'}.get(f['disposition'])
                if code and d['kind'] != 'unsupported_policy':
                    require(owner, code)
                if f['disposition'] == 'unresolved' and not ({('duplicate_field', True), ('unresolved_field_mutation', True)} & issue_codes.get(owner, set())):
                    a._reject()
                if f['disposition'] == 'literal' and f['code'] in inspection._POLICY_ENUMS and not any(fact['code'] == f['code'] for fact in d['facts']):
                    require(owner, 'invalid_literal')


def _fact_relations(name, d, source_version):
    av_leaf = name == 'inspection' and d['kind'] == 'av-profile' and source_version == '7.6.4'
    enums = identity._ENUMS.get(d['kind'], {}) if name == 'identity' else (
        inspection._POLICY_ENUMS if d['kind'] in ('ipv4_policy', 'ipv6_policy') else
        {'feature-set': ('flow', 'proxy')} if av_leaf else {})
    seen = set()
    for fact in d['facts']:
        if fact['code'] in seen or fact['code'] not in enums or fact['value'] not in enums[fact['code']]:
            a._reject()
        seen.add(fact['code'])
        if name == 'identity':
            if fact['span'] is not None or fact['provenance'] not in ('EXPLICIT', 'OPERATOR'):
                a._reject()
            if not any(f['code'] == fact['code'] and f['provenance'] == fact['provenance']
                       and f['disposition'] in ('presence_only', 'operator_missing_value') for f in d['fields']):
                a._reject()
        else:
            expected_provenance = 'EXPLICIT_FORTIOS_7_6_4_CLI' if av_leaf else 'EXPLICIT'
            if fact['span'] is None or not _contains(d['span'], fact['span']):
                a._reject()
            if fact['provenance'] not in (expected_provenance, 'OPERATOR') or av_leaf and fact['provenance'] == 'OPERATOR':
                a._reject()
            if not any(f['code'] == fact['code'] and f['span'] == fact['span']
                       and f['disposition'] == ('operator_literal' if fact['provenance'] == 'OPERATOR' else 'literal')
                       for f in d['fields']):
                a._reject()


def _question_relations(name, component, questions, owned, records, document):
    resources = {r['item_id']: r['definition'] for r in owned}
    tables = {r['table_id']: r for r in component['tables']}
    collectors, questions_by_owner = defaultdict(list), defaultdict(list)
    for r in owned:
        d = r['definition']
        if d['kind'] == 'fsso' and d['declaration_complete']:
            context = d['effective_context']
            collectors[(context['kind'], context['vdom'])].append(r['item_id'])
    for q in questions:
        questions_by_owner[q['source_id']].append(q)
    for q in questions:
        owner = q['source_id']
        code, field = q['code'], q['field_name']
        d = resources.get(owner)
        if code in ('missing_nat_mode', 'missing_identity_value'):
            if q['span'] != records[owner][1]['opener_span'] or q['ordinal'] is not None:
                a._reject()
        elif code in ('directory_product_attestation', 'missing_identity_relationship', 'missing_material_control', 'unsupported_policy_inspection_semantics'):
            if q['span'] != records[owner][1]['span']:
                a._reject()
        if name == 'nat':
            if (owner not in tables or tables[owner]['kind'] != 'settings' or field not in nat._MODE
                    or q['choices'] != list(nat._MODE[field]) or q['requires_reimport'] or q['ordinal'] is not None):
                a._reject()
        elif d is None:
            a._reject()
        elif name == 'identity':
            if code == 'directory_product_attestation':
                if (d['kind'] != 'ldap' or field != 'directory_product'
                        or q['choices'] != ['active_directory', 'other', 'unknown'] or q['requires_reimport']
                        or q['answered'] != (d['directory_provenance'] == 'OPERATOR')):
                    a._reject()
            elif code == 'missing_identity_value':
                choices = identity._ENUMS.get(d['kind'], {}).get(field)
                if (choices is None or (d['kind'], field) not in identity._MISSING
                        or q['choices'] != ([] if q['requires_reimport'] else list(choices))):
                    a._reject()
            elif code == 'missing_identity_relationship':
                context = d['effective_context']
                candidates = collectors[(context['kind'], context['vdom'])]
                if (d['kind'] != 'adgrp' or field != 'server-name' or q['candidate_ids'] != candidates
                        or q['requires_reimport'] != (not candidates) or q['choices']):
                    a._reject()
            elif not q['requires_reimport'] or q['answered'] or q['choices']:
                a._reject()
        elif code == 'missing_material_control':
            if (d['kind'] not in ('ipv4_policy', 'ipv6_policy') or field not in inspection._CONTROLS
                    or q['choices'] != ([] if q['requires_reimport'] else list(inspection._CONTROLS[field]))):
                a._reject()
        elif not q['requires_reimport'] or q['answered'] or q['choices']:
            a._reject()
        for cid in q['candidate_ids']:
            candidate = resources.get(cid)
            if candidate is None or candidate['effective_context'] != d['effective_context']:
                a._reject()
    answers = [r for r in component['decisions']['answers'] if r['answer']['type'] != 'unscoped_binding'] if component['decisions'] else []
    expected_tags = {'missing_nat_mode': ('missing_mode', 'field_name'),
        'missing_identity_value': ('missing_identity_value', 'field_name'),
        'missing_identity_relationship': ('identity_relationship', None),
        'directory_product_attestation': ('directory_attestation', None),
        'missing_material_control': ('missing_control', 'field_code')}
    by_question = {q['id']: q for q in questions}
    answers_by_owner = defaultdict(list)
    for record in answers:
        answers_by_owner[record['item_id']].append(record)
    for record in answers:
        answer = record['answer']
        q = by_question[answer['question_id']]
        expected = expected_tags.get(q['code'])
        if expected is None or answer['type'] != expected[0] or expected[1] and answer[expected[1]] != q['field_name']:
            a._reject()
    if name == 'nat':
        for owner, table in tables.items():
            virtual = sorted(f['code'] for f in table['fields'] if f['provenance'] != 'explicit')
            if virtual != sorted(q['field_name'] for q in questions_by_owner[owner]):
                a._reject()
    for owner, d in resources.items():
        if name == 'identity':
            expected_fields = sorted((r['answer'].get('field_name', 'server-name'),
                'operator_missing_relationship' if r['answer']['type'] == 'identity_relationship' else 'operator_missing_value')
                for r in answers_by_owner[owner] if r['answer']['type'] in ('missing_identity_value', 'identity_relationship'))
            actual_fields = sorted((f['code'], f['disposition']) for f in d['fields'] if f['provenance'] == 'OPERATOR')
            if actual_fields != expected_fields:
                a._reject()
        elif name == 'inspection':
            expected_fields = sorted((q['field_name'], 'operator_literal' if q['answered'] else 'missing')
                for q in questions_by_owner[owner] if q['code'] == 'missing_material_control')
            actual_fields = sorted((f['code'], f['disposition']) for f in d['fields'] if f['provenance'] in ('UNKNOWN', 'OPERATOR'))
            if actual_fields != expected_fields:
                a._reject()
        operator_facts = {(f['code'], f['value']) for f in d.get('facts', []) if f['provenance'] == 'OPERATOR'}
        expected_facts = {(r['answer'].get('field_name', r['answer'].get('field_code')), r['answer']['value'])
            for r in answers_by_owner[owner] if r['answer']['type'] in ('missing_identity_value', 'missing_control')}
        if operator_facts != expected_facts:
            a._reject()
        if name == 'identity':
            attestations = [r['answer']['value'] for r in answers_by_owner[owner] if r['answer']['type'] == 'directory_attestation']
            if (d['directory_provenance'] == 'OPERATOR') != bool(attestations) or d['directory_product'] != (attestations[0] if attestations else 'unknown'):
                a._reject()


def _mode_relations(component, issues):
    mode = component['mode']
    tables = {r['table_id']: r for r in component['tables']}
    facts = mode['facts']
    field_keys = {tid: {(f['code'], f['provenance']) for f in table['fields']} for tid, table in tables.items()}
    for fact in facts:
        table = tables.get(fact['table_id'])
        if (table is None or table['kind'] != 'settings' or fact['value'] not in nat._MODE[fact['field_name']]
                or (fact['field_name'], fact['provenance']) not in field_keys[fact['table_id']]):
            a._reject()
    values = {f['field_name']: f['value'] for f in facts}
    bad = any(q['code'] in ('mode_mutation_unresolved', 'duplicate_mode_field', 'unsupported_mode_field',
        'ambiguous_scope_semantics', 'ambiguous_source_semantics') for q in issues)
    settings = [t for t in tables.values() if t['kind'] == 'settings' and t['effective_context']['kind'] != 'unresolved']
    if len(settings) != 1:
        bad = True
    if bad:
        values = {}
    declared = None
    constraint = 'fortios_7_4_3_policy_based_implies_central' if values.get('ngfw-mode') == 'policy-based' else None
    if values.get('ngfw-mode') == 'profile-based':
        declared = {'disable': 'policy', 'enable': 'central'}.get(values.get('central-nat'))
    if mode['declared_mode'] != declared or mode['constraint'] != constraint:
        a._reject()
    if component['decisions']:
        expected = [(r['item_id'], r['answer']['field_name'], r['answer']['value'])
            for r in component['decisions']['answers'] if r['answer']['type'] == 'missing_mode']
    else:
        expected = []
    if sorted((f['table_id'], f['field_name'], f['value']) for f in facts if f['provenance'] == 'operator') != sorted(expected):
        a._reject()


def _fields(name, fields, span, children, owner):
    seen, explicit = set(), []
    allowed = {
        'nat': {'blocked'},
        'identity': {'omitted_unknown', 'omitted_sensitive', 'presence_only', 'separate_slice',
                     'nested_match_accounted', 'mutation_unresolved', 'operator_missing_value', 'operator_missing_relationship'},
        'inspection': {'unsupported_subtree', 'unsupported_material', 'unsupported_policy_material',
                       'other_slice', 'literal', 'unresolved', 'operator_literal', 'missing'},
    }[name]
    for f in fields:
        provenances = {'nat': ('explicit', 'operator', 'unknown'),
                       'identity': ('EXPLICIT', 'OPERATOR'), 'inspection': ('EXPLICIT', 'OPERATOR', 'UNKNOWN')}[name]
        if (f['id'] in seen or f['code'] not in [None] + _FIELDS[name] or f['provenance'] not in provenances
                or not _contains(span, f['span']) or f['disposition'] not in allowed):
            a._reject()
        seen.add(f['id'])
        virtual = f['provenance'] in ('OPERATOR', 'UNKNOWN', 'operator', 'unknown')
        if not virtual:
            explicit.append(f)
        elif f['span'] not in (owner['span'], owner['opener_span']):
            a._reject()
        if name == 'identity' and (f['provenance'] == 'OPERATOR') != f['disposition'].startswith('operator_'):
            a._reject()
        if name == 'inspection' and (
                (f['provenance'] == 'OPERATOR') != (f['disposition'] == 'operator_literal')
                or (f['provenance'] == 'UNKNOWN') != (f['disposition'] == 'missing')):
            a._reject()
    if [f['span'] for f in explicit] != [r['span'] for r in children]:
        a._reject()
    for f, child in zip(explicit, children):
        label = child.get('field_name')
        if label is None and len(child.get('declared_path', [])) == 1:
            label = child['declared_path'][0]
        unknown_mutation_label = 'verb' in child and child['verb'] not in ('set', 'unset', 'append')
        if f['code'] is not None and f['code'] != label and not unknown_mutation_label:
            a._reject()
        if name == 'identity' and f['disposition'] in ('omitted_unknown', 'nested_match_accounted') and f['code'] is not None:
            a._reject()


def _nat_relations(d):
    if d['declaration_complete'] and (any(f['provenance'] != 'explicit' or f['code'] not in nat._ALLOWED for f in d['fields'])
            or len({f['code'] for f in d['fields']}) != len(d['fields'])):
        a._reject()
    for key in ('external_ip', 'mapped_ip'):
        if d[key] is not None and nat._address((d[key],)) != d[key]:
            a._reject()
    if d['declaration_complete'] and (d['kind'] != 'vip' or d['external_ip'] is None or d['mapped_ip'] is None
            or d['portforward'] not in ('enable', 'disable')
            or d['portforward'] == 'enable' and any(d[k] is None for k in ('protocol', 'external_port', 'mapped_port'))):
        a._reject()


def _candidate_relations(name, d, reference, records, candidate_index):
    candidates = reference['candidate_ids']
    if not candidates or reference['role'] == 'match_structure' or reference['provenance'] == 'OPERATOR':
        return
    role = reference['role']
    if name == 'inspection':
        namespaces = (inspection._ROLES[role],)
    elif name == 'nat':
        namespaces = (('system', 'interface'),) if role == 'extintf' else (('firewall', 'vip'), ('firewall', 'vipgrp'))
    else:
        kinds = next((kinds for (kind, _), (r, kinds) in identity._ROLES.items() if kind == d['kind'] and r == role), ())
        namespaces = tuple(path for kind in kinds for path, target_kind in identity._PATHS.items() if target_kind == kind)
    digest = records[candidates[0]][1]['key_digest']
    context = a._canonical(d['effective_context'])
    expected = [cid for path in namespaces for cid in candidate_index[(context, path, digest)]]
    if candidates != expected:
        a._reject()


def _reference_shape(name, definition, reference, field_spans):
    role, state = reference['role'], reference['state']
    if name != 'nat' and role != 'match_structure':
        field = role if name == 'inspection' else ('group-name' if role == 'opaque_directory_group' else next(
            (field for (kind, field), (candidate_role, _) in identity._ROLES.items()
             if kind == definition['kind'] and candidate_role == role), None))
        if (field, a._canonical(reference['span'])) not in field_spans:
            a._reject()
    if name == 'nat':
        allowed = {'extintf'} if definition['kind'] == 'vip' else {'member'} if definition['kind'] == 'vipgrp' else set()
        if (role not in allowed or state not in ('located', 'missing', 'ambiguous')
                or reference['provenance'] != 'EXPLICIT'):
            a._reject()
    elif name == 'inspection':
        allowed = set(inspection._ROLES) if definition['kind'] in ('ipv4_policy', 'ipv6_policy') else (
            set(inspection._ROLES) - {'profile-group'} if definition['kind'] == 'profile-group' else set())
        if (role not in allowed or tuple(reference['namespace']) != inspection._ROLES[role]
                or state not in ('located', 'missing', 'ambiguous', 'unresolved') or reference['provenance'] != 'EXPLICIT'):
            a._reject()
    else:
        allowed = {r for (kind, _), (r, _) in identity._ROLES.items() if kind == definition['kind']}
        if definition['kind'] == 'group':
            allowed.add('match_structure')
        if definition['kind'] == 'group_match':
            allowed.add('opaque_directory_group')
        if role not in allowed or reference['namespace']:
            a._reject()
        if role == 'opaque_directory_group':
            if state != 'directory_unverified' or reference['candidate_ids'] or reference['provenance'] != 'EXPLICIT':
                a._reject()
        elif state not in ('located', 'missing', 'ambiguous'):
            a._reject()
        if reference['provenance'] == 'OPERATOR' and (definition['kind'] != 'adgrp' or role != 'fsso_agent' or state != 'located'):
            a._reject()
        if reference['provenance'] not in ('EXPLICIT', 'OPERATOR'):
            a._reject()


def _reference_scope(name, definition, reference, target, paths, index):
    target_path = paths[target['id']]
    context = target['source_context']
    if context['kind'] == 'unresolved':
        target_resource = index.get((name, target['id']))
        context = target_resource['definition']['effective_context'] if target_resource else definition['effective_context']
    if context != definition['effective_context']:
        a._reject()
    role = reference['role']
    if name == 'inspection':
        if role not in inspection._ROLES or tuple(reference['namespace']) != inspection._ROLES[role] or target_path != inspection._ROLES[role]:
            a._reject()
    elif name == 'nat':
        if target_path not in ((('system', 'interface'),) if role == 'extintf' else (('firewall', 'vip'), ('firewall', 'vipgrp'))):
            a._reject()
    else:
        if role == 'match_structure':
            if target_path != ('user', 'group', 'match'):
                a._reject()
        else:
            allowed = [kinds for (kind, _), (r, kinds) in identity._ROLES.items() if kind == definition['kind'] and r == role]
            if not allowed or identity._PATHS.get(target_path) not in allowed[0]:
                a._reject()


def _coverage(name, component, owned, records, paths, document, requirements):
    # Mandatory source-backed resources cannot disappear merely by updating ID lists.
    selected = document['selected_context']
    binding = component['decisions'] and next((r['answer']['context'] for r in component['decisions']['answers'] if r['answer']['type'] == 'unscoped_binding'), None)
    active = document['scope']['selected'] + document['scope']['approved_dependencies']
    actual = {r['item_id'] for r in owned}
    source_fields, statement_fields, opaque_mutations = defaultdict(set), defaultdict(set), defaultdict(set)
    for _, (group, row) in records.items():
        if group == 'statements':
            source_fields[row['parent_id']].add(row['field_name'])
            statement_fields[row['parent_id']].add(row['field_name'])
            if row['verb'] not in ('set', 'unset', 'append'):
                opaque_mutations[row['parent_id']].add(a._canonical(row['span']))
        elif group == 'tables' and len(row['declared_path']) == 1:
            source_fields[row['parent_id']].add(row['declared_path'][0])
    expected_items, expected_tables = set(), set()
    for ref, (group, item) in records.items():
        if group == 'tables':
            effective = binding if binding and item['source_context']['kind'] == 'unresolved' else item['source_context']
            relevant = effective == selected or effective['kind'] == 'unresolved'
            path = paths[ref]
            if relevant and (name == 'nat' and 'nat' in active and path in nat._PATHS | {nat._SETTINGS}
                    or name == 'identity' and (path[:1] == ('user',) or item['feature'] == 'access_policies')
                    or name == 'inspection' and 'inspection' in active and path in inspection._ROLES.values()):
                expected_tables.add(ref)
        if group != 'items' or item['role'] == 'scope_declaration':
            continue
        effective = binding if binding and item['source_context']['kind'] == 'unresolved' else item['source_context']
        relevant = effective == selected or effective['kind'] == 'unresolved'
        path = paths[ref]
        required = False
        if name == 'nat':
            required = 'nat' in active and path in nat._PATHS and effective == selected
        elif name == 'identity':
            required = relevant and (path[:1] == ('user',) or a.n._feature(path) == 'access_policies')
        elif name == 'inspection':
            intent = source_fields[ref] & (set(inspection._CONTROLS) | set(inspection._ROLES) | inspection._EXTRA_ROLES | {'inspection'})
            required = relevant and path in inspection._PATHS and ('inspection' in active or
                'access_policies' in active and inspection._PATHS[path].endswith('_policy') and bool(intent))
        if required:
            expected_items.add(ref)
    if name == 'inspection':
        for resource in owned:
            d = resource['definition']
            if d['kind'] in ('ipv4_policy', 'ipv6_policy', 'profile-group'):
                expected_items.update(cid for r in d['references'] for cid in r['candidate_ids'])
        for owner in expected_items:
            item = records.get(owner)
            if item is None:
                a._reject()
            expected_tables.add(item[1]['table_id'])
        def context_key(row):
            context = binding if binding and row['source_context']['kind'] == 'unresolved' else row['source_context']
            return a._canonical(context)

        # Namespace observation does not require a candidate edit. Empty/repeated
        # referenced tables still have source-presence accounting; unrelated
        # namespaces remain excluded. Config nodes are not statement references.
        observed_keys = {(tuple(paths[tid]), context_key(records[tid][1])) for tid in expected_tables}
        for resource in owned:
            owner, d = resource['item_id'], resource['definition']
            roles = set(inspection._ROLES) if d['kind'] in ('ipv4_policy', 'ipv6_policy') else (
                set(inspection._ROLES) - {'profile-group'} if d['kind'] == 'profile-group' else set())
            names = statement_fields[owner] | {f['code'] for f in d['fields']
                if opaque_mutations[owner] and f['provenance'] == 'EXPLICIT'
                and a._canonical(f['span']) in opaque_mutations[owner]}
            observed_keys.update((inspection._ROLES[role], a._canonical(d['effective_context'])) for role in names & roles)
        expected_tables.update(tid for tid, (group, row) in records.items() if group == 'tables'
            and (tuple(paths[tid]), context_key(row)) in observed_keys)
    if actual != expected_items or {t['table_id'] for t in component['tables']} != expected_tables:
        a._reject()
    expected_requirements = []
    for resource in owned:
        d, owner = resource['definition'], resource['item_id']
        if name == 'identity':
            names = source_fields[owner]
            roles = {field for (kind, field) in identity._ROLES if kind == d['kind']}
            identities = roles | identity._UNSUPPORTED_POLICY | {'groups', 'users', 'fsso-groups', 'fsso-agent-for-ntlm'}
            if d['kind'].endswith('_policy') and names & identities:
                expected_requirements.extend((owner, 'identity', code) for code in identity._REQUIREMENTS)
        elif name == 'inspection':
            families = {inspection._FAMILY[r['role']] for r in d['references']}
            if d['kind'] in inspection._FAMILY:
                families.add(inspection._FAMILY[d['kind']])
            if d['kind'].endswith('_policy'):
                families.add('inspection')
            # Unsupported policy operands are not references. Finite field labels
            # in the unchanged inventory still prove family-presence accounting.
            if d['kind'] == 'unsupported_policy':
                families.update(inspection._FAMILY[field] for field in source_fields[owner]
                                if field in inspection._ROLES)
            for family in sorted(families):
                codes = inspection._COMMON_REQUIREMENTS
                if family in ('file_malware', 'intrusion', 'application', 'url_dns'):
                    codes += (family + '_actions_order_failure',)
                elif family == 'tls':
                    codes += ('tls_architecture_privacy_trust_failure_exclusions',)
                expected_requirements.extend((owner, family, code) for code in codes)
    if [(r['source_id'], r['family'], r['code']) for r in requirements] != expected_requirements:
        a._reject()


def _inputs_bytes_v3(document, expected_hash=None):
    from . import analysis_protocol as p
    _bounded(document)
    schema = deepcopy(p._INPUTS_V2)
    schema['properties']['version']['const'] = 3
    schema['$defs'] = _d
    schema['properties']['component_decisions'] = _object({
        name: {'anyOf': [_ref('decisions' if name in v2._COMPONENTS else name + '_decisions'), {'type': 'null'}]}
        for name in _COMPONENTS})
    a.core._Validator(schema).validate(document)
    a.core.validate_document('scope', document['scope'])
    source_hash = document['source_sha256']
    if expected_hash is not None and source_hash != expected_hash:
        a._reject()
    for name in _COMPONENTS:
        bucket = document['component_decisions'][name]
        typed = _typed_decisions(name, bucket, source_hash)
        if _bucket(name, typed, source_hash) != bucket:
            a._reject()
    return a._canonical(document)


def _limits(document):
    inventory = document['inventory']
    if sum(map(len, inventory.values())) > a.MAX_SOURCE_RECORDS or len(inventory['items']) > a.MAX_INVENTORY_ITEMS:
        a._reject()
    for name in _NEW:
        resources = [r for r in document['resources'] if r['component'] == name]
        component = document['components'][_COMPONENTS.index(name)]
        issues = sum(r['component'] == name for r in document['issues'])
        questions = sum(q['component'] == name for q in document['questions'])
        requirements = sum(r['component'] == name for r in document['requirements'])
        if len(resources) > 100000 or (max(issues, questions) if name == 'nat' else issues + questions) > 100000:
            a._reject()
        if requirements > (1000000 if name == 'identity' else 100000):
            a._reject()
        fields = sum(len(t['fields']) for t in component['tables']) + sum(len(r['definition']['fields']) for r in resources)
        edges = sum(1 + len(ref['candidate_ids']) for r in resources for ref in r['definition']['references'])
        question_edges = sum(len(q['candidate_ids']) for q in document['questions'] if q['component'] == name)
        if fields > (1100000 if name == 'nat' else 1000000) or edges > 500000 or question_edges > 500000:
            a._reject()
        if name == 'inspection' and (sum(len(r['definition']['facts']) for r in resources) > 100000
                or issues + questions + requirements > 100000):
            a._reject()


def _validated_bytes(document, expected_source_sha256=None, original_source=None):
    _bounded(document)
    _VALIDATOR.validate(document)
    _limits(document)
    if [c['name'] for c in document['components']] != list(_COMPONENTS):
        a._reject()
    v2._validated_bytes(_v2_projection(document), expected_source_sha256)
    _relations(document)
    encoded = a._canonical(document)
    if original_source is not None:
        parsed = a._verified_original(original_source)
        if parsed.sha256 != document['source_sha256']:
            a._reject()
        decisions = tuple(_typed_decisions(c['name'], c['decisions'], parsed.sha256) for c in document['components'])
        expected = _assemble(parsed, a._scope(document['selected_context']), document['scope'], decisions)
        if a._canonical(expected) != encoded:
            a._reject()
    return encoded


def build_assessment_v3(parsed, *, selected_scope, scope, address_decisions=None, ipv6_decisions=None,
                        service_decisions=None, schedule_decisions=None, networking_decisions=None,
                        policy_decisions=None, nat_decisions=None, identity_decisions=None, inspection_decisions=None):
    """Reparse owned original bytes; run all nine frozen assessors with one scope."""
    def build():
        verified = a._verified_original(parsed)
        body = _assemble(verified, selected_scope, scope, (address_decisions, ipv6_decisions,
            service_decisions, schedule_decisions, networking_decisions, policy_decisions,
            nat_decisions, identity_decisions, inspection_decisions))
        _validated_bytes(body)
        return body
    return _guard(build)


def load_assessment_v3(raw_json, *, expected_source_sha256=None, original_source=None):
    """Internal consistency only without owned original; never authenticity/approval."""
    def load():
        body = json.loads(a._json_bytes(raw_json).decode('utf-8'), object_pairs_hook=a.core._unique,
                          parse_constant=a.core._reject)
        _validated_bytes(body, expected_source_sha256, original_source)
        return body
    return _guard(load)


def validate_assessment_v3(document, *, expected_source_sha256=None, original_source=None):
    _guard(lambda: _validated_bytes(document, expected_source_sha256, original_source))


def canonical_assessment_v3_bytes(document):
    return _guard(lambda: _validated_bytes(document))


def assessment_v3_digest(document):
    return hashlib.sha256(canonical_assessment_v3_bytes(document)).hexdigest()
