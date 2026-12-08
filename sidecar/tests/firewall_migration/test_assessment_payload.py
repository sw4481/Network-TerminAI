"""Protected synthetic draft payloads, never execution models."""
import copy
from dataclasses import replace
import hashlib
import json

import pytest

from ccie_sidecar.firewall_migration import assessment as a
from ccie_sidecar.firewall_migration import models, normalize as n, schedules, services as svc
from ccie_sidecar.firewall_migration.fortios import parse_config

BLUE = n.SourceScope('vdom', 'blue')
FEATURES = ['network_objects', 'service_objects', 'interfaces_zones', 'static_routes',
            'access_policies', 'nat', 'identity', 'inspection']
COMPONENTS = ['ipv4_addresses', 'ipv6_addresses', 'protocol_services', 'schedules']


def scope(active=None):
    selected = FEATURES if active is None else active
    return dict(version=1, kind='scope', selected=list(selected), approved_dependencies=[],
                excluded=[f for f in FEATURES if f not in selected])


def table(path, entries):
    return f'config {path}\n{entries}end\n'


def entry(key, fields):
    return f'edit "{key}"\n{fields}next\n'


def wrapped(text):
    return 'config vdom\nedit blue\n' + text + 'next\nend\n'


def source():
    return ('#config-version=FGTTEST-7.6.0-FW-build1234-synthetic\n' + wrapped(
        table('firewall address', entry('same', 'set type ipmask\nset subnet 192.0.2.1 255.255.255.255\n') +
              entry('extra', 'set type ipmask\nset subnet 198.51.100.1 255.255.255.0\n')) +
        table('firewall addrgrp', entry('v4group', 'set member same extra\n')) +
        table('firewall address6', entry('same', 'set type ipprefix\nset ip6 2001:db8::1/128\n')) +
        table('firewall addrgrp6', entry('v6group', 'set member same\n')) +
        table('firewall service custom', entry('GRE', 'set protocol IP\nset protocol-number 47\n') +
              entry('Web', 'set protocol TCP/UDP/SCTP\nset tcp-portrange 80 443\n')) +
        table('firewall service group', entry('servicegroup', 'set member GRE\n')) +
        table('firewall schedule recurring', entry('office', 'set day monday\nset start 09:00\nset end 17:00\n')) +
        table('vpn unknown', entry('SECRET雪', 'set future untouched\n'))))


def build(text=None, selection=None):
    parsed = parse_config(source() if text is None else text)
    selection = scope() if selection is None else selection
    schedule = schedules.assess_schedules(parsed, selected_scope=BLUE, scope=selection)
    kwargs = {}
    office = next((i for i in schedule.items if i.key == 'office'), None)
    if office:
        kwargs['schedule_decisions'] = schedules.ScheduleDecisions(parsed.sha256,
            contexts=(schedules.ScheduleContextDecision(office.item_id, True, 'UTC'),),
            recurring_ends=(schedules.RecurringEndDecision(office.item_id, 'local_hhmm'),))
    return a.build_assessment(parsed, selected_scope=BLUE, scope=selection, **kwargs)


def test_real_producer_runs_all_assessors_and_merges_whole_source_inventory():
    document = build()
    assert document['version'] == 1 and document['kind'] == 'source_assessment'
    assert [c['name'] for c in document['components']] == COMPONENTS
    items = document['inventory']['items']
    assert len({i['id'] for i in items}) == len(items)
    assert len([i for i in items if i['key'] == 'same']) == 2
    assert any(i['key'] is None and i['key_digest'] == hashlib.sha256('SECRET雪'.encode()).hexdigest() for i in items)
    assert all(len(i['views']) == 4 for i in items if i['role'] == 'entry')
    assert any(i['role'] == 'scope_declaration' and i['key'] == 'blue' for i in items)
    assert {r['definition']['type'] for r in document['resources']} >= {
        'ipv4_prefix', 'ipv6_prefix', 'ipv4_group', 'ipv6_group', 'ip_protocol', 'service_group', 'schedule_recurring'}
    statements = document['inventory']['statements']
    assert any(s['field_name'] == 'future' and s['argument_count'] == 2 for s in statements)
    assert all('values' not in s for s in statements)
    assert document['source_metadata']['version'] == '7.6.0'
    assert document['source_metadata']['completeness'] == 'unknown'
    assert document['source_sha256'] == hashlib.sha256(source().encode()).hexdigest()
    assert document['source_byte_length'] == len(source().encode())
    assert document['assessment_only'] is True
    assert not any(document[k] for k in ('effective_resolved', 'absolute_resolved', 'execution_admitted'))
    assert all(r['assessment_only'] and not r['execution_admitted'] for r in document['resources'])


