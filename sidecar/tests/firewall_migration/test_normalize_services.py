"""Synthetic source service declarations, never target payloads."""
import pytest

from ccie_sidecar.firewall_migration.fortios import parse_config
from ccie_sidecar.firewall_migration.normalize import SourceScope, NormalizationError
from ccie_sidecar.firewall_migration import services as s

BLUE = SourceScope('vdom', 'blue')
FEATURES = ('network_objects', 'service_objects', 'interfaces_zones', 'static_routes',
            'access_policies', 'nat', 'identity', 'inspection')


def scope(active=True, dependency=False):
    return dict(version=1, kind='scope', selected=['service_objects'] if active and not dependency else [],
                approved_dependencies=['service_objects'] if active and dependency else [],
                excluded=[f for f in FEATURES if f != 'service_objects' or not active])


def table(body, kind='custom'):
    return f'config firewall service {kind}\n{body}end\n'


def entry(name='web', fields='set protocol TCP/UDP/SCTP\nset tcp-portrange 80:1024-19999 80:40000-65535 443:1024-19999 443:40000-65535\nset udp-portrange 53:1024-65535\nset sctp-portrange 2905:1024-65535\n'):
    return f'edit "{name}"\n{fields}next\n'


def wrapped(text, vdom='blue'):
    return f'config vdom\nedit "{vdom}"\n{text}next\nend\n'


def assess(text, selection=None, decisions=None, selected=BLUE):
    return s.assess_services(parse_config(text), selected_scope=selected,
                             scope=scope() if selection is None else selection, decisions=decisions)


def codes(result):
    return {issue.code for issue in result.issues}


def sole_id(parsed):
    before = s.assess_services(parsed, selected_scope=BLUE, scope=scope())
    return next(item.item_id for item in before.items if item.key == 'web')


def test_explicit_transport_clauses_preserve_destination_source_and_order():
    result = assess(wrapped(table(entry())))
    assert not result.blocked and result.assessment_only
    resource = result.resources[0]
    assert resource.kind == 'service' and resource.name == 'web'
    tcp, udp, sctp = resource.transports
    assert (tcp.transport, udp.transport, sctp.transport) == ('tcp', 'udp', 'sctp')
    assert [(c.destination.first, c.destination.last, c.source.first, c.source.last) for c in tcp.clauses] == [
        (80, 80, 1024, 19999), (80, 80, 40000, 65535),
        (443, 443, 1024, 19999), (443, 443, 40000, 65535)]
    assert all(c.source_provenance == 'explicit' for c in tcp.clauses)
    assert result.source.source.startswith(b'config vdom')
    assert result.items[0].fields[1].node.tokens[1] == 'tcp-portrange'
    assert result.items[0].omitted_defaults == 'unknown'
    assert assess(wrapped(table(entry()))).resources[0].item_id == resource.item_id


@pytest.mark.parametrize('clause', ['1:1', '1-65535:0-65535', '65535:65535', '20-21:1024-2048'])
def test_closed_port_boundaries(clause):
    fields = f'set protocol TCP/UDP/SCTP\nset tcp-portrange {clause}\nset udp-portrange 53:1024-65535\nset sctp-portrange 2905:1024-65535\n'
    assert len(assess(wrapped(table(entry(fields=fields)))).resources) == 1


@pytest.mark.parametrize('clause', ['-1:1', '1:-1', '65536:1', '1:65536', '2-1:1', '1:2-1',
                                    '1:2:3', '1-', '-1-2', '1--2:1', 'x:1', '1:x',
                                    '1.5:1', '+80:1', '１:1', ':1', '1:', '1/2:1'])
def test_bad_numeric_clauses_never_normalize(clause):
    fields = f'set protocol TCP/UDP/SCTP\nset tcp-portrange {clause}\nset udp-portrange 53:1-65535\nset sctp-portrange 1:1\n'
    result = assess(wrapped(table(entry(fields=fields))))
    assert 'invalid_port_clause' in codes(result) and not result.resources and result.blocked


