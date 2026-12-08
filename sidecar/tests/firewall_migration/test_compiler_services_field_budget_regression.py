"""All source grammar occurrences are budgeted before service assessment."""
import socket

import pytest

from ccie_sidecar.firewall_migration import compiler as c
from ccie_sidecar.firewall_migration.fortios import parse_config
from ccie_sidecar.firewall_migration.normalize import SourceScope
from ccie_sidecar.firewall_migration.services import (
    DisabledTransportDecision, ServiceDecisions, assess_protocol_services,
)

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


def source(fields='', table_fields='', root_fields=''):
    return parse_config('config global\n' + root_fields +
        'config firewall service custom\n' + table_fields +
        ' edit s\n set protocol TCP/UDP/SCTP\n set tcp-portrange 80:1000\n' +
        fields + ' next\nend\nend\n')


def compile(parsed, decisions=None):
    return c.compile_service_objects(parsed, selected_scope=GLOBAL, scope=SCOPE, decisions=decisions)


def bomb(*args, **kwargs):
    pytest.fail('assessor allocated before grammar budget rejection')


@pytest.mark.parametrize('location,statement', [
    ('fields', ' set comment PRIVATECOMMENT\n'),
    ('fields', ' set private-selector PRIVATESECRET\n'),
    ('fields', ' unset comment\n'),
    ('fields', ' append comment PRIVATECOMMENT\n'),
    ('table_fields', ' set comment PRIVATECOMMENT\n'),
    ('root_fields', ' delete PRIVATESECRET\n'),
])
@pytest.mark.parametrize('budget', ['MAX_ISSUES', 'MAX_RECORD_BYTES'])
def test_all_field_and_mutation_occurrences_rejected_before_assessor(monkeypatch, location, statement, budget):
    parsed = source(**{location: statement * 30})
    # Existing port/header accounting fits; repeated non-selector grammar
    # previously reached the assessor and allocated duplicate issues unchecked.
    monkeypatch.setattr(c, budget, 16 if budget == 'MAX_ISSUES' else 16_384)
    monkeypatch.setattr(c._services, 'assess_protocol_services', bomb)
    with pytest.raises(c.CompilationError, match='compiler_limit'):
        compile(parsed)


def test_combined_grammar_and_port_issue_allowance_checked_before_assessor(monkeypatch):
    parsed = source(' set comment x\n' * 3)
    monkeypatch.setattr(c, 'MAX_ISSUES', 16)
    monkeypatch.setattr(c._services, 'assess_protocol_services', bomb)
    with pytest.raises(c.CompilationError, match='compiler_limit'):
        compile(parsed)


def test_repeated_empty_tables_budgeted_before_assessor(monkeypatch):
    parsed = parse_config('config global\n' + 'config firewall service custom\nend\n' * 30 + 'end\n')
    monkeypatch.setattr(c, 'MAX_ISSUES', 16)
    monkeypatch.setattr(c._services, 'assess_protocol_services', bomb)
    with pytest.raises(c.CompilationError, match='compiler_limit'):
        compile(parsed)


def test_below_cap_valid_service_still_admitted(monkeypatch):
    parsed = source(' set comment PRIVATECOMMENT\n')
    item, = assess_protocol_services(parsed, selected_scope=GLOBAL, scope=SCOPE).items
    decisions = ServiceDecisions(parsed.sha256, disabled_transports=tuple(
        DisabledTransportDecision(item.item_id, t) for t in ('udp', 'sctp')))
    monkeypatch.setattr(c, 'MAX_ISSUES', 128)
    monkeypatch.setattr(c, 'MAX_RECORD_BYTES', 65_536)
    draft = compile(parsed, decisions)
    record, = draft.records
    assert not draft.blocked and record.admitted
    assert record.components[0].source_body.to_dict()['port'] == '1000'
    assert record.components[0].destination_body.to_dict()['port'] == '80'
    assert 'PRIVATECOMMENT' not in repr(draft)