def test_roundtrip_canonical_profile_hash_and_no_raw_source_ast_dump():
    document = build()
    encoded = a.canonical_assessment_bytes(document)
    assert encoded == json.dumps(document, sort_keys=True, ensure_ascii=False,
                                 separators=(',', ':'), allow_nan=False).encode()
    assert a.assessment_digest(document) == hashlib.sha256(encoded).hexdigest()
    assert a.load_assessment(encoded, expected_source_sha256=document['source_sha256']) == document
    assert a.load_assessment(encoded.decode()) == document
    assert b'same' in encoded  # Selected labels remain private, not universally secret-free.
    assert 'source' not in document and 'nodes' not in document and 'ast' not in document
    assert b'config firewall address' not in encoded


def test_clause_questions_have_distinct_stable_identities_not_collapsed():
    first, second = build(), build()
    questions = [q for q in first['issues'] if q['component'] == 'protocol_services' and q['code'] == 'unknown_source_port']
    assert [(q['transport'], q['clause_index']) for q in questions] == [('tcp', 0), ('tcp', 1)]
    assert len({q['id'] for q in questions}) == len({q['clause_id'] for q in questions}) == 2
    assert first == second and a.assessment_digest(first) == a.assessment_digest(second)


def test_decisions_provenance_and_source_binding_survive_projection():
    document = build()
    component = next(c for c in document['components'] if c['name'] == 'schedules')
    assert component['decisions']['source_sha256'] == document['source_sha256']
    assert {record['answer']['type'] for record in component['decisions']['answers']} == {'schedule_context', 'recurring_end'}
    office = next(i for i in document['inventory']['items'] if i['key'] == 'office')
    view = next(v for v in office['views'] if v['component'] == 'schedules')
    assert any(f['name'] == 'status' and f['source_id'] is None and f['provenance'] == 'operator' for f in view['fields'])
    assert a.load_assessment(a.canonical_assessment_bytes(document)) == document


def test_unselected_features_inventory_is_not_dropped_and_no_resources_become_active():
    document = build(selection=scope([]))
    assert not document['resources']
    assert any(i['key_digest'] == hashlib.sha256('SECRET雪'.encode()).hexdigest() for i in document['inventory']['items'])
    assert len(document['inventory']['tables']) > 5
    assert document['scope']['excluded'] == FEATURES
    assert a.load_assessment(a.canonical_assessment_bytes(document)) == document


def test_component_specific_unscoped_binding_and_missing_answers_remain_visible():
    parsed = parse_config(table('firewall address', entry('unscoped', 'set type ipmask\nset subnet 192.0.2.1 255.255.255.255\n')))
    decisions = n.SourceDecisions(parsed.sha256, unscoped_binding=BLUE)
    document = a.build_assessment(parsed, selected_scope=BLUE, scope=scope(['network_objects']), address_decisions=decisions)
    item = next(i for i in document['inventory']['items'] if i['key'] == 'unscoped')
    assert item['source_context'] == {'kind': 'unresolved', 'vdom': None}
    views = {v['component']: v for v in item['views']}
    assert views['ipv4_addresses']['effective_context'] == {'kind': 'vdom', 'vdom': 'blue'}
    assert views['ipv4_addresses']['scope_provenance'] == 'operator'
    assert views['ipv6_addresses']['effective_context']['kind'] == 'unresolved'
    assert len(document['resources']) == 1
    assert a.load_assessment(a.canonical_assessment_bytes(document)) == document
    with pytest.raises(a.AssessmentError):
        a.build_assessment(parse_config(parsed.source + b'\n'), selected_scope=BLUE,
                           scope=scope(), address_decisions=decisions)


