"""Canonical assessment stays stable across Python's mapped-IPv6 rendering changes."""
from ipaddress import IPv6Address

import pytest

from ccie_sidecar.firewall_migration.fortios import parse_config
from ccie_sidecar.firewall_migration.normalize import SourceScope, assess_ipv6_addresses


@pytest.mark.parametrize("prefix, expected", [
    ("::ffff:192.0.2.1/128", "::ffff:c000:201/128"),
    ("::ffff:0.0.0.0/96", "::ffff:0:0/96"),
    ("::ffff:255.255.255.255/128", "::ffff:ffff:ffff/128"),
    ("::ffff:192.0.2.1/120", "::ffff:c000:200/120"),
    ("::ffff:192.0.2.1/95", "::fffe:0:0/95"),
])
def test_assessment_canonicalizes_mapped_prefixes_with_mixed_stdlib_notation(monkeypatch, prefix, expected):
    original = IPv6Address.__str__

    def mixed_notation(address):
        mapped = address.ipv4_mapped
        return f"::ffff:{mapped}" if mapped is not None else original(address)

    # Match the newer Python formatter even on the developer's older Python patch.
    monkeypatch.setattr(IPv6Address, "__str__", mixed_notation)
    source = (
        'config vdom\nedit "blue"\nconfig firewall address6\nedit "mapped"\n'
        f'set type ipprefix\nset ip6 {prefix}\nnext\nend\nnext\nend\n'
    )
    result = assess_ipv6_addresses(parse_config(source), selected_scope=SourceScope("vdom", "blue"), scope={
        "version": 1, "kind": "scope", "selected": ["network_objects"], "approved_dependencies": [],
        "excluded": ["service_objects", "interfaces_zones", "static_routes", "access_policies", "nat", "identity", "inspection"],
    })
    assert not result.blocked
    assert result.resources[0].network == expected
