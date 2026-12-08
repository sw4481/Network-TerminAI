"""Private one-shot FWR1 review worker; no authority or persistent state."""
import hashlib
import json
import re
import struct
import sys

MAX_CONTROL = 65536
MAX_BLOB = 16 * 1024 * 1024
MAX_ASSESSMENT = 128 * 1024 * 1024
MAX_PREVIEW = 2 * 1024 * 1024


class WorkerError(ValueError):
    def __init__(self, code='invalid_request'):
        self.code = code
        super().__init__(code)


def _keys(value, keys):
    if type(value) is not dict or value.keys() != set(keys):
        raise WorkerError()


def _pairs(pairs):
    value = {}
    for key, child in pairs:
        if key in value:
            raise WorkerError()
        value[key] = child
    return value


def _loads(raw):
    return json.loads(raw.decode('utf-8'), object_pairs_hook=_pairs,
                      parse_constant=lambda _: (_ for _ in ()).throw(WorkerError()))


def _json(value):
    return json.dumps(value, ensure_ascii=True, separators=(',', ':'), allow_nan=False).encode('ascii')


def _exact(stream, length):
    chunks = bytearray()
    while len(chunks) < length:
        part = stream.read(length - len(chunks))
        if not part:
            raise WorkerError()
        chunks.extend(part)
    return bytes(chunks)


def read_frame(stream, kind, cap, length=None):
    header = _exact(stream, 13)
    size = struct.unpack('>Q', header[5:])[0]
    if header[:4] != b'FWR1' or header[4:5] != kind or size > cap or (length is not None and size != length):
        raise WorkerError()
    return _exact(stream, size)


def write_frame(stream, kind, raw):
    stream.write(b'FWR1' + kind + struct.pack('>Q', len(raw)) + raw)
    stream.flush()


def roles(operation, args):
    if operation == 'prepare_initial_inputs':
        _keys(args, ('context', 'selected', 'bindUnwrapped'))
        return (('source', MAX_BLOB),)
    if operation == 'project_review':
        _keys(args, ('kind',))
        if args['kind'] == 'discovery':
            return (('source', MAX_BLOB), ('discovery', MAX_BLOB))
        if args['kind'] == 'assessment':
            return (('assessment', MAX_ASSESSMENT), ('analysis_inputs', MAX_BLOB))
    if operation == 'encode_candidate':
        _keys(args, ())
        return (('source', MAX_BLOB), ('assessment', MAX_ASSESSMENT),
                ('analysis_inputs', MAX_BLOB), ('proposals', 1024 * 1024))
    if operation == 'source_rows':
        from .source_rows import KEYS
        _keys(args, ('binding', 'category', 'offset', 'limit', 'query'))
        binding = args['binding']
        _keys(binding, ('sourceSha256', 'contextKey', 'assessmentDigest'))
        if (any(type(v) is not str or not re.fullmatch('[0-9a-f]{64}', v) for v in binding.values())
                or args['category'] not in KEYS or type(args['offset']) is not int
                or not 0 <= args['offset'] <= 1_000_000 or type(args['limit']) is not int
                or not 1 <= args['limit'] <= 25 or type(args['query']) is not str
                or len(args['query']) > 160):
            raise WorkerError()
        return (('source', MAX_BLOB), ('analysis_inputs', MAX_BLOB))
    raise WorkerError()


def _parsed(raw):
    from .fortios import parse_config
    parsed = parse_config(raw)
    todo = list(parsed.nodes)
    count = 0
    while todo:
        node = todo.pop()
        count += 1
        if count > 250000:
            raise WorkerError('preview_unavailable')
        todo.extend(node.children)
    return parsed