@pytest.mark.parametrize('flag,value', [('assessment_only', False), ('effective_resolved', True),
                                        ('absolute_resolved', True), ('execution_admitted', True)])
def test_readonly_flags_cannot_be_promoted_at_root_or_resource(flag, value):
    for location in ('root', 'resource'):
        document = build()
        target = document if location == 'root' else document['resources'][0]
        target[flag] = value
        with pytest.raises(a.AssessmentError):
            a.load_assessment(json.dumps(document))


@pytest.mark.parametrize('mutation', ['unknown_root', 'raw_ast', 'unknown_resource', 'float_version', 'bool_line',
                                      'bad_group_id', 'cross_family_group', 'bad_span', 'duplicate_item',
                                      'bad_item_id', 'source_mismatch', 'wrong_feature', 'question_removed',
                                      'clause_collapsed', 'wrong_field_value', 'wrong_context', 'cycle_parent',
                                      'unknown_decision_id', 'missing_component'])
def test_projection_and_relation_tampering_rejects(mutation):
    document = build()
    inventory = document['inventory']
    if mutation == 'unknown_root':
        document['extra'] = 'SECRET'
    elif mutation == 'raw_ast':
        document['nodes'] = [{'kind': 'statement', 'tokens': ['SECRET']}]
    elif mutation == 'unknown_resource':
        document['resources'][0]['url'] = 'SECRET'
    elif mutation == 'float_version':
        document['version'] = 1.0
    elif mutation == 'bool_line':
        inventory['items'][0]['span']['line_start'] = True
    elif mutation == 'bad_group_id':
        group = next(r for r in document['resources'] if r['definition']['type'] == 'ipv4_group')
        group['definition']['members'][0]['item_id'] = '0' * 64
    elif mutation == 'cross_family_group':
        group = next(r for r in document['resources'] if r['definition']['type'] == 'ipv4_group')
        ipv6 = next(r for r in document['resources'] if r['definition']['type'] == 'ipv6_prefix')
        group['definition']['members'][0]['item_id'] = ipv6['item_id']
    elif mutation == 'bad_span':
        inventory['items'][0]['span']['byte_end'] = document['source_byte_length'] + 1
    elif mutation == 'duplicate_item':
        inventory['items'].append(copy.deepcopy(inventory['items'][0]))
    elif mutation == 'bad_item_id':
        inventory['items'][0]['id'] = '0' * 64
    elif mutation == 'source_mismatch':
        document['source_sha256'] = '0' * 64
    elif mutation == 'wrong_feature':
        inventory['tables'][-1]['feature'] = 'network_objects'
    elif mutation == 'question_removed':
        document['issues'].pop()
    elif mutation == 'clause_collapsed':
        issue = next(q for q in document['issues'] if q['clause_index'] == 1)
        issue['clause_index'] = 0
    elif mutation == 'wrong_field_value':
        field = next(s for s in inventory['statements'] if s['field_name'] == 'subnet')
        field['values'] = ['203.0.113.1', '255.255.255.255']
    elif mutation == 'wrong_context':
        inventory['items'][0]['source_context'] = {'kind': 'global', 'vdom': None}
    elif mutation == 'cycle_parent':
        inventory['tables'][0]['parent_id'] = inventory['tables'][0]['id']
    elif mutation == 'unknown_decision_id':
        component = next(c for c in document['components'] if c['name'] == 'schedules')
        component['decisions']['answers'][0]['item_id'] = '0' * 64
    elif mutation == 'missing_component':
        document['components'].pop()
    with pytest.raises(a.AssessmentError) as caught:
        a.load_assessment(json.dumps(document))
    assert str(caught.value) == 'Invalid source assessment.'
    assert 'SECRET' not in repr(caught.value) and caught.value.__context__ is None


@pytest.mark.parametrize('raw', [b'{"kind":"source_assessment","kind":"source_assessment"}',
                                  b'{"x":NaN}', b'{"x":Infinity}', b'{"x":1e999}', b'\xff',
                                  '{"x":"\ud800"}', b'{} {}', b'[' * 40 + b'0' + b']' * 40])