def test_omitted_protocol_source_and_transports_are_not_defaulted():
    parsed = parse_config(wrapped(table(entry(fields='set tcp-portrange 80\n'))))
    before = s.assess_services(parsed, selected_scope=BLUE, scope=scope())
    assert {'unknown_protocol', 'unknown_source_port', 'unknown_transport_default'} <= codes(before)
    assert not before.resources
    item_id = sole_id(parsed)
    answers = s.ServiceDecisions(parsed.sha256,
        protocols=(s.ProtocolDecision(item_id, 'TCP/UDP/SCTP'),),
        source_ports=(s.SourcePortDecision(item_id, 'tcp', 0, s.PortRange(1024, 65535)),),
        disabled_transports=(s.DisabledTransportDecision(item_id, 'udp'), s.DisabledTransportDecision(item_id, 'sctp')))
    after = s.assess_services(parsed, selected_scope=BLUE, scope=scope(), decisions=answers)
    assert not after.blocked and after.decisions == answers
    tcp, udp, sctp = after.resources[0].transports
    assert tcp.clauses[0].source == s.PortRange(1024, 65535)
    assert tcp.clauses[0].source_provenance == 'operator'
    assert not udp.enabled and not sctp.enabled
    assert udp.provenance == 'operator'
    assert any(f.name == 'protocol' and f.node is None and f.provenance == 'operator' for f in after.items[0].fields)


@pytest.mark.parametrize('zero', ['0', '0-0', '0:1-65535', '80:0', '0:0'])
def test_zero_only_semantics_require_answer(zero):
    fields = f'set protocol TCP/UDP/SCTP\nset tcp-portrange {zero}\nset udp-portrange 53:1-65535\nset sctp-portrange 1:1\n'
    result = assess(wrapped(table(entry(fields=fields))))
    assert 'unknown_zero_port' in codes(result) and not result.resources
    issue = next(issue for issue in result.issues if issue.code == 'unknown_zero_port')
    assert (issue.transport, issue.clause_index) == ('tcp', 0)


def test_zero_sentinel_disabled_only_by_explicit_source_bound_answer():
    parsed = parse_config(wrapped(table(entry(fields='set protocol TCP/UDP/SCTP\nset tcp-portrange 0\nset udp-portrange 53:1-65535\nset sctp-portrange 1:1\n'))))
    item_id = sole_id(parsed)
    answers = s.ServiceDecisions(parsed.sha256, zero_ports=(s.ZeroPortDecision(item_id, 'tcp', 0, 'disabled'),))
    result = s.assess_services(parsed, selected_scope=BLUE, scope=scope(), decisions=answers)
    assert not result.blocked and not result.resources[0].transports[0].enabled
    assert result.resources[0].transports[0].provenance == 'operator'


def test_literal_zero_answer_preserves_literal_port_zero():
    parsed = parse_config(wrapped(table(entry(fields='set protocol TCP/UDP/SCTP\nset tcp-portrange 80:0\nset udp-portrange 53:1-65535\nset sctp-portrange 1:1\n'))))
    item_id = sole_id(parsed)
    answers = s.ServiceDecisions(parsed.sha256, zero_ports=(s.ZeroPortDecision(item_id, 'tcp', 0, 'literal'),))
    result = s.assess_services(parsed, selected_scope=BLUE, scope=scope(), decisions=answers)
    assert result.resources[0].transports[0].clauses[0].source == s.PortRange(0, 0)


@pytest.mark.parametrize('fields', ['set protocol IP\nset protocol-number 47\n',
                                    'set protocol ICMP\nset icmptype 8\n', 'set protocol ICMP6\n',
                                    'set protocol UNKNOWN\n', 'set protocol TCP/UDP/SCTP extra\n'])
def test_unsupported_protocols_stay_blocked(fields):
    result = assess(wrapped(table(entry(fields=fields))))
    assert 'unsupported_protocol' in codes(result) and not result.resources


def test_forward_nested_groups_are_symbolic_and_exact_case():
    groups = 'edit outer\nset member inner Web\nnext\nedit inner\nset member Web\nnext\n'
    result = assess(wrapped(table(groups, 'group') + table(entry('Web'))))
    assert not result.blocked
    assert [r.name for r in result.resources] == ['outer', 'inner', 'Web']
    assert [m.name for m in result.resources[0].members] == ['inner', 'Web']
    assert len(result.resources[0].members) == 2
    assert result.resources[0].transports == ()


