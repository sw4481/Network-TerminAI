"""Synthetic offline service candidates; no target calls."""
from dataclasses import FrozenInstanceError, replace
import socket
import pytest
from ccie_sidecar.firewall_migration import compiler as c
from ccie_sidecar.firewall_migration.fortios import parse_config
from ccie_sidecar.firewall_migration.normalize import SourceScope
from ccie_sidecar.firewall_migration.services import ServiceDecisions, DisabledTransportDecision

GLOBAL = SourceScope('global')
FEATURES = ('network_objects', 'service_objects', 'interfaces_zones', 'static_routes', 'access_policies', 'nat', 'identity', 'inspection')
SCOPE = dict(version=1, kind='scope', selected=['service_objects'], excluded=[x for x in FEATURES if x != 'service_objects'], approved_dependencies=[])

@pytest.fixture(autouse=True)
def offline(monkeypatch):
    def deny(*a, **k):
        raise AssertionError('network denied')
    for name in ('socket', 'create_connection', 'getaddrinfo'):
        monkeypatch.setattr(socket, name, deny)

def service(ports='80:1000 443:2000', extra='', protocol='TCP/UDP/SCTP'):
    return f'config firewall service custom\n edit private_service\n set protocol {protocol}\n set tcp-portrange {ports}\n{extra} next\nend\n'

def run(text=None, **kwargs):
    p = parse_config('config global\n' + (service() if text is None else text) + 'end\n')
    # Discover source identity using the existing assessor, not compiler internals.
    from ccie_sidecar.firewall_migration.services import assess_protocol_services
    a = assess_protocol_services(p, selected_scope=GLOBAL, scope=SCOPE)
    chosen = [i for i in a.items if i.key == 'private_service']
    decisions = ServiceDecisions(p.sha256, disabled_transports=tuple(
        DisabledTransportDecision(i.item_id, t) for i in chosen for t in ('tcp', 'udp', 'sctp')
        if not any(f.name == t + '-portrange' and f.node is not None for f in i.fields)))
    return c.compile_service_objects(p, selected_scope=GLOBAL, scope=SCOPE, decisions=kwargs.pop('decisions', decisions), **kwargs)

def test_exact_pairs_and_roles_no_cross_product():
    d = run()
    assert not d.blocked
    r, = d.records
    assert r.admitted and len(r.components) == 2
    assert [(x.transport, x.clause.source.first, x.clause.destination.first, x.clause.clause_index) for x in r.components] == [('tcp',1000,80,0), ('tcp',2000,443,1)]
    assert [(x.source_body.to_dict()['port'], x.destination_body.to_dict()['port']) for x in r.components] == [('1000','80'),('2000','443')]
    assert len({b.name for x in r.components for b in (x.source_body,x.destination_body)}) == 4
    assert all(x.source_body.to_dict()['protocol'] == 'TCP' for x in r.components)
    assert not any((d.runnable,d.target_verified,d.full_schema_validated,d.approval,r.post_ready))
    with pytest.raises((FrozenInstanceError,AttributeError)):
        d.runnable = True

@pytest.mark.parametrize('ports', ['80:1000 443:2000-2001','80','0:1000','80:0','80:1-65535'])
def test_whole_service_blocks(ports):
    d = run(service(ports))
    assert d.blocked and not d.records[0].admitted
    assert all(x.source_body is None and x.destination_body is None for x in d.records[0].components)

def test_groups_symbolic_and_incomplete_child_blocks_parent():
    g = 'config firewall service group\n edit g\n set member private_service\n next\nend\n'
    d = run(g + service())
    assert d.records[0].status == 'candidate_template'
    assert d.records[0].dependencies[0].source_id == d.records[1].source_id
    assert not d.records[0].post_ready
    assert run(g + service('80')).records[0].status.startswith('blocked')
    nested = g.replace('edit g','edit parent').replace('member private_service','member g')
    assert run(nested+g+service()).records[0].status.startswith('blocked')

@pytest.mark.parametrize('protocol,extra', [('IP',' set protocol-number 47\n'),('ICMP',' set icmptype 8\n set icmpcode 0\n'),('ICMP6',' set icmptype 128\n set icmpcode 0\n'),('IP6','')])
def test_nontransport_never_tcp(protocol,extra):
    text = service(extra=extra,protocol=protocol).replace(' set tcp-portrange 80:1000 443:2000\n','')
    d = run(text,decisions=None)
    assert d.blocked and not d.records[0].admitted
    assert d.records[0].source_type in ('ip_protocol','icmp','icmp6','unsupported')
    assert not any(x.source_body for x in d.records[0].components)

