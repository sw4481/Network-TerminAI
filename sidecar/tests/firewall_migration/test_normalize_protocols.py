"""Synthetic IP/ICMP source selectors, not executable target semantics."""
import pytest

from ccie_sidecar.firewall_migration.fortios import parse_config
from ccie_sidecar.firewall_migration.normalize import SourceScope, NormalizationError
from ccie_sidecar.firewall_migration import services as s

BLUE = SourceScope('vdom', 'blue')
FEATURES = ('network_objects', 'service_objects', 'interfaces_zones', 'static_routes',
            'access_policies', 'nat', 'identity', 'inspection')


def scope(active=True):
    return dict(version=1, kind='scope', selected=['service_objects'] if active else [],
                approved_dependencies=[], excluded=[f for f in FEATURES if f != 'service_objects' or not active])


def entry(name='item', fields='set protocol IP\nset protocol-number 47\n'):
    return f'edit "{name}"\n{fields}next\n'


def table(body, group=False):
    return f'config firewall service {"group" if group else "custom"}\n{body}end\n'


def wrapped(text):
    return 'config vdom\nedit blue\n' + text + 'next\nend\n'


def assess(text, decisions=None, selection=None, selected=BLUE):
    return s.assess_protocol_services(parse_config(text), selected_scope=selected,
        scope=scope() if selection is None else selection, decisions=decisions)


def item_id(parsed):
    return next(i.item_id for i in s.assess_protocol_services(parsed, selected_scope=BLUE, scope=scope()).items if i.key == 'item')


def codes(result):
    return {i.code for i in result.issues}


@pytest.mark.parametrize('number', [1, 6, 17, 47, 58, 254])
def test_explicit_ip_protocol_numbers_are_not_port_service_variants(number):
    text = wrapped(table(entry(fields=f'set protocol IP\nset protocol-number {number}\n')))
    result = assess(text)
    assert not result.blocked and result.assessment_only
    resource = result.resources[0]
    assert resource.kind == 'ip_protocol' and resource.ip_protocol.value == number
    assert not resource.ip_protocol.any_value and resource.ip_protocol.provenance == 'explicit'
    assert resource.transports == () and resource.icmp is None
    field = next(f for f in result.items[0].fields if f.name == 'protocol-number')
    assert field.node.tokens == ('set', 'protocol-number', str(number))
    assert field.provenance == 'explicit' and result.items[0].omitted_defaults == 'unknown'
    assert result.source.source == text.encode()


@pytest.mark.parametrize('value', ['-1', '255', '256', '6.0', 'true', '+6', '６', '47 extra', '4294967295'])
def test_bad_or_unsupported_protocol_numbers_block(value):
    result = assess(wrapped(table(entry(fields=f'set protocol IP\nset protocol-number {value}\n'))))
    assert 'invalid_protocol_number' in codes(result) and not result.resources


def test_explicit_ipv4_icmp_narrow_type_and_code():
    result = assess(wrapped(table(entry(fields='set protocol ICMP\nset icmptype 8\nset icmpcode 0\n'))))
    resource = result.resources[0]
    assert not result.blocked and resource.kind == 'icmp'
    assert resource.icmp.family == 4
    assert resource.icmp.type.value == 8 and resource.icmp.code.value == 0
    assert not resource.icmp.type.any_value and not resource.icmp.code.any_value
    assert resource.transports == () and resource.ip_protocol is None


@pytest.mark.parametrize('field,value', [('icmptype', '-1'), ('icmptype', '4294967296'),
                                         ('icmpcode', '256'), ('icmpcode', '-1'), ('icmptype', '8.0'),
                                         ('icmpcode', '0 extra')])
def test_only_narrow_icmp_selector_subset_is_assessed(field, value):
    fields = {'icmptype': '8', 'icmpcode': '0'}
    fields[field] = value
    result = assess(wrapped(table(entry(fields=f'set protocol ICMP\nset icmptype {fields["icmptype"]}\nset icmpcode {fields["icmpcode"]}\n'))))
    assert 'invalid_icmp_selector' in codes(result) and not result.resources


