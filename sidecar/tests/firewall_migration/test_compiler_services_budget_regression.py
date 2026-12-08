"""Selector retention is bounded before service assessment/output allocation."""
import socket

import pytest

from ccie_sidecar.firewall_migration import compiler as c
from ccie_sidecar.firewall_migration.fortios import parse_config
from ccie_sidecar.firewall_migration.normalize import SourceScope

FEATURES = ('network_objects', 'service_objects', 'interfaces_zones', 'static_routes',
            'access_policies', 'nat', 'identity', 'inspection')
SCOPE = dict(version=1, kind='scope', selected=['service_objects'],
             excluded=[x for x in FEATURES if x != 'service_objects'], approved_dependencies=[])
GLOBAL = SourceScope('global')


@pytest.fixture(autouse=True)
def offline(monkeypatch):
    def deny(*args, **kwargs):
        raise AssertionError('network denied')
    for name in ('socket', 'create_connection', 'getaddrinfo'):
        monkeypatch.setattr(socket, name, deny)


def source(fields, group=False):
    text = ('config global\nconfig firewall service custom\n edit s\n'
            ' set protocol ICMP\n' + fields + ' next\nend\n')
    if group:
        text += 'config firewall service group\n edit g\n set member s\n next\nend\n'
    return parse_config(text + 'end\n')


def compile(parsed):
    return c.compile_service_objects(parsed, selected_scope=GLOBAL, scope=SCOPE)


def bomb(*args, **kwargs):
    pytest.fail('assessor allocated before selector preflight rejection')


@pytest.mark.parametrize('field', ['protocol-number', 'icmptype', 'icmpcode'])
def test_repeated_selector_occurrences_count_before_assessor(monkeypatch, field):
    parsed = source(f' set {field} 8\n' * 3)
    monkeypatch.setattr(c, 'MAX_RECORDS', 2)
    monkeypatch.setattr(c._services, 'assess_protocol_services', bomb)
    with pytest.raises(c.CompilationError, match='compiler_limit'):
        compile(parsed)


def test_combined_selectors_ports_and_references_count_before_assessor(monkeypatch):
    parsed = source(' set icmptype 8\n set tcp-portrange 80:1000\n', group=True)
    # Two edits fit, as do each individual category, but three retained
    # component/selector/reference occurrences do not fit the shared count cap.
    monkeypatch.setattr(c, 'MAX_RECORDS', 2)
    monkeypatch.setattr(c._services, 'assess_protocol_services', bomb)
    with pytest.raises(c.CompilationError, match='compiler_limit'):
        compile(parsed)


@pytest.mark.parametrize('mixed', [False, True])
def test_selector_retained_bytes_charged_before_assessor(monkeypatch, mixed):
    fields = ' set icmptype 8\n' * 3
    if mixed:
        fields += ' set tcp-portrange 80:1000\n'
    parsed = source(fields, group=mixed)
    # Existing accounting covers source identity, two role bodies per clause,
    # possible headers and references, but previously charged no selector tuples.
    prior_charge = c._preflight(parsed) + (3584 if mixed else 256)
    monkeypatch.setattr(c, 'MAX_RECORD_BYTES', prior_charge + 256)
    monkeypatch.setattr(c._services, 'assess_protocol_services', bomb)
    with pytest.raises(c.CompilationError, match='compiler_limit'):
        compile(parsed)


def transport_source(fields):
    return parse_config('config global\nconfig firewall service custom\n edit s\n'
                        ' set protocol TCP/UDP/SCTP\n' + fields + ' next\nend\nend\n')


def test_duplicate_transport_fields_keep_every_typed_pair_without_bodies():
    draft = compile(transport_source(' set tcp-portrange 80:1000\n set tcp-portrange 90:2000\n'))
    record, = draft.records
    assert draft.blocked and not record.admitted
    assert [(p.transport, p.clause.destination.first, p.clause.source.first)
            for p in record.components] == [('tcp', 80, 1000), ('tcp', 90, 2000)]
    assert all(p.source_body is None and p.destination_body is None for p in record.components)
    assert len(record.operands) == 2


@pytest.mark.parametrize('mutation', ['', ' set unsupported PRIVATESECRET\n'])
def test_transport_components_follow_source_field_order_and_exact_pairs(mutation):
    from ccie_sidecar.firewall_migration.services import (ServiceDecisions,
        DisabledTransportDecision, assess_protocol_services)
    parsed = transport_source(' set udp-portrange 53:3000 123:4000\n'
                              ' set tcp-portrange 80:1000\n' + mutation)
    item, = assess_protocol_services(parsed, selected_scope=GLOBAL, scope=SCOPE).items
    decisions = ServiceDecisions(parsed.sha256,
        disabled_transports=(DisabledTransportDecision(item.item_id, 'sctp'),))
    draft = c.compile_service_objects(parsed, selected_scope=GLOBAL, scope=SCOPE, decisions=decisions)
    record, = draft.records
    assert [(p.transport, p.clause.destination.first, p.clause.source.first, p.clause.clause_index)
            for p in record.components] == [('udp', 53, 3000, 0), ('udp', 123, 4000, 1), ('tcp', 80, 1000, 0)]
    if mutation:
        assert draft.blocked and not record.admitted
        assert all(p.source_body is None and p.destination_body is None for p in record.components)
    else:
        assert not draft.blocked and record.admitted
        assert [(p.source_body.to_dict()['port'], p.destination_body.to_dict()['port'])
                for p in record.components] == [('3000', '53'), ('4000', '123'), ('1000', '80')]


def test_mutated_transport_occurrence_stays_typed_but_never_admitted():
    draft = compile(transport_source(' set tcp-portrange 80:1000\n append tcp-portrange 90:2000\n'))
    record, = draft.records
    assert draft.blocked and not record.admitted
    assert [(p.clause.destination.first, p.clause.source.first) for p in record.components] == [(80, 1000), (90, 2000)]
    assert [p.clause.source_provenance for p in record.components] == ['explicit', 'unresolved_mutation']
    assert [p.field_index for p in record.components] == [1, 2]
    assert [p.clause.field_span for p in record.components] == [p.span for p in record.operands]
    assert all(p.source_body is None and p.destination_body is None for p in record.components)


def test_below_cap_repeated_selectors_remain_blocked_and_accounted(monkeypatch):
    monkeypatch.setattr(c, 'MAX_RECORDS', 3)
    draft = compile(source(' set icmptype 8\n' * 3))
    record, = draft.records
    assert draft.blocked and not record.admitted
    assert [x[:2] for x in record.selectors] == [('icmptype', 8)] * 3
    assert len({x[2] for x in record.selectors}) == 3


def test_below_combined_cap_preserves_all_occurrences(monkeypatch):
    monkeypatch.setattr(c, 'MAX_RECORDS', 3)
    draft = compile(source(' set icmptype 8\n set tcp-portrange 80:1000\n', group=True))
    service, group = draft.records
    assert draft.blocked and not service.admitted and not group.admitted
    assert len(service.selectors) == len(service.operands) == len(group.dependencies) == 1
    assert service.selectors[0][:2] == ('icmptype', 8)
    assert service.operands[0].source.first == 1000
    assert service.operands[0].destination.first == 80
    assert group.dependencies[0].source_id == service.source_id