def test_reparse_staleness_and_binding():
    p = parse_config('config global\n'+service()+'end\n')
    with pytest.raises(c.CompilationError,match='stale_decision'):
        c.compile_service_objects(p,selected_scope=GLOBAL,scope=SCOPE,decisions=ServiceDecisions('0'*64))
    with pytest.raises(c.CompilationError,match='scope_binding'):
        c.compile_service_objects(p,selected_scope=GLOBAL,scope=SCOPE,decisions=ServiceDecisions(p.sha256,SourceScope('vdom','other')))
    with pytest.raises(c.CompilationError,match='source_hash'):
        c.compile_service_objects(replace(p,sha256='0'*64),selected_scope=GLOBAL,scope=SCOPE)
    assert c.compile_service_objects(replace(p,nodes=()),selected_scope=GLOBAL,scope=SCOPE).records
    assert run().fingerprint != run(decisions=None).fingerprint

def test_generated_budget_before_names_and_privacy(monkeypatch):
    monkeypatch.setattr(c,'MAX_CANDIDATES',3)
    monkeypatch.setattr(c,'_name_digest',lambda _: pytest.fail('allocated before fanout bound'))
    with pytest.raises(c.CompilationError,match='compiler_limit'):
        run()

def test_unknown_secrets_not_retained_and_collisions_block(monkeypatch):
    d = run(service(extra=' set private-key SUPERSECRET\n set comment PRIVATECOMMENT\n'))
    assert d.blocked and 'SUPERSECRET' not in str(d) and 'PRIVATECOMMENT' not in str(d)
    from dataclasses import fields,is_dataclass
    def walk(x):
        yield x
        if is_dataclass(x):
            for f in fields(x): yield from walk(getattr(x,f.name))
        elif isinstance(x,tuple):
            for y in x: yield from walk(y)
    assert not any(isinstance(x,bytes) or type(x).__name__ in ('Node','ParsedConfig') or isinstance(x,str) and ('SUPERSECRET' in x or 'PRIVATECOMMENT' in x) for x in walk(d))
    monkeypatch.setattr(c,'_name_digest',lambda _: '0'*24)
    assert run().blocked

def test_udp_and_sctp_are_distinct_and_all_components_retained():
    d = run(service(extra=' set udp-portrange 53:3000\n'))
    assert not d.blocked
    assert [x.transport for x in d.records[0].components] == ['tcp', 'tcp', 'udp']
    assert d.records[0].components[-1].source_body.to_dict()['protocol'] == 'UDP'
    blocked = run(service(extra=' set sctp-portrange 99:4000\n'))
    assert blocked.blocked and len(blocked.records[0].components) == 3
    assert blocked.records[0].components[-1].transport == 'sctp'
    assert all(x.source_body is None for x in blocked.records[0].components)


def test_unresolved_and_invalid_operands_retained_without_raw_text():
    r = run(service('80:1000 443 badSECRET')).records[0]
    assert len(r.operands) == 3
    assert [(x.transport, x.clause_index) for x in r.operands] == [('tcp', 0), ('tcp', 1), ('tcp', 2)]
    assert r.operands[1].destination.first == 443 and r.operands[1].source is None
    assert r.operands[2].destination is None and r.operands[2].source is None
    assert not r.admitted


def test_operator_source_port_not_explicit_candidate():
    from ccie_sidecar.firewall_migration.services import assess_protocol_services, SourcePortDecision, PortRange
    p = parse_config('config global\n'+service('80')+'end\n')
    item, = assess_protocol_services(p,selected_scope=GLOBAL,scope=SCOPE).items
    decisions = ServiceDecisions(p.sha256, source_ports=(SourcePortDecision(item.item_id,'tcp',0,PortRange(1000,1000)),),
        disabled_transports=tuple(DisabledTransportDecision(item.item_id,t) for t in ('udp','sctp')))
    d = c.compile_service_objects(p,selected_scope=GLOBAL,scope=SCOPE,decisions=decisions)
    assert d.blocked and not d.records[0].admitted
    assert d.records[0].components[0].clause.source_provenance == 'operator'


@pytest.mark.parametrize('cap',['MAX_RECORDS','MAX_REFERENCES','MAX_NAME_BYTES','MAX_RECORD_BYTES','MAX_ISSUES'])
def test_limits_owned(monkeypatch,cap):
    monkeypatch.setattr(c,cap,0)
    text = service('80') + 'config firewall service group\n edit g\n set member private_service\n next\nend\n'
    with pytest.raises(c.CompilationError,match='compiler_limit'):
        run(text)