def test_strict_json_rejections_are_owned_and_safe(raw):
    with pytest.raises(a.AssessmentError) as caught:
        a.load_assessment(raw)
    assert str(caught.value) == 'Invalid source assessment.' and caught.value.__context__ is None


def test_private_in_process_objects_are_not_json_and_unknown_core_kind_stays_rejected():
    document = build()
    document['source_metadata']['private'] = parse_config('set x SECRET\n')
    with pytest.raises(a.AssessmentError) as caught:
        a.canonical_assessment_bytes(document)
    assert 'SECRET' not in repr(caught.value) and caught.value.__context__ is None
    with pytest.raises(models.ContractError):
        models.load_document('source_assessment', b'{}')


def test_large_draft_uses_fixed_artifact_cap_while_control_boundary_stays_64k():
    text = wrapped(table('firewall address', ''.join(entry(f'host{i}', 'set type ipmask\nset subnet 192.0.2.1 255.255.255.255\n') for i in range(50))))
    document = build(text)
    encoded = a.canonical_assessment_bytes(document)
    assert models.MAX_BYTES < len(encoded) < a.MAX_ASSESSMENT_BYTES
    assert a.MAX_ASSESSMENT_BYTES == models.MAX_ARTIFACT_BYTES == 134217728
    assert a.load_assessment(encoded) == document
    with pytest.raises(models.ContractError):
        models.load_document('scope', b' ' * models.MAX_BYTES + b'{}')


@pytest.mark.parametrize('case', ['ipv4_range', 'transport_explicit', 'icmp_literal', 'icmp6_aware',
    'ip_sentinel', 'icmp_extended', 'protocol_default', 'selector_defaults', 'transport_default',
    'transport_zero', 'literalzero_source', 'ipv4_type_default', 'ipv6_type_default',
    'schedule_onetime_policy', 'schedule_onetime_partial', 'schedule_group', 'empty_decisions', 'empty_source'])