@pytest.mark.parametrize('value', [256, 4294967295])
def test_vendor_uint32_type_is_unresolved_not_wrapped_into_wire_type(value):
    parsed = parse_config(wrapped(table(entry(fields=f'set protocol ICMP\nset icmptype {value}\nset icmpcode 0\n'))))
    before = s.assess_protocol_services(parsed, selected_scope=BLUE, scope=scope())
    assert 'unknown_extended_icmp_type' in codes(before) and not before.resources
    identity = item_id(parsed)
    literal = s.ServiceDecisions(parsed.sha256, selector_meanings=(s.SelectorMeaningDecision(identity, 'icmptype', 'literal'),))
    with pytest.raises(NormalizationError) as caught:
        s.assess_protocol_services(parsed, selected_scope=BLUE, scope=scope(), decisions=literal)
    assert caught.value.code == 'invalid_decision'
    operator = s.ServiceDecisions(parsed.sha256, selector_meanings=(s.SelectorMeaningDecision(identity, 'icmptype', 'any'),))
    after = s.assess_protocol_services(parsed, selected_scope=BLUE, scope=scope(), decisions=operator)
    assert after.resources[0].icmp.type.any_value and after.resources[0].icmp.type.value is None
    assert next(f.node.tokens[-1] for f in after.items[0].fields if f.name == 'icmptype') == str(value)


@pytest.mark.parametrize('meaning', ['unknown', 'not_applicable'])
def test_icmp6_negative_or_unknown_attestation_blocks_without_erasing_selectors(meaning):
    parsed = parse_config(wrapped(table(entry(fields='set protocol ICMP6\nset icmptype 128\nset icmpcode 0\n'))))
    answer = s.ServiceDecisions(parsed.sha256, icmp6_fields=(s.Icmp6FieldsDecision(item_id(parsed), meaning),))
    result = s.assess_protocol_services(parsed, selected_scope=BLUE, scope=scope(), decisions=answer)
    assert result.blocked and not result.resources and 'unknown_icmp6_field_semantics' in codes(result)
    assert next(f.node.tokens[-1] for f in result.items[0].fields if f.name == 'icmptype') == '128'
    assert next(f.node.tokens[-1] for f in result.items[0].fields if f.name == 'icmpcode') == '0'


def test_icmp6_field_applicability_requires_explicit_source_bound_answer():
    parsed = parse_config(wrapped(table(entry(fields='set protocol ICMP6\nset icmptype 128\nset icmpcode 0\n'))))
    before = s.assess_protocol_services(parsed, selected_scope=BLUE, scope=scope())
    assert 'unknown_icmp6_field_semantics' in codes(before) and not before.resources
    answer = s.ServiceDecisions(parsed.sha256, icmp6_fields=(s.Icmp6FieldsDecision(item_id(parsed), 'icmpv6_type_code'),))
    after = s.assess_protocol_services(parsed, selected_scope=BLUE, scope=scope(), decisions=answer)
    assert not after.blocked and after.resources[0].kind == 'icmp6'
    assert after.resources[0].icmp.family == 6 and after.resources[0].icmp.type.value == 128
    assert after.resources[0].icmp.field_provenance == 'operator'
    assert after.decisions == answer


@pytest.mark.parametrize('protocol,field,sentinel', [('IP', 'protocol-number', 0), ('ICMP', 'icmptype', 255), ('ICMP', 'icmpcode', 255)])
@pytest.mark.parametrize('meaning', ['literal', 'any'])
def test_explicit_sentinel_interpretation_is_never_guessed(protocol, field, sentinel, meaning):
    values = {'protocol-number': '47'} if protocol == 'IP' else {'icmptype': '8', 'icmpcode': '0'}
    values[field] = str(sentinel)
    text = wrapped(table(entry(fields=f'set protocol {protocol}\n' + ''.join(f'set {k} {v}\n' for k, v in values.items()))))
    parsed = parse_config(text)
    before = s.assess_protocol_services(parsed, selected_scope=BLUE, scope=scope())
    assert 'unknown_selector_sentinel' in codes(before) and not before.resources
    answer = s.ServiceDecisions(parsed.sha256, selector_meanings=(s.SelectorMeaningDecision(item_id(parsed), field, meaning),))
    after = s.assess_protocol_services(parsed, selected_scope=BLUE, scope=scope(), decisions=answer)
    resource = after.resources[0]
    selector = resource.ip_protocol if field == 'protocol-number' else resource.icmp.type if field == 'icmptype' else resource.icmp.code
    assert selector.any_value == (meaning == 'any')
    assert selector.value == (None if meaning == 'any' else sentinel)
    assert selector.provenance == 'operator'
    assert next(f.node.tokens[-1] for f in after.items[0].fields if f.name == field) == str(sentinel)