@pytest.mark.parametrize('member', ['missing', 'ALL', 'web'])
def test_missing_builtin_and_case_mismatch_are_not_any(member):
    result = assess(wrapped(table(f'edit g\nset member {member}\nnext\n', 'group') + table(entry('Web'))))
    assert 'missing_member' in codes(result)
    assert [r.name for r in result.resources] == ['Web']


def test_service_and_address_namespaces_are_independent():
    text = wrapped('config firewall address\nedit same\nset type ipmask\nset subnet 192.0.2.1 255.255.255.255\nnext\nend\n'
                   + table(entry('same')) + table('edit g\nset member same\nnext\n', 'group'))
    result = assess(text)
    assert not result.blocked and [r.name for r in result.resources] == ['same', 'g']
    assert {t.feature for t in result.tables} >= {'network_objects', 'service_objects'}


def test_duplicates_cycles_and_invalid_children_propagate():
    duplicate = assess(wrapped(table(entry('same') + entry('same')) + table('edit g\nset member same\nnext\n', 'group')))
    assert {'duplicate_name', 'ambiguous_member'} <= codes(duplicate) and not duplicate.resources
    cycle = assess(wrapped(table('edit a\nset member b\nnext\nedit b\nset member a\nnext\nedit c\nset member a\nnext\n', 'group')))
    assert 'cyclic_group_dependency' in codes(cycle) and not cycle.resources
    child = assess(wrapped(table(entry('bad', 'set protocol ICMP\n')) + table('edit g\nset member bad\nnext\n', 'group')))
    assert 'blocked_member' in codes(child) and not child.resources


def test_deep_group_chain_is_not_recursive_or_flattened():
    groups = ''.join(f'edit g{i}\nset member g{i+1}\nnext\n' for i in range(1050))
    groups += 'edit g1050\nset member Web\nnext\n'
    result = assess(wrapped(table(groups, 'group') + table(entry('Web'))))
    assert len(result.resources) == 1052 and not result.blocked
    assert sum(len(r.members) for r in result.resources) == 1051


def test_excluded_and_dependency_scopes_retain_whole_inventory():
    text = wrapped(table(entry()) + 'config vpn mystery\nedit SECRET\nset future value\nnext\nend\n')
    excluded = assess(text, selection=scope(False))
    assert not excluded.resources and not excluded.blocked
    assert any(item.key == 'SECRET' for item in excluded.items)
    assert next(i for i in excluded.items if i.key == 'web').disposition == 'not_selected'
    included = assess(text, selection=scope(dependency=True))
    assert len(included.resources) == 1
    assert included.selection.approved_dependencies == ('service_objects',)


def test_unscoped_and_global_are_never_implicitly_vdom():
    parsed = parse_config(table(entry()))
    before = s.assess_services(parsed, selected_scope=BLUE, scope=scope())
    assert 'unresolved_scope' in codes(before) and not before.resources
    answers = s.ServiceDecisions(parsed.sha256, unscoped_binding=BLUE)
    after = s.assess_services(parsed, selected_scope=BLUE, scope=scope(), decisions=answers)
    assert len(after.resources) == 1
    assert after.items[0].source_scope == SourceScope('unresolved')
    assert after.items[0].scope_provenance == 'operator'
    global_text = 'config global\n' + table(entry()) + 'end\n'
    assert not assess(global_text).resources
    assert len(assess(global_text, selected=SourceScope('global')).resources) == 1


@pytest.mark.parametrize('extra', ['unset tcp-portrange\n', 'append udp-portrange 99\n',
                                   'set tcp-portrange 80:1024-65535\n', 'set helper auto\n',
                                   'set protocol TCP/UDP/SCTP\n'])
def test_duplicate_and_unknown_material_fields_block(extra):
    base = 'set protocol TCP/UDP/SCTP\nset tcp-portrange 80:1024-65535\nset udp-portrange 53:1-65535\nset sctp-portrange 1:1\n'
    result = assess(wrapped(table(entry(fields=base + extra))))
    assert result.blocked and not result.resources


