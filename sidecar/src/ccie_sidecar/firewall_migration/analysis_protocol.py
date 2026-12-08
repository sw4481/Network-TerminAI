"""FWA1 private one-shot analysis frames, not execution protocol v1."""
from copy import deepcopy
import hashlib
import json
import struct

from . import assessment as a, models as core

HEADER_BYTES = 13
MAX_CONTROL_BYTES = 65536
MAX_SOURCE_BYTES = 268435412
MAX_INPUTS_BYTES = 134217728
MAX_OUTPUT_BYTES = 134217728
MAX_WORKER_CONTROL_FRAMES = 3
MAX_WORKER_CONTROL_BYTES = MAX_WORKER_CONTROL_FRAMES * (HEADER_BYTES + MAX_CONTROL_BYTES)
_COMMON = ('version', 'project_id', 'snapshot_id', 'job_id', 'process_token', 'attempt', 'generation')
_COMPONENTS = a._COMPONENTS
_ERROR_CODES = ('invalid_protocol', 'source_hash_mismatch', 'inputs_hash_mismatch',
                'invalid_source', 'invalid_analysis_inputs', 'analysis_failed', 'output_limit')


def _object(properties):
    return dict(type='object', additionalProperties=False, required=list(properties), properties=properties)


def _reference(cap):
    return _object(dict(artifact_id=core._SCHEMA['$defs']['id'], sha256=core._SCHEMA['$defs']['sha256'],
                        byte_length=dict(type='integer', minimum=0, maximum=cap)))


_SOURCE_REF = _reference(MAX_SOURCE_BYTES)
_INPUT_REF = _reference(MAX_INPUTS_BYTES)
_SLOT = _object(dict(artifact_id=core._SCHEMA['$defs']['id'], format={'enum': ['source_inventory', 'source_assessment']}))
_HELLO = _object(dict(purpose={'enum': ['discover', 'analyze']}, source=_SOURCE_REF,
                     analysis_inputs={'anyOf': [_INPUT_REF, {'type': 'null'}]}, output_slot=_SLOT))
_OUTPUT = _object(dict(artifact_id=core._SCHEMA['$defs']['id'], format={'enum': ['source_inventory', 'source_assessment']},
    byte_length=dict(type='integer', minimum=1, maximum=MAX_OUTPUT_BYTES), sha256=core._SCHEMA['$defs']['sha256']))
_CONTROL = _object(dict(version={'type': 'integer', 'const': 1}, kind={'enum': ['hello', 'ready', 'output', 'completed', 'error']},
    project_id=core._SCHEMA['$defs']['id'], snapshot_id=core._SCHEMA['$defs']['id'], job_id=core._SCHEMA['$defs']['id'],
    process_token=core._SCHEMA['$defs']['id'], attempt=dict(type='integer', minimum=1, maximum=2147483647),
    generation=dict(type='integer', minimum=1, maximum=2147483647), sequence=dict(type='integer', minimum=0, maximum=2),
    payload={'type': 'object'}))
_CONTROL['oneOf'] = [
    {'properties': {'kind': {'const': 'hello'}, 'sequence': {'const': 0}, 'payload': _HELLO}},
    {'properties': {'kind': {'const': 'ready'}, 'sequence': {'const': 0}, 'payload': _object({})}},
    {'properties': {'kind': {'const': 'output'}, 'sequence': {'const': 1}, 'payload': _OUTPUT}},
    {'properties': {'kind': {'const': 'completed'}, 'sequence': {'const': 2}, 'payload': _object({'result_sha256': core._SCHEMA['$defs']['sha256']})}},
    {'properties': {'kind': {'const': 'error'}, 'sequence': {'const': 1}, 'payload': _object({'code': {'enum': list(_ERROR_CODES)}})}},
]
_INPUTS = _object(dict(version={'type': 'integer', 'const': 1}, kind={'const': 'analysis_inputs'},
    source_sha256={'$ref': '#/$defs/id'}, selected_context={'$ref': '#/$defs/selected_context'}, scope={'$ref': '#/$defs/scope'},
    component_decisions=_object({name: {'anyOf': [{'$ref': '#/$defs/decisions'}, {'type': 'null'}]} for name in _COMPONENTS})))
