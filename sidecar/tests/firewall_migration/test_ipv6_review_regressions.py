"""Cross-family unresolved-scope regressions; synthetic source only."""
import hashlib

import pytest

from ccie_sidecar.firewall_migration.fortios import parse_config
from ccie_sidecar.firewall_migration import normalize as n

BLUE = n.SourceScope('vdom', 'blue')
SCOPE = dict(version=1, kind='scope', selected=['network_objects'], approved_dependencies=[],
             excluded=['service_objects', 'interfaces_zones', 'static_routes', 'access_policies',
                       'nat', 'identity', 'inspection'])
V4 = 'config firewall address\nedit same\nset type ipmask\nset subnet 192.0.2.1 255.255.255.255\nnext\nend\n'
V6 = 'config firewall address6\nedit same\nset type ipprefix\nset ip6 2001:db8::1/128\nnext\nend\n'


@pytest.mark.parametrize('assessor,text,path', [
    (n.assess_ipv6_addresses, V4, ('firewall', 'address')),
    (n.assess_addresses, V6, ('firewall', 'address6')),
])
def test_unscoped_other_family_does_not_block_but_stays_in_inventory(assessor, text, path):
    parsed = parse_config(text)
    result = assessor(parsed, selected_scope=BLUE, scope=SCOPE)
    assert not result.blocked and not result.issues and not result.resources
    assert result.source is parsed and result.source.source == text.encode()
    assert result.source.sha256 == hashlib.sha256(text.encode()).hexdigest()
    assert len(result.tables) == len(result.items) == 1
    table, item = result.tables[0], result.items[0]
    assert table.path == path and table.feature == item.feature == 'network_objects'
    assert table.source_scope == table.effective_scope == n.SourceScope('unresolved')
    assert item.source_scope == item.effective_scope == n.SourceScope('unresolved')
    assert item.scope_provenance == 'unknown' and item.disposition == 'unresolved_scope'
    assert item.key == 'same' and len(item.fields) == 2
    assert text.encode()[item.node.span.byte_start:item.node.span.byte_end].startswith(b'edit same\n')


@pytest.mark.parametrize('assessor,text', [(n.assess_addresses, V4), (n.assess_ipv6_addresses, V6)])
def test_same_family_unscoped_still_blocks_then_explicit_binding_resolves(assessor, text):
    parsed = parse_config(text)
    before = assessor(parsed, selected_scope=BLUE, scope=SCOPE)
    assert before.blocked and not before.resources
    assert [issue.code for issue in before.issues] == ['unresolved_scope']
    decisions = n.SourceDecisions(parsed.sha256, unscoped_binding=BLUE)
    after = assessor(parsed, selected_scope=BLUE, scope=SCOPE, decisions=decisions)
    assert not after.blocked and len(after.resources) == 1
    assert after.items[0].source_scope == n.SourceScope('unresolved')
    assert after.items[0].effective_scope == BLUE and after.items[0].scope_provenance == 'operator'


@pytest.mark.parametrize('assessor,own,other,expected', [
    (n.assess_ipv6_addresses, V6, V4, '2001:db8::1/128'),
    (n.assess_addresses, V4, V6, '192.0.2.1/32'),
])
def test_explicit_selected_family_with_unscoped_other_family_keeps_namespaces_separate(assessor, own, other, expected):
    source = other + 'config vdom\nedit blue\n' + own + 'next\nend\n'
    result = assessor(parse_config(source), selected_scope=BLUE, scope=SCOPE)
    assert not result.blocked and not result.issues
    assert len(result.resources) == 1 and result.resources[0].network == expected
    assert len(result.items) == 2 and all(item.key == 'same' for item in result.items)
    assert result.items[0].source_scope == n.SourceScope('unresolved')
    assert result.items[1].source_scope == BLUE
    assert result.items[0].item_id != result.items[1].item_id
