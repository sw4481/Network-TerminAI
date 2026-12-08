"""Private one-shot analysis child. Only framed private pipes carry data."""
import hashlib
import os
import sys

try:
    from . import analysis_protocol as p, assessment as a, normalize as n, models as core
    from .fortios import parse_config, ParseError
except Exception:
    # Packaging/import failure occurs before hello/source admission. No traceback.
    if __name__ == '__main__':
        os._exit(2)
    raise


def _discovery(parsed):
    contexts, context_by_node = [], {}
    vdom_roots = {node.span.byte_start for node in parsed.nodes if node.tokens == ('config', 'vdom')}
    todo = [(node, None, None) for node in reversed(parsed.nodes)]
    while todo:
        node, parent, inherited = todo.pop()
        context_id = inherited
        if parent is None and node.tokens == ('config', 'global'):
            context_id = n._identity(parsed, node, ())
            contexts.append(dict(id=context_id, kind='global', display_label=None, key_sha256=None, span=a._span(node.span)))
        elif (parent is not None and parent.tokens == ('config', 'vdom') and
              parent.span.byte_start in vdom_roots and node.kind == 'edit'):
            context_id = n._identity(parsed, node, ())
            contexts.append(dict(id=context_id, kind='vdom', display_label=node.tokens[1],
                                 key_sha256=hashlib.sha256(node.tokens[1].encode('utf-8')).hexdigest(), span=a._span(node.span)))
        context_by_node[(node.span.byte_start, node.span.byte_end)] = context_id
        todo.extend((child, node, context_id) for child in reversed(node.children))
    tables, items = n._inventory(parsed, None)  # No dummy selected VDOM or default scope.
    classes = {
        ('firewall', 'address'): 'ipv4_address', ('firewall', 'addrgrp'): 'ipv4_group',
        ('firewall', 'address6'): 'ipv6_address', ('firewall', 'addrgrp6'): 'ipv6_group',
        ('firewall', 'service', 'custom'): 'service_custom', ('firewall', 'service', 'group'): 'service_group',
        ('firewall', 'schedule', 'recurring'): 'schedule_recurring', ('firewall', 'schedule', 'onetime'): 'schedule_onetime',
        ('firewall', 'schedule', 'group'): 'schedule_group',
    }
    inventory = [dict(table_id=t.table_id, scope_kind=t.source_scope.kind,
        context_id=context_by_node[(t.node.span.byte_start, t.node.span.byte_end)], feature=t.feature,
        table_class=classes.get(t.path, 'scope_wrapper' if not t.path else 'other'),
        entry_count=sum(child.kind == 'edit' for child in t.node.children),
        statement_count=sum(child.kind == 'statement' for child in t.node.children), span=a._span(t.node.span)) for t in tables]
    features = core._SCHEMA['$defs']['feature']['enum']
    counts = [dict(feature=feature, table_count=sum(t.feature == feature for t in tables),
                   entry_count=sum(item.feature == feature for item in items)) for feature in features]
    issues = ['source_completeness_unknown', 'source_semantics_unassessed']
    if parsed.version is None:
        issues.append('source_version_unknown')
    if any(t.path and t.source_scope.kind == 'unresolved' for t in tables):
        issues.append('source_scope_unresolved')
    labels = [c['key_sha256'] for c in contexts if c['kind'] == 'vdom']
    if len(set(labels)) != len(labels):
        issues.append('duplicate_context_label')
    return dict(version=1, kind='source_discovery', source_sha256=parsed.sha256, source_byte_length=len(parsed.source),
        declared_version=parsed.version, declared_build=parsed.build, completeness='unknown',
        contexts=contexts, tables=inventory, feature_counts=counts, safe_issues=sorted(issues), **a._flags())