_INPUTS['$defs'] = a._SCHEMA['$defs']  # Fixed read-only composition; no registry or user schema.
_INPUTS_V2 = deepcopy(_INPUTS)
_INPUTS_V2['properties']['version']['const'] = 2
_INPUTS_V2['properties']['component_decisions'] = _object({
    name: {'anyOf': [{'$ref': '#/$defs/decisions'}, {'type': 'null'}]}
    for name in (*_COMPONENTS, 'networking', 'policies')})


def _binding_decisions(name, bucket, source_hash):
    # These two components accept only a source-bound unscoped binding.
    from .networking import NetworkDecisions
    from .policies import PolicyDecisions
    if bucket is None:
        return None
    if bucket['source_sha256'] != source_hash or len(bucket['answers']) > 1:
        raise ProtocolError('invalid_analysis_inputs')
    binding = None
    for record in bucket['answers']:
        if record['item_id'] is not None or record['answer']['type'] != 'unscoped_binding':
            raise ProtocolError('invalid_analysis_inputs')
        binding = a._scope(record['answer']['context'])
    return (NetworkDecisions if name == 'networking' else PolicyDecisions)(source_hash, binding)

_CONTEXT = _object(dict(id={'$ref': '#/$defs/id'}, kind={'enum': ['global', 'vdom']},
    display_label={'anyOf': [{'$ref': '#/$defs/text'}, {'type': 'null'}]},
    key_sha256={'anyOf': [{'$ref': '#/$defs/id'}, {'type': 'null'}]}, span={'$ref': '#/$defs/span'}))
_TABLE = _object(dict(table_id={'$ref': '#/$defs/id'}, scope_kind={'enum': ['global', 'vdom', 'unresolved']},
    context_id={'anyOf': [{'$ref': '#/$defs/id'}, {'type': 'null'}]},
    feature={'anyOf': [{'$ref': '#/$defs/feature'}, {'type': 'null'}]},
    table_class={'enum': ['scope_wrapper', 'ipv4_address', 'ipv4_group', 'ipv6_address', 'ipv6_group',
                          'service_custom', 'service_group', 'schedule_recurring', 'schedule_onetime', 'schedule_group', 'other']},
    entry_count=dict(type='integer', minimum=0, maximum=2000000), statement_count=dict(type='integer', minimum=0, maximum=2000000),
    span={'$ref': '#/$defs/span'}))
_COUNT = _object(dict(feature={'$ref': '#/$defs/feature'}, table_count=dict(type='integer', minimum=0, maximum=2000000),
                      entry_count=dict(type='integer', minimum=0, maximum=100000)))
_DISCOVERY = _object(dict(version={'type': 'integer', 'const': 1}, kind={'const': 'source_discovery'},
    source_sha256={'$ref': '#/$defs/id'}, source_byte_length=dict(type='integer', minimum=0, maximum=MAX_SOURCE_BYTES),
    declared_version={'anyOf': [dict(type='string', maxLength=4194304), {'type': 'null'}]},
    declared_build={'anyOf': [dict(type='string', maxLength=4194304), {'type': 'null'}]}, completeness={'const': 'unknown'},
    contexts=dict(type='array', maxItems=100000, items=_CONTEXT),
    tables=dict(type='array', maxItems=2000000, items=_TABLE),
    feature_counts=dict(type='array', minItems=8, maxItems=8, items=_COUNT),
    safe_issues=dict(type='array', maxItems=5, uniqueItems=True, items={'enum': ['source_completeness_unknown', 'source_version_unknown',
                    'source_scope_unresolved', 'source_semantics_unassessed', 'duplicate_context_label']}),
    assessment_only={'type': 'boolean', 'const': True}, execution_admitted={'type': 'boolean', 'const': False},
    effective_resolved={'type': 'boolean', 'const': False}, absolute_resolved={'type': 'boolean', 'const': False}))
_DISCOVERY['$defs'] = a._SCHEMA['$defs']


class ProtocolError(ValueError):
    """Owned code only. No source, codec or validator excerpt."""

    def __init__(self, code='invalid_protocol'):
        self.code = code if code in _ERROR_CODES else 'invalid_protocol'
        super().__init__('Invalid analysis protocol.')


def _guard(action, code='invalid_protocol'):
    try:
        return action()
    except (ValueError, TypeError, UnicodeError, RecursionError, LookupError, core.ValidationError):
        pass
    raise ProtocolError(code)