def test_metadata_and_scope_mutations_accounted():
    base = 'set protocol TCP/UDP/SCTP\nset tcp-portrange 80:1024-65535\nset udp-portrange 53:1-65535\nset sctp-portrange 1:1\n'
    result = assess(wrapped(table(entry(fields=base + 'set comment synthetic\nset uuid synthetic\nset color 3\n'))))
    assert {f.name for f in result.items[0].fields if f.disposition == 'retained_metadata'} == {'comment', 'uuid', 'color'}
    for text in (wrapped(table(entry() + 'rename web to renamed\n')), 'rename blue to red\n' + wrapped(table(entry()))):
        blocked = assess(text)
        assert blocked.blocked and not blocked.resources


def test_source_bound_decisions_reject_stale_unknown_and_explicit_override():
    parsed = parse_config(wrapped(table(entry())))
    item_id = sole_id(parsed)
    answers = [s.ServiceDecisions('0' * 64),
               s.ServiceDecisions(parsed.sha256, protocols=(s.ProtocolDecision('0' * 64, 'TCP/UDP/SCTP'),)),
               s.ServiceDecisions(parsed.sha256, protocols=(s.ProtocolDecision(item_id, 'TCP/UDP/SCTP'),)),
               s.ServiceDecisions(parsed.sha256, source_ports=(s.SourcePortDecision(item_id, 'tcp', 0, s.PortRange(1, 65535)),)),
               s.ServiceDecisions(parsed.sha256, disabled_transports=(s.DisabledTransportDecision(item_id, 'udp'),)),
               s.ServiceDecisions(parsed.sha256, zero_ports=(s.ZeroPortDecision(item_id, 'tcp', 0, 'disabled'),))]
    for answer in answers:
        with pytest.raises(NormalizationError) as caught:
            s.assess_services(parsed, selected_scope=BLUE, scope=scope(), decisions=answer)
        assert caught.value.code in ('stale_decision', 'invalid_decision')
        assert caught.value.__context__ is None


@pytest.mark.parametrize('first,last', [(True, 80), (1.0, 80), (1, False), (-1, 80), (1, 65536), (80, 1)])
def test_operator_port_answers_reject_bool_float_and_bad_bounds(first, last):
    parsed = parse_config(wrapped(table(entry(fields='set protocol TCP/UDP/SCTP\nset tcp-portrange 80\n'))))
    answer = s.ServiceDecisions(parsed.sha256, source_ports=(s.SourcePortDecision(sole_id(parsed), 'tcp', 0, s.PortRange(first, last)),))
    with pytest.raises(NormalizationError) as caught:
        s.assess_services(parsed, selected_scope=BLUE, scope=scope(), decisions=answer)
    assert caught.value.code == 'invalid_decision'


def test_empty_service_after_operator_disabled_answers_is_not_any():
    parsed = parse_config(wrapped(table(entry(fields='set protocol TCP/UDP/SCTP\n'))))
    item_id = sole_id(parsed)
    answers = s.ServiceDecisions(parsed.sha256, disabled_transports=tuple(s.DisabledTransportDecision(item_id, t) for t in ('tcp', 'udp', 'sctp')))
    result = s.assess_services(parsed, selected_scope=BLUE, scope=scope(), decisions=answers)
    assert 'empty_service' in codes(result) and not result.resources


@pytest.mark.parametrize('name,cap', [('MAX_PORT_CLAUSES', 1), ('MAX_REFERENCES', 1), ('MAX_DECISIONS', 0)])
def test_fixed_service_bounds(monkeypatch, name, cap):
    monkeypatch.setattr(s, name, cap)
    parsed = parse_config(wrapped(table(entry()) + table('edit g\nset member web web\nnext\n', 'group')))
    answers = s.ServiceDecisions(parsed.sha256, unscoped_binding=BLUE) if name == 'MAX_DECISIONS' else None
    with pytest.raises(NormalizationError) as caught:
        s.assess_services(parsed, selected_scope=BLUE, scope=scope(), decisions=answers)
    assert caught.value.code == 'assessment_limit'