def test_every_resource_and_typed_decision_variant_roundtrips(case):
    kwargs, payload, family = {}, '', 'network_objects'
    if case == 'ipv4_range':
        payload = table('firewall address', entry('x', 'set type iprange\nset start-ip 192.0.2.1\nset end-ip 192.0.2.9\n'))
    elif case.startswith('schedule_'):
        family = 'access_policies'
        payload = table('firewall schedule onetime', entry('x', 'set start 01:30 2024/11/03\nset end 02:30 2024/11/03\n'))
        if case == 'schedule_group':
            payload = table('firewall schedule recurring', entry('x', 'set day monday\nset start 09:00\nset end 17:00\n'))
            payload += table('firewall schedule group', entry('g', 'set member x\n'))
    elif case in ('ipv4_type_default', 'empty_decisions'):
        payload = table('firewall address', entry('x', 'set subnet 192.0.2.1 255.255.255.255\n'))
    elif case == 'ipv6_type_default':
        payload = table('firewall address6', entry('x', 'set ip6 2001:db8::1/128\n'))
    elif case != 'empty_source':
        family = 'service_objects'
        fields = {
            'transport_explicit': 'set protocol TCP/UDP/SCTP\nset tcp-portrange 80:1-65535\nset udp-portrange 53:1-65535\nset sctp-portrange 1:1\n',
            'icmp_literal': 'set protocol ICMP\nset icmptype 8\nset icmpcode 0\n',
            'icmp6_aware': 'set protocol ICMP6\nset icmptype 128\nset icmpcode 0\n',
            'ip_sentinel': 'set protocol IP\nset protocol-number 0\n',
            'icmp_extended': 'set protocol ICMP\nset icmptype 4294967295\nset icmpcode 255\n',
            'protocol_default': 'set protocol-number 47\n',
            'selector_defaults': 'set protocol ICMP\n',
            'transport_default': 'set tcp-portrange 80\n',
            'transport_zero': 'set protocol TCP/UDP/SCTP\nset tcp-portrange 0\nset udp-portrange 53:1\nset sctp-portrange 1:1\n',
            'literalzero_source': 'set protocol TCP/UDP/SCTP\nset tcp-portrange 80:0\nset udp-portrange 53:1\nset sctp-portrange 1:1\n',
        }[case]
        payload = table('firewall service custom', entry('x', fields))
    parsed = parse_config(wrapped(payload) if payload else '')
    selection = scope([family])
    items = n.assess_addresses(parsed, selected_scope=BLUE, scope=selection).items
    ids = {i.key: i.item_id for i in items}
    item = ids.get('x')
    if case == 'ipv4_type_default':
        kwargs['address_decisions'] = n.SourceDecisions(parsed.sha256, address_types=(n.TypeDecision(item, 'ipmask'),))
    elif case == 'ipv6_type_default':
        kwargs['ipv6_decisions'] = n.SourceDecisions(parsed.sha256, address_types=(n.TypeDecision(item, 'ipprefix'),))
    elif case == 'empty_decisions':
        kwargs['address_decisions'] = n.SourceDecisions(parsed.sha256)
    elif case.startswith('schedule_'):
        zone = 'UTC' if case == 'schedule_group' else 'America/New_York'
        contexts = [schedules.ScheduleContextDecision(item, True, zone)]
        if case == 'schedule_group':
            contexts.append(schedules.ScheduleContextDecision(ids['g'], False))
        kwargs['schedule_decisions'] = schedules.ScheduleDecisions(parsed.sha256,
            contexts=tuple(contexts),
            recurring_ends=(schedules.RecurringEndDecision(item, 'local_hhmm'),) if case == 'schedule_group' else (),
            group_meanings=(schedules.GroupMeaningDecision(ids['g'], 'symbolic_union'),) if case == 'schedule_group' else (),
            clock_policies=(schedules.ClockPolicyDecision(item, True, 'second', 'reject'),) if case == 'schedule_onetime_policy' else ())
    elif family == 'service_objects':
        answers = {}
        if case == 'icmp6_aware':
            answers['icmp6_fields'] = (svc.Icmp6FieldsDecision(item, 'icmpv6_type_code'),)
        elif case == 'ip_sentinel':
            answers['selector_meanings'] = (svc.SelectorMeaningDecision(item, 'protocol-number', 'any'),)
        elif case == 'icmp_extended':
            answers['selector_meanings'] = tuple(svc.SelectorMeaningDecision(item, name, 'any') for name in ('icmptype', 'icmpcode'))
        elif case == 'protocol_default':
            answers['network_protocols'] = (svc.NetworkProtocolDecision(item, 'IP'),)
        elif case == 'selector_defaults':
            answers['selector_defaults'] = (svc.SelectorDefaultDecision(item, 'icmptype', 8), svc.SelectorDefaultDecision(item, 'icmpcode', 0))
        elif case == 'transport_default':
            answers.update(protocols=(svc.ProtocolDecision(item, 'TCP/UDP/SCTP'),),
                source_ports=(svc.SourcePortDecision(item, 'tcp', 0, svc.PortRange(1, 65535)),),
                disabled_transports=tuple(svc.DisabledTransportDecision(item, t) for t in ('udp', 'sctp')))
        elif case in ('transport_zero', 'literalzero_source'):
            answers['zero_ports'] = (svc.ZeroPortDecision(item, 'tcp', 0, 'disabled' if case == 'transport_zero' else 'literal'),)
        kwargs['service_decisions'] = svc.ServiceDecisions(parsed.sha256, **answers)
    document = a.build_assessment(parsed, selected_scope=BLUE, scope=selection, **kwargs)
    if case not in ('empty_decisions', 'empty_source'):
        assert document['resources']
    encoded = a.canonical_assessment_bytes(document)
    assert a.load_assessment(encoded) == document
    assert a.load_assessment(encoded, original_source=parsed) == document


@pytest.mark.parametrize('needle', [b'"kind":"source_assessment"', b'"kind":"scope"'])
def test_duplicate_keys_reject_even_when_naive_decoding_would_yield_valid_document(needle):
    encoded = a.canonical_assessment_bytes(build())
    assert needle in encoded
    duplicated = encoded.replace(needle, needle + b',' + needle, 1)
    with pytest.raises(a.AssessmentError) as caught:
        a.load_assessment(duplicated)
    assert caught.value.__context__ is None