def _raw_json(raw, cap):
    # Only fixed role constants call this private helper; no external max/schema.
    if type(raw) not in (str, bytes) or len(raw) > cap:
        raise ProtocolError()
    if type(raw) is bytes:
        return raw
    size = 0
    for char in raw:
        value = ord(char)
        if 0xD800 <= value <= 0xDFFF:
            raise ProtocolError()
        size += 1 if value < 128 else 2 if value < 2048 else 3 if value < 65536 else 4
        if size > cap:
            raise ProtocolError()
    return raw.encode('utf-8')


def _loads(raw, cap):
    return json.loads(_raw_json(raw, cap).decode('utf-8'), object_pairs_hook=core._unique, parse_constant=core._reject)


def _control_bytes(document):
    encoded = core._canonical_bytes(document, MAX_CONTROL_BYTES)
    core._Validator(_CONTROL).validate(document)
    if document['kind'] == 'hello':
        payload = document['payload']
        if ((payload['purpose'] == 'discover') != (payload['analysis_inputs'] is None)
                or payload['output_slot']['format'] != ('source_inventory' if payload['purpose'] == 'discover' else 'source_assessment')):
            raise ProtocolError()
        inputs = payload['analysis_inputs']
        if payload['output_slot']['artifact_id'] in (payload['source']['artifact_id'], inputs['artifact_id'] if inputs else None):
            raise ProtocolError()
    return encoded


def canonical_control(document):
    return _guard(lambda: _control_bytes(document))


def load_control(raw, expected_kind=None):
    def load():
        document = _loads(raw, MAX_CONTROL_BYTES)
        _control_bytes(document)
        if expected_kind is not None and document['kind'] != expected_kind:
            raise ProtocolError()
        return document
    return _guard(load)


def make_record(hello, kind, payload):
    if kind not in ('ready', 'output', 'completed', 'error'):
        raise ProtocolError()
    record = {key: hello[key] for key in _COMMON}
    record.update(kind=kind, sequence={'ready': 0, 'output': 1, 'completed': 2, 'error': 1}[kind], payload=payload)
    canonical_control(record)
    return record


def encode_frame(kind, body):
    if type(body) is not bytes or kind not in ('J', 'B') or len(body) > (MAX_CONTROL_BYTES if kind == 'J' else MAX_SOURCE_BYTES):
        raise ProtocolError()
    return b'FWA1' + kind.encode('ascii') + struct.pack('>Q', len(body)) + body


def _write_all(stream, data):
    view = memoryview(data)
    offset = 0
    while offset < len(view):
        count = stream.write(view[offset:offset + 65536])
        if type(count) is not int or not 0 < count <= min(65536, len(view) - offset):
            raise ProtocolError()
        offset += count


def write_frame(stream, kind, body):
    if type(body) is not bytes or kind not in ('J', 'B') or len(body) > (MAX_CONTROL_BYTES if kind == 'J' else MAX_SOURCE_BYTES):
        raise ProtocolError()
    _write_all(stream, b'FWA1' + kind.encode('ascii') + struct.pack('>Q', len(body)))
    _write_all(stream, body)
    stream.flush()


def _read_exact(stream, size):
    result = bytearray()
    while len(result) < size:
        requested = min(65536, size - len(result))
        chunk = stream.read(requested)
        if type(chunk) is not bytes or not 0 < len(chunk) <= requested:
            raise ProtocolError()
        result.extend(chunk)
    return bytes(result)


def _header(stream):
    header = _read_exact(stream, HEADER_BYTES)
    if header[:4] != b'FWA1' or header[4:5] not in (b'J', b'B'):
        raise ProtocolError()
    return chr(header[4]), struct.unpack('>Q', header[5:])[0]


def read_control(stream, expected_kind=None):
    kind, length = _header(stream)
    if kind != 'J' or length > MAX_CONTROL_BYTES:
        raise ProtocolError()
    return load_control(_read_exact(stream, length), expected_kind)


def read_hello(stream):
    return read_control(stream, 'hello')


def _read_blob(stream, descriptor, cap, mismatch):
    _guard(lambda: core._Validator(_reference(cap)).validate(descriptor))
    kind, length = _header(stream)
    if kind != 'B' or length > cap or length != descriptor['byte_length']:
        raise ProtocolError()
    body = _read_exact(stream, length)
    if hashlib.sha256(body).hexdigest() != descriptor['sha256']:
        raise ProtocolError(mismatch)
    return body