def _analysis(parsed, inputs):
    selected = a._scope(inputs['selected_context'])
    decisions = tuple(a._typed_decisions(name, inputs['component_decisions'][name], parsed.sha256) for name in a._COMPONENTS)
    if inputs['version'] in (2, 3):
        decisions += tuple(p._binding_decisions(name, inputs['component_decisions'][name], parsed.sha256)
                           for name in ('networking', 'policies'))
    if inputs['version'] == 3:
        from .assessment_v3 import _typed_decisions
        decisions += tuple(_typed_decisions(name, inputs['component_decisions'][name], parsed.sha256)
                           for name in ('nat', 'identity', 'inspection'))
    tables, _ = n._inventory(parsed, None)
    explicit_vdoms = [edit.tokens[1] for node in parsed.nodes if node.tokens == ('config', 'vdom')
                      for edit in node.children if edit.kind == 'edit']
    has_global = any(node.tokens == ('config', 'global') for node in parsed.nodes)
    has_unscoped = any(table.path and table.source_scope.kind == 'unresolved' for table in tables)
    selected_exists = has_global if selected.kind == 'global' else any(
        name == selected.vdom and hashlib.sha256(name.encode('utf-8')).hexdigest() ==
        hashlib.sha256(selected.vdom.encode('utf-8')).hexdigest() for name in explicit_vdoms)
    bound = has_unscoped and any(value is not None and value.unscoped_binding == selected for value in decisions)
    # Fully unscoped exports can remain unresolved read-only drafts/questions.
    if not selected_exists and (explicit_vdoms or has_global) and not bound:
        raise p.ProtocolError('invalid_analysis_inputs')
    if inputs['version'] == 3:
        from .assessment_v3 import build_assessment_v3
        return build_assessment_v3(parsed, selected_scope=selected, scope=inputs['scope'],
            address_decisions=decisions[0], ipv6_decisions=decisions[1], service_decisions=decisions[2],
            schedule_decisions=decisions[3], networking_decisions=decisions[4], policy_decisions=decisions[5],
            nat_decisions=decisions[6], identity_decisions=decisions[7], inspection_decisions=decisions[8])
    if inputs['version'] == 2:
        from .assessment_v2 import build_assessment_v2
        return build_assessment_v2(parsed, selected_scope=selected, scope=inputs['scope'],
            address_decisions=decisions[0], ipv6_decisions=decisions[1], service_decisions=decisions[2],
            schedule_decisions=decisions[3], networking_decisions=decisions[4], policy_decisions=decisions[5])
    return a.build_assessment(parsed, selected_scope=selected, scope=inputs['scope'], address_decisions=decisions[0],
                              ipv6_decisions=decisions[1], service_decisions=decisions[2], schedule_decisions=decisions[3])


def main():
    if len(sys.argv) != 1:
        return 2  # No path/config/secret input channels beyond private stdin.
    request, ready, output_started = None, False, False
    try:
        source_stream, sink = sys.stdin.buffer, sys.stdout.buffer
        if source_stream.isatty() or sink.isatty():
            return 2
        request = p.read_hello(source_stream)
        p.write_frame(sink, 'J', p.canonical_control(p.make_record(request, 'ready', {})))
        ready = True
        payload = request['payload']
        original = p.read_source(source_stream, payload['source'])
        raw_inputs = p.read_analysis_inputs(source_stream, payload['analysis_inputs']) if payload['purpose'] == 'analyze' else None
        p.require_eof(source_stream)
        try:
            parsed = parse_config(original)  # Always original bytes, never a normalized substitute.
        except ParseError:
            raise p.ProtocolError('invalid_source') from None
        if payload['purpose'] == 'discover':
            body = p.canonical_discovery(_discovery(parsed))
        else:
            inputs = p.load_analysis_inputs(raw_inputs, expected_source_sha256=parsed.sha256)
            try:
                canonical = a.canonical_assessment_bytes
                if inputs['version'] == 2:
                    from .assessment_v2 import canonical_assessment_v2_bytes
                    canonical = canonical_assessment_v2_bytes
                elif inputs['version'] == 3:
                    from .assessment_v3 import canonical_assessment_v3_bytes
                    canonical = canonical_assessment_v3_bytes
                body = canonical(_analysis(parsed, inputs))
            except a.AssessmentError:
                raise p.ProtocolError('invalid_analysis_inputs') from None
        if len(body) > p.MAX_OUTPUT_BYTES:
            raise p.ProtocolError('output_limit')
        digest = hashlib.sha256(body).hexdigest()
        slot = payload['output_slot']
        announcement = p.make_record(request, 'output', dict(artifact_id=slot['artifact_id'], format=slot['format'],
                                                            sha256=digest, byte_length=len(body)))
        completed = p.make_record(request, 'completed', {'result_sha256': digest})
        # After a partial output write no new record can repair frame alignment.
        output_started = True
        p.write_frame(sink, 'J', p.canonical_control(announcement))
        p.write_frame(sink, 'B', body)
        p.write_frame(sink, 'J', p.canonical_control(completed))
        return 0
    except (Exception, KeyboardInterrupt) as error:
        code = error.code if isinstance(error, p.ProtocolError) else 'analysis_failed'
        if request is not None and ready and not output_started:
            try:
                p.write_frame(sink, 'J', p.canonical_control(p.make_record(request, 'error', {'code': code})))
            except Exception:
                pass  # Broken private pipe: native must detect missing/truncated completion.
        return 1


if __name__ == '__main__':
    # Every successful record was explicitly flushed. Avoid interpreter-shutdown
    # BrokenPipe tracebacks after a failed write; there are no owned files/DB jobs.
    os._exit(main())