@pytest.mark.parametrize('mutation', ['line_count', 'header'])
def test_impossible_line_count_and_duplicate_header_fact_are_not_valid_projections(mutation):
    document = build()
    if mutation == 'line_count':
        document['source_line_count'] = document['source_byte_length'] + 2
    else:
        document['source_metadata']['header_facts'].append(copy.deepcopy(document['source_metadata']['header_facts'][0]))
    with pytest.raises(a.AssessmentError):
        a.load_assessment(json.dumps(document))


def test_unknown_identity_credentials_and_metadata_values_stay_only_in_protected_original():
    secrets = ['synthetic-password-DO-NOT-SERIALIZE', 'synthetic-token-DO-NOT-SERIALIZE', 'synthetic-comment-DO-NOT-SERIALIZE']
    text = wrapped(table('user local', entry('private-identity-label', 'set password ' + secrets[0] + '\n'))
        + table('vpn mystery', entry('private-vpn-label', 'set token ' + secrets[1] + '\n'))
        + table('firewall address', entry('safe-label', 'set type ipmask\nset subnet 192.0.2.1 255.255.255.255\nset comment ' + secrets[2] + '\n')))
    document = build(text)
    encoded = a.canonical_assessment_bytes(document)
    assert all(secret.encode() not in encoded for secret in secrets)
    assert b'private-identity-label' not in encoded and b'private-vpn-label' not in encoded
    assert any(s['field_name'] == 'password' for s in document['inventory']['statements'])
    assert all('values' not in s and 'tokens' not in s for s in document['inventory']['statements'])
    assert a.load_assessment(encoded, original_source=parse_config(text)) == document


def test_identical_diagnostics_keep_occurrence_ids_instead_of_deduplication():
    text = wrapped(table('firewall address', entry('x', 'set type ipmask\nset subnet 192.0.2.1 255.255.255.255\nset future-a x\nset future-b y\n')))
    document = build(text, scope(['network_objects']))
    questions = [q for q in document['issues'] if q['component'] == 'ipv4_addresses' and q['code'] == 'unsupported_field']
    assert len(questions) == 2 and {q['occurrence'] for q in questions} == {0, 1}
    assert len({q['id'] for q in questions}) == 2
    assert a.load_assessment(a.canonical_assessment_bytes(document)) == document


def test_bom_crlf_unicode_multiline_and_unassessed_wrapper_values_are_projected():
    text = '﻿#config-version=FGTTEST-7.6.0-FW-build1234-synthetic\r\nconfig vdom\r\nedit blue\r\nset future "雪\r\nend\r\nnext"\r\nconfig vpn mystery\r\nedit empty\r\nnext\r\nend\r\nnext\r\nend\r\n'
    document = build(text, scope([]))
    assert any(s['field_name'] == 'future' and s['argument_count'] == 2 for s in document['inventory']['statements'])
    assert '雪' not in a.canonical_assessment_bytes(document).decode()
    assert any(i['role'] == 'scope_declaration' and i['key'] == 'blue' for i in document['inventory']['items'])
    assert document['source_byte_length'] == len(text.encode())
    assert a.load_assessment(a.canonical_assessment_bytes(document)) == document


def test_correct_claimed_source_hash_is_not_source_authentication_and_original_comparison_reparses():
    original = parse_config(source())
    document = build()
    claimed_hash = document['source_sha256']
    target = next(r for r in document['resources'] if r['definition']['type'] == 'ipv4_prefix')
    target['definition']['prefix'] = '203.0.113.7/32'
    encoded = json.dumps(document)
    # A no-source load can admit a structurally consistent read-only claim only.
    assert a.load_assessment(encoded, expected_source_sha256=claimed_hash) == document
    assert claimed_hash == hashlib.sha256(original.source).hexdigest()
    with pytest.raises(a.AssessmentError) as caught:
        a.load_assessment(encoded, original_source=original)
    assert caught.value.__context__ is None
    fabricated_ast = replace(original, nodes=())
    with pytest.raises(a.AssessmentError):
        a.load_assessment(encoded, original_source=fabricated_ast)
    # Honest projection still succeeds: comparison uses real bytes, not fake nodes.
    honest = build()
    assert a.load_assessment(a.canonical_assessment_bytes(honest), original_source=fabricated_ast) == honest
    with pytest.raises(a.AssessmentError):
        a.load_assessment(a.canonical_assessment_bytes(honest), original_source=replace(original, sha256='0' * 64))