def test_each_omitted_source_clause_needs_its_own_answer():
    parsed = parse_config(wrapped(table(entry(fields='set protocol TCP/UDP/SCTP\nset tcp-portrange 80 443\nset udp-portrange 53:1-65535\nset sctp-portrange 1:1\n'))))
    item_id = sole_id(parsed)
    answers = s.ServiceDecisions(parsed.sha256, source_ports=(s.SourcePortDecision(item_id, 'tcp', 0, s.PortRange(1, 65535)),))
    result = s.assess_services(parsed, selected_scope=BLUE, scope=scope(), decisions=answers)
    assert not result.resources
    assert [(i.transport, i.clause_index) for i in result.issues if i.code == 'unknown_source_port'] == [('tcp', 1)]


@pytest.mark.parametrize('clause', ['80:0', '0 80:1', '0:1'])
def test_zero_disabled_answer_cannot_erase_explicit_source_or_other_clauses(clause):
    parsed = parse_config(wrapped(table(entry(fields=f'set protocol TCP/UDP/SCTP\nset tcp-portrange {clause}\n'))))
    answers = s.ServiceDecisions(parsed.sha256, zero_ports=(s.ZeroPortDecision(sole_id(parsed), 'tcp', 0, 'disabled'),))
    with pytest.raises(NormalizationError) as caught:
        s.assess_services(parsed, selected_scope=BLUE, scope=scope(), decisions=answers)
    assert caught.value.code == 'invalid_decision'


@pytest.mark.parametrize('index', [True, 0.0, -1, 99])
def test_source_answer_index_is_exact_bounded_integer(index):
    parsed = parse_config(wrapped(table(entry(fields='set tcp-portrange 80\n'))))
    answer = s.SourcePortDecision(sole_id(parsed), 'tcp', index, s.PortRange(1, 65535))
    with pytest.raises(NormalizationError) as caught:
        s.assess_services(parsed, selected_scope=BLUE, scope=scope(), decisions=s.ServiceDecisions(parsed.sha256, source_ports=(answer,)))
    assert caught.value.code == 'invalid_decision'


def test_duplicate_default_answers_and_conflicting_zero_answers_reject():
    parsed = parse_config(wrapped(table(entry(fields='set tcp-portrange 0\n'))))
    item_id = sole_id(parsed)
    protocol = s.ProtocolDecision(item_id, 'TCP/UDP/SCTP')
    answers = [s.ServiceDecisions(parsed.sha256, protocols=(protocol, protocol)),
               s.ServiceDecisions(parsed.sha256,
                   source_ports=(s.SourcePortDecision(item_id, 'tcp', 0, s.PortRange(1, 65535)),),
                   zero_ports=(s.ZeroPortDecision(item_id, 'tcp', 0, 'disabled'),))]
    for answer in answers:
        with pytest.raises(NormalizationError) as caught:
            s.assess_services(parsed, selected_scope=BLUE, scope=scope(), decisions=answer)
        assert caught.value.code == 'invalid_decision'


def test_unknown_protocol_and_transport_decisions_are_rejected():
    parsed = parse_config(wrapped(table(entry(fields='set tcp-portrange 80\n'))))
    item_id = sole_id(parsed)
    for answer in (s.ServiceDecisions(parsed.sha256, protocols=(s.ProtocolDecision(item_id, 'IP'),)),
                   s.ServiceDecisions(parsed.sha256, disabled_transports=(s.DisabledTransportDecision(item_id, 'SECRET'),))):
        with pytest.raises(NormalizationError) as caught:
            s.assess_services(parsed, selected_scope=BLUE, scope=scope(), decisions=answer)
        assert caught.value.code == 'invalid_decision'
        assert 'SECRET' not in repr(caught.value)


def test_private_reprs_and_safe_scope_errors():
    result = assess(wrapped(table(entry('SECRET'))))
    resource = result.resources[0]
    for value in (result, resource, resource.transports[0], resource.transports[0].clauses[0],
                  result.items[0], result.items[0].fields[0], s.PortRange(123, 456)):
        assert 'SECRET' not in repr(value)
    invalid = scope()
    invalid['selected'].append('SECRET')
    with pytest.raises(NormalizationError) as caught:
        assess('', selection=invalid)
    assert 'SECRET' not in str(caught.value) + repr(caught.value)
    assert caught.value.__context__ is None