def test_omitted_protocol_and_number_need_separate_typed_answers():
    parsed = parse_config(wrapped(table(entry(fields=''))))
    before = s.assess_protocol_services(parsed, selected_scope=BLUE, scope=scope())
    assert 'unknown_protocol' in codes(before) and not before.resources
    identity = item_id(parsed)
    answer = s.ServiceDecisions(parsed.sha256, network_protocols=(s.NetworkProtocolDecision(identity, 'IP'),),
                               selector_defaults=(s.SelectorDefaultDecision(identity, 'protocol-number', 47),))
    after = s.assess_protocol_services(parsed, selected_scope=BLUE, scope=scope(), decisions=answer)
    assert after.resources[0].ip_protocol.value == 47
    assert after.resources[0].ip_protocol.provenance == 'operator'
    assert {f.name for f in after.items[0].fields if f.node is None and f.provenance == 'operator'} == {'protocol', 'protocol-number'}


def test_missing_icmp_type_code_and_sentinel_defaults_stay_unknown():
    parsed = parse_config(wrapped(table(entry(fields='set protocol ICMP\n'))))
    before = s.assess_protocol_services(parsed, selected_scope=BLUE, scope=scope())
    assert {'unknown_icmp_type', 'unknown_icmp_code'} <= codes(before) and not before.resources
    identity = item_id(parsed)
    answers = s.ServiceDecisions(parsed.sha256, selector_defaults=(
        s.SelectorDefaultDecision(identity, 'icmptype', 8), s.SelectorDefaultDecision(identity, 'icmpcode', 255)))
    unresolved = s.assess_protocol_services(parsed, selected_scope=BLUE, scope=scope(), decisions=answers)
    assert 'unknown_selector_sentinel' in codes(unresolved) and not unresolved.resources
    resolved = s.ServiceDecisions(parsed.sha256, selector_defaults=answers.selector_defaults,
        selector_meanings=(s.SelectorMeaningDecision(identity, 'icmpcode', 'any'),))
    assert s.assess_protocol_services(parsed, selected_scope=BLUE, scope=scope(), decisions=resolved).resources[0].icmp.code.any_value


def test_network_protocol_missing_number_is_not_any():
    result = assess(wrapped(table(entry(fields='set protocol IP\n'))))
    assert 'unknown_protocol_number' in codes(result) and not result.resources


@pytest.mark.parametrize('field,value,protocol', [('protocol-number', True, 'IP'), ('protocol-number', 6.0, 'IP'),
                                                  ('protocol-number', -1, 'IP'), ('protocol-number', 255, 'IP'),
                                                  ('icmptype', False, 'ICMP'), ('icmptype', 8.0, 'ICMP'),
                                                  ('icmptype', 4294967296, 'ICMP'), ('icmpcode', -1, 'ICMP')])
def test_typed_selector_defaults_reject_bool_float_and_out_of_range(field, value, protocol):
    parsed = parse_config(wrapped(table(entry(fields=f'set protocol {protocol}\n'))))
    answer = s.ServiceDecisions(parsed.sha256, selector_defaults=(s.SelectorDefaultDecision(item_id(parsed), field, value),))
    with pytest.raises(NormalizationError) as caught:
        s.assess_protocol_services(parsed, selected_scope=BLUE, scope=scope(), decisions=answer)
    assert caught.value.code == 'invalid_decision' and caught.value.__context__ is None


def test_no_explicit_selector_or_protocol_override_and_no_unknown_ids():
    parsed = parse_config(wrapped(table(entry())))
    identity = item_id(parsed)
    answers = [s.ServiceDecisions(parsed.sha256, selector_defaults=(s.SelectorDefaultDecision(identity, 'protocol-number', 6),)),
               s.ServiceDecisions(parsed.sha256, network_protocols=(s.NetworkProtocolDecision(identity, 'ICMP'),)),
               s.ServiceDecisions(parsed.sha256, selector_meanings=(s.SelectorMeaningDecision(identity, 'protocol-number', 'any'),)),
               s.ServiceDecisions(parsed.sha256, selector_defaults=(s.SelectorDefaultDecision('0' * 64, 'protocol-number', 6),)),
               s.ServiceDecisions('0' * 64)]
    for answer in answers:
        with pytest.raises(NormalizationError) as caught:
            s.assess_protocol_services(parsed, selected_scope=BLUE, scope=scope(), decisions=answer)
        assert caught.value.code in ('stale_decision', 'invalid_decision')


@pytest.mark.parametrize('protocol', ['IP', 'ICMP', 'ICMP6'])
def test_transport_default_decisions_cannot_apply_to_nontransport_protocol(protocol):
    fields = f'set protocol {protocol}\n'
    parsed = parse_config(wrapped(table(entry(fields=fields))))
    answers = s.ServiceDecisions(parsed.sha256, disabled_transports=(s.DisabledTransportDecision(item_id(parsed), 'udp'),))
    with pytest.raises(NormalizationError) as caught:
        s.assess_protocol_services(parsed, selected_scope=BLUE, scope=scope(), decisions=answers)
    assert caught.value.code == 'invalid_decision'