def _execute(operation, args, blobs):
    from . import assessment_v3 as v3, analysis_protocol as protocol
    from . import review_projection as projection
    if operation == 'prepare_initial_inputs':
        from .analysis_worker import _discovery
        parsed = _parsed(blobs[0])
        context, selected, bind = args['context'], args['selected'], args['bindUnwrapped']
        _keys(context, ('kind', 'vdom'))
        if (context['kind'] not in ('global', 'vdom') or
                (context['kind'] == 'global' and context['vdom'] is not None) or
                (context['kind'] == 'vdom' and (type(context['vdom']) is not str or not context['vdom'])) or
                type(bind) is not bool or type(selected) is not list or
                selected != [f for f in v3._FEATURES if f in selected]):
            raise WorkerError()
        discovery = _discovery(parsed)
        contexts = discovery['contexts']
        bind = bind and 'source_scope_unresolved' in discovery['safe_issues']
        exists = any(c['kind'] == context['kind'] and c['display_label'] == context['vdom'] for c in contexts)
        # Fully unwrapped sources require the operator's explicit binding. Never
        # manufacture root, infer a VDOM from a filename or treat a header as scope.
        if not exists and not (bind and not contexts):
            raise WorkerError()
        scope = v3.a._scope(context)
        factories = (v3.a.n.SourceDecisions, v3.a.n.SourceDecisions, v3.a.svc.ServiceDecisions,
                     v3.a.cal.ScheduleDecisions, v3.v2.net.NetworkDecisions, v3.v2.pol.PolicyDecisions,
                     v3.nat.NatDecisions, v3.identity.IdentityDecisions, v3.inspection.InspectionDecisions)
        feature_scope = dict(version=1, kind='scope', selected=selected, approved_dependencies=[],
                             excluded=[f for f in v3._FEATURES if f not in selected])
        typed = {name: cls(parsed.sha256, unscoped_binding=scope) if bind else None
                 for name, cls in zip(v3._COMPONENTS, factories)}
        if bind:
            # The frozen v3 consumer rejects no-op bindings on its last three
            # components. Reuse its actual table projection, not copied feature /
            # path ownership rules; no source rewrite or validation relaxation.
            observed = v3._assemble(parsed, scope, feature_scope, tuple(typed.values()))
            for component in observed['components'][6:]:
                if not any(table['source_context']['kind'] == 'unresolved' for table in component['tables']):
                    typed[component['name']] = None
        decisions = {name: v3._bucket(name, value, parsed.sha256) for name, value in typed.items()}
        return protocol.canonical_analysis_inputs(dict(version=3, kind='analysis_inputs',
            source_sha256=parsed.sha256, selected_context=context,
            scope=feature_scope, component_decisions=decisions))
    if operation == 'project_review' and args['kind'] == 'discovery':
        from .analysis_worker import _discovery
        parsed = _parsed(blobs[0])
        actual = _discovery(parsed)
        if protocol._discovery_bytes(_loads(blobs[1])) != protocol._discovery_bytes(actual):
            raise WorkerError()
        metadata = dict(version=parsed.version, build=parsed.build, completeness='unknown')
        # Observed compact token only, not version normalization or scope inference.
        match = re.search(rb'(?m)^#config-version=[^\r\n]{0,128}?-([0-9]+\.[0-9]+)-FW-build([0-9]+)(?:-|\r?$)', blobs[0][:4096])
        if match:
            metadata['compactVersionToken'] = match[1].decode('ascii')
            if metadata['build'] is None:
                metadata['build'] = match[2].decode('ascii')
        return _json(dict(kind='discovery', contexts=[dict(kind=c['kind'], **(
            {'vdom': c['display_label']} if c['kind'] == 'vdom' else {})) for c in actual['contexts']],
            requiresContextBinding='source_scope_unresolved' in actual['safe_issues'], sourceMetadata=metadata))
    if operation == 'project_review':
        return _json(projection.render_compact_projection_with_requirements(*(_loads(b) for b in blobs)))
    if operation == 'source_rows':
        from .source_rows import project
        return _json(project(_parsed(blobs[0]), blobs[1], **args))
    from .question_candidate import encode_candidate
    _parsed(blobs[0])
    return encode_candidate(blobs[0], *(_loads(b) for b in blobs[1:])).analysis_inputs_bytes


def execute(operation, args, blobs):
    try:
        expected = roles(operation, args)
        if type(blobs) is not list or len(blobs) != len(expected) or any(
                type(b) is not bytes or len(b) > cap for b, (_, cap) in zip(blobs, expected)):
            raise WorkerError()
        result = _execute(operation, args, blobs)
        cap = MAX_PREVIEW if operation in ('project_review', 'source_rows') else MAX_BLOB
        if len(result) > cap:
            raise WorkerError('preview_unavailable')
        return result
    except WorkerError:
        raise
    except Exception:
        # No source-derived exception context crosses this public boundary.
        code = 'preview_unavailable' if operation in ('project_review', 'source_rows') else 'operation_unavailable'
    raise WorkerError(code)


def serve(input_stream, output_stream):
    identity = None
    try:
        request = _loads(read_frame(input_stream, b'J', MAX_CONTROL))
        _keys(request, ('version', 'operation', 'requestId', 'args', 'blobRefs'))
        if (type(request['version']) is not int or request['version'] != 1 or
                type(request['requestId']) is not str or not re.fullmatch('[0-9a-f]{32}', request['requestId'])):
            raise WorkerError()
        expected = roles(request['operation'], request['args'])
        identity = {k: request[k] for k in ('version', 'operation', 'requestId')}
        refs = request['blobRefs']
        if type(refs) is not list or len(refs) != len(expected):
            raise WorkerError()
        for ref, (role, cap) in zip(refs, expected):
            _keys(ref, ('role', 'byteLength', 'sha256'))
            if (ref['role'] != role or type(ref['byteLength']) is not int or not 0 <= ref['byteLength'] <= cap or
                    type(ref['sha256']) is not str or not re.fullmatch('[0-9a-f]{64}', ref['sha256'])):
                raise WorkerError()
        write_frame(output_stream, b'J', _json(dict(identity, ready=True)))
        blobs = []
        for ref, (_, cap) in zip(refs, expected):
            raw = read_frame(input_stream, b'B', cap, ref['byteLength'])
            if hashlib.sha256(raw).hexdigest() != ref['sha256']:
                raise WorkerError()
            blobs.append(raw)
        if input_stream.read(1) != b'':
            raise WorkerError()
        result = execute(request['operation'], request['args'], blobs)
        write_frame(output_stream, b'J', _json(dict(identity, output=dict(
            byteLength=len(result), sha256=hashlib.sha256(result).hexdigest()))))
        write_frame(output_stream, b'B', result)
        return 0
    except Exception as exc:
        if identity is not None:
            code = exc.code if type(exc) is WorkerError else 'operation_unavailable'
            try:
                write_frame(output_stream, b'J', _json(dict(identity, error=code)))
            except Exception:
                pass
        return 2


def main():
    if len(sys.argv) != 1:
        return 2
    return serve(sys.stdin.buffer, sys.stdout.buffer)


if __name__ == '__main__':
    sys.exit(main())