def test_scope_and_empty_inventory_not_false_clear():
    p = parse_config('config global\n'+service()+'end\n')
    with pytest.raises(c.CompilationError,match='services_only_scope'):
        c.compile_service_objects(p,selected_scope=GLOBAL,scope=dict(SCOPE,selected=['service_objects','nat'],excluded=[x for x in FEATURES if x not in ('service_objects','nat')]))
    assert run('').blocked
    assert run('config firewall service mystery\nend\n').blocked
    unscoped = parse_config(service())
    assert c.compile_service_objects(unscoped,selected_scope=GLOBAL,scope=SCOPE).blocked
    assert run(decisions=None).blocked


def test_fanout_rejected_before_assessor_allocates(monkeypatch):
    p = parse_config('config global\n'+service()+'end\n')
    monkeypatch.setattr(c,'MAX_CANDIDATES',3)
    monkeypatch.setattr(c._services,'assess_protocol_services',lambda *a,**k: pytest.fail('assessment before bound'))
    with pytest.raises(c.CompilationError,match='compiler_limit'):
        c.compile_service_objects(p,selected_scope=GLOBAL,scope=SCOPE)


def test_frozen_components_fresh_body_dictionary_and_determinism():
    d = run()
    assert d == run()
    r, = d.records
    p = r.components[0]
    body = p.source_body.to_dict()
    body['port'] = '65535'
    assert p.source_body.to_dict()['port'] == '1000'
    with pytest.raises((FrozenInstanceError,AttributeError)):
        p.clause.source.first = 999
    with pytest.raises(ValueError):
        replace(d,approval=True)
    assert run(service('80:1000')).fingerprint != d.fingerprint


def test_duplicate_mutation_and_missing_groups_never_partial():
    g = 'config firewall service group\n edit g\n set member private_service absent\n append member another\n next\nend\n'
    d = run(g+service())
    assert d.blocked and not d.records[0].admitted
    assert [x.symbol for x in d.records[0].dependencies] == ['private_service','absent','another']
    bad = run(service().replace(' next',' set tcp-portrange 90:3000\n next'))
    assert bad.blocked and len(bad.records[0].operands) == 3


def test_zero_and_interval_decisions_still_target_blocked():
    from ccie_sidecar.firewall_migration.services import assess_protocol_services, ZeroPortDecision
    p = parse_config('config global\n'+service('0:1000')+'end\n')
    item, = assess_protocol_services(p,selected_scope=GLOBAL,scope=SCOPE).items
    decisions = ServiceDecisions(p.sha256,zero_ports=(ZeroPortDecision(item.item_id,'tcp',0,'literal'),),
        disabled_transports=tuple(DisabledTransportDecision(item.item_id,t) for t in ('udp','sctp')))
    d = c.compile_service_objects(p,selected_scope=GLOBAL,scope=SCOPE,decisions=decisions)
    assert d.blocked and d.records[0].components[0].clause.zero_provenance == 'operator'
    assert 'zero_port_unverified' in d.records[0].reasons


def test_disabled_zero_sentinel_is_not_target_evidence():
    from ccie_sidecar.firewall_migration.services import assess_protocol_services, ZeroPortDecision
    p = parse_config('config global\n'+service(extra=' set udp-portrange 0\n')+'end\n')
    item, = assess_protocol_services(p,selected_scope=GLOBAL,scope=SCOPE).items
    decisions = ServiceDecisions(p.sha256,zero_ports=(ZeroPortDecision(item.item_id,'udp',0,'disabled'),),
        disabled_transports=(DisabledTransportDecision(item.item_id,'sctp'),))
    d = c.compile_service_objects(p,selected_scope=GLOBAL,scope=SCOPE,decisions=decisions)
    assert d.blocked and not d.records[0].admitted
    assert len(d.records[0].operands) == 3


def test_address_api_unchanged():
    scope = dict(SCOPE,selected=['network_objects'],excluded=[x for x in FEATURES if x != 'network_objects'])
    p = parse_config('config global\nconfig firewall address\n edit h\n set type ipmask\n set subnet 192.0.2.1 255.255.255.255\n next\nend\nend\n')
    d = c.compile_ipv4_objects(p,selected_scope=GLOBAL,scope=scope)
    assert d.records[0].body.to_dict()['type'] == 'Host'