def test_old_transport_entrypoint_keeps_unsupported_protocol_behavior():
    parsed = parse_config(wrapped(table(entry())))
    before = s.assess_services(parsed, selected_scope=BLUE, scope=scope())
    assert 'unsupported_protocol' in codes(before) and not before.resources
    assert len(s.assess_protocol_services(parsed, selected_scope=BLUE, scope=scope()).resources) == 1


def test_mixed_group_unions_keep_protocol_and_transport_distinctions():
    ports = 'set protocol TCP/UDP/SCTP\nset tcp-portrange 80:1-65535\nset udp-portrange 53:1-65535\nset sctp-portrange 1:1\n'
    groups = 'edit union\nset member nested TCPall Web Echo\nnext\nedit nested\nset member TCPall\nnext\n'
    text = wrapped(table(groups, True) + table(entry('TCPall', 'set protocol IP\nset protocol-number 6\n')
                   + entry('Web', ports) + entry('Echo', 'set protocol ICMP\nset icmptype 8\nset icmpcode 0\n')))
    result = assess(text)
    assert not result.blocked and [r.name for r in result.resources] == ['union', 'nested', 'TCPall', 'Web', 'Echo']
    assert [m.name for m in result.resources[0].members] == ['nested', 'TCPall', 'Web', 'Echo']
    assert result.resources[2].kind == 'ip_protocol' and result.resources[2].transports == ()
    assert result.resources[3].kind == 'service' and result.resources[4].kind == 'icmp'


def test_namespace_missing_builtin_and_cycles_never_flatten_or_fallback():
    address = 'config firewall address\nedit same\nset type ipmask\nset subnet 192.0.2.1 255.255.255.255\nnext\nend\n'
    missing = assess(wrapped(address + table('edit g\nset member same ALL\nnext\n', True)))
    assert 'missing_member' in codes(missing) and not missing.resources
    cyclic = assess(wrapped(table('edit a\nset member b\nnext\nedit b\nset member a\nnext\n', True)))
    assert 'cyclic_group_dependency' in codes(cyclic) and not cyclic.resources


@pytest.mark.parametrize('extra', ['set protocol-number 47\n', 'unset protocol-number\n', 'append helper auto\n',
                                   'set helper auto\n', 'set icmptype 8\n', 'set tcp-portrange 80:1-65535\n'])
def test_mutations_duplicates_incompatible_and_unknown_fields_block(extra):
    result = assess(wrapped(table(entry(fields='set protocol IP\nset protocol-number 47\n' + extra))))
    assert result.blocked and not result.resources


def test_metadata_scopes_exclusion_and_safe_repr_errors():
    source = table(entry('SECRET', 'set protocol ICMP\nset icmptype 8\nset icmpcode 0\nset comment synthetic\nset uuid synthetic\nset color 3\n'))
    parsed = parse_config(source)
    before = s.assess_protocol_services(parsed, selected_scope=BLUE, scope=scope())
    assert 'unresolved_scope' in codes(before) and not before.resources
    answers = s.ServiceDecisions(parsed.sha256, unscoped_binding=BLUE)
    result = s.assess_protocol_services(parsed, selected_scope=BLUE, scope=scope(), decisions=answers)
    resource = result.resources[0]
    assert result.items[0].source_scope == SourceScope('unresolved') and result.items[0].scope_provenance == 'operator'
    assert {f.name for f in result.items[0].fields if f.disposition == 'retained_metadata'} == {'comment', 'uuid', 'color'}
    for value in (result, resource, resource.icmp, resource.icmp.type, result.items[0]):
        assert 'SECRET' not in repr(value)
    assert not s.assess_protocol_services(parsed, selected_scope=BLUE, scope=scope(False), decisions=answers).resources
    invalid = scope()
    invalid['selected'].append('SECRET')
    with pytest.raises(NormalizationError) as caught:
        assess('', selection=invalid)
    assert 'SECRET' not in repr(caught.value) and caught.value.__context__ is None


def test_new_decisions_are_bounded(monkeypatch):
    parsed = parse_config(wrapped(table(entry(fields='set protocol IP\n'))))
    answers = s.ServiceDecisions(parsed.sha256, selector_defaults=(s.SelectorDefaultDecision(item_id(parsed), 'protocol-number', 47),))
    monkeypatch.setattr(s, 'MAX_DECISIONS', 0)
    with pytest.raises(NormalizationError) as caught:
        s.assess_protocol_services(parsed, selected_scope=BLUE, scope=scope(), decisions=answers)
    assert caught.value.code == 'assessment_limit'