def read_source(stream, descriptor):
    return _read_blob(stream, descriptor, MAX_SOURCE_BYTES, 'source_hash_mismatch')


def read_analysis_inputs(stream, descriptor):
    return _read_blob(stream, descriptor, MAX_INPUTS_BYTES, 'inputs_hash_mismatch')


def require_eof(stream):
    if stream.read(1) != b'':
        raise ProtocolError()


def _inputs_bytes(document, expected_hash=None):
    if type(document) is dict and type(document.get('version')) is int and document['version'] == 3:
        from .assessment_v3 import _inputs_bytes_v3
        return _inputs_bytes_v3(document, expected_hash)
    encoded = core._canonical_bytes(document, MAX_INPUTS_BYTES)
    if type(document) is not dict:
        raise ProtocolError('invalid_analysis_inputs')
    version = document.get('version')
    if type(version) is not int or version not in (1, 2):
        raise ProtocolError('invalid_analysis_inputs')
    core._Validator(_INPUTS if version == 1 else _INPUTS_V2).validate(document)
    core.validate_document('scope', document['scope'])
    if expected_hash is not None and document['source_sha256'] != expected_hash:
        raise ProtocolError('invalid_analysis_inputs')
    seen = set()
    for name in (_COMPONENTS if version == 1 else (*_COMPONENTS, 'networking', 'policies')):
        bucket = document['component_decisions'][name]
        decoder = a._typed_decisions if name in _COMPONENTS else _binding_decisions
        decoder(name, bucket, document['source_sha256'])
        if bucket is None:
            continue
        if len(bucket['answers']) > (100001 if name in _COMPONENTS[:2] else 100000):
            raise ProtocolError('invalid_analysis_inputs')
        for record in bucket['answers']:
            expected = a._id('source_answer', [document['source_sha256'], name,
                                              {'item_id': record['item_id'], 'answer': record['answer']}])
            if record['id'] != expected or record['id'] in seen:
                raise ProtocolError('invalid_analysis_inputs')
            seen.add(record['id'])
    return encoded


def canonical_analysis_inputs(document):
    return _guard(lambda: _inputs_bytes(document), 'invalid_analysis_inputs')


def load_analysis_inputs(raw, *, expected_source_sha256):
    def load():
        core._Validator(core._SCHEMA['$defs']['sha256']).validate(expected_source_sha256)
        document = _loads(raw, MAX_INPUTS_BYTES)
        _inputs_bytes(document, expected_source_sha256)
        return document
    return _guard(load, 'invalid_analysis_inputs')


def _discovery_bytes(document):
    encoded = core._canonical_bytes(document, MAX_OUTPUT_BYTES)
    core._Validator(_DISCOVERY).validate(document)
    contexts = {}
    for context in document['contexts']:
        if context['id'] in contexts:
            raise ProtocolError()
        if context['kind'] == 'vdom':
            if context['display_label'] is None or hashlib.sha256(context['display_label'].encode('utf-8')).hexdigest() != context['key_sha256']:
                raise ProtocolError()
        elif context['display_label'] is not None or context['key_sha256'] is not None:
            raise ProtocolError()
        contexts[context['id']] = context
    table_ids = set()
    for table in document['tables']:
        if table['table_id'] in table_ids:
            raise ProtocolError()
        table_ids.add(table['table_id'])
        context = contexts.get(table['context_id'])
        if table['scope_kind'] == 'unresolved':
            if table['context_id'] is not None:
                raise ProtocolError()
        elif context is None or table['scope_kind'] != context['kind']:
            raise ProtocolError()
    features = core._SCHEMA['$defs']['feature']['enum']
    if [count['feature'] for count in document['feature_counts']] != features:
        raise ProtocolError()
    for fact in document['contexts'] + document['tables']:
        span = fact['span']
        if (not 0 <= span['byte_start'] < span['byte_end'] <= document['source_byte_length']
                or not 1 <= span['line_start'] <= span['line_end'] <= document['source_byte_length'] + 1):
            raise ProtocolError()
    return encoded


def canonical_discovery(document):
    return _guard(lambda: _discovery_bytes(document), 'analysis_failed')


def load_discovery(raw):
    def load():
        document = _loads(raw, MAX_OUTPUT_BYTES)
        _discovery_bytes(document)
        return document
    return _guard(load)