def test_private_labels_can_contain_sensitive_text_and_are_not_claimed_secret_free():
    label = 'synthetic-sensitive-label'
    document = build(wrapped(table('firewall address', entry(label, 'set type ipmask\nset subnet 192.0.2.1 255.255.255.255\n'))))
    assert label.encode() in a.canonical_assessment_bytes(document)
    unknown = next(i for i in build()['inventory']['items'] if i['key_digest'] == hashlib.sha256('SECRET雪'.encode()).hexdigest())
    assert unknown['key'] is None


@pytest.mark.parametrize('flag,value', [('assessment_only', False), ('effective_resolved', True),
                                       ('absolute_resolved', True), ('execution_admitted', True)])
def test_component_readonly_flags_are_not_promotable(flag, value):
    document = build()
    document['components'][0][flag] = value
    with pytest.raises(a.AssessmentError):
        a.load_assessment(json.dumps(document))


@pytest.mark.parametrize('constant', ['MAX_SOURCE_RECORDS', 'MAX_INVENTORY_ITEMS'])
def test_fixed_projection_count_caps(constant, monkeypatch):
    document = build()
    monkeypatch.setattr(a, constant, 1)
    with pytest.raises(a.AssessmentError):
        a.load_assessment(json.dumps(document))


@pytest.mark.parametrize('mutation', ['invalid_zone', 'wrong_address_group_target', 'wrong_service_group_target',
                                      'group_calendar_time', 'policy_without_fields'])
def test_typed_answer_domain_contradictions_reject_even_with_recomputed_answer_ids(mutation):
    document = build()
    component = 'schedules'
    if mutation == 'group_calendar_time':
        document = build(wrapped(table('firewall schedule group', entry('g', 'set member always\n'))), scope(['access_policies']))
        target = next(i for i in document['inventory']['items'] if i['key'] == 'g')
        answer = {'type': 'missing_time', 'field_name': 'start', 'value': {'year': 2024, 'month': 1, 'day': 1, 'hour': 9, 'minute': 0}}
    elif mutation == 'wrong_address_group_target':
        component = 'ipv4_addresses'
        target = next(i for i in document['inventory']['items'] if i['key'] == 'v4group')
        answer = {'type': 'address_type', 'value': 'ipmask'}
    elif mutation == 'wrong_service_group_target':
        component = 'protocol_services'
        target = next(i for i in document['inventory']['items'] if i['key'] == 'servicegroup')
        answer = {'type': 'network_protocol', 'value': 'IP'}
    else:
        target = next(i for i in document['inventory']['items'] if i['key'] == 'office')
        answer = ({'type': 'schedule_context', 'enabled': True, 'timezone_name': 'invalid://zone'} if mutation == 'invalid_zone' else
                  {'type': 'clock_policy', 'verified': True, 'fold_policy': None, 'gap_policy': None})
    stage = next(c for c in document['components'] if c['name'] == component)
    bucket = stage['decisions'] or {'source_sha256': document['source_sha256'], 'answers': []}
    stage['decisions'] = bucket
    if mutation == 'invalid_zone':
        bucket['answers'] = [r for r in bucket['answers'] if r['answer']['type'] != 'schedule_context']
    record = {'item_id': target['id'], 'answer': answer}
    record['id'] = a._id('source_answer', [document['source_sha256'], component, record])
    bucket['answers'].append(record)
    with pytest.raises(a.AssessmentError):
        a.load_assessment(json.dumps(document))


def test_fixed_caps_and_expected_source_hash_reject_without_leaking(monkeypatch):
    encoded = a.canonical_assessment_bytes(build())
    with pytest.raises(a.AssessmentError):
        a.load_assessment(encoded, expected_source_sha256='0' * 64)
    monkeypatch.setattr(a, 'MAX_ASSESSMENT_BYTES', 64)
    for raw in (encoded, encoded.decode(), '😀' * 64):
        with pytest.raises(a.AssessmentError) as caught:
            a.load_assessment(raw)
        assert caught.value.__context__ is None
