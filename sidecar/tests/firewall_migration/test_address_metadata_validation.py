"""Synthetic IPv4 metadata admission; not appliance compatibility certification."""
import json

import pytest

from ccie_sidecar.firewall_migration import normalize as n
from ccie_sidecar.firewall_migration.assessment import build_assessment
from ccie_sidecar.firewall_migration.compiler import compile_ipv4_objects
from ccie_sidecar.firewall_migration.fortios import parse_config

FEATURES = ('network_objects', 'service_objects', 'interfaces_zones', 'static_routes',
            'access_policies', 'nat', 'identity', 'inspection')
SCOPE = dict(version=1, kind='scope', selected=['network_objects'],
             excluded=list(FEATURES[1:]), approved_dependencies=[])
BLUE = n.SourceScope('vdom', 'blue')


def source(metadata, group=False):
    leaf = 'config firewall address\nedit host\nset type ipmask\nset subnet 192.0.2.1 255.255.255.255\n'
    if group:
        body = leaf + 'next\nend\nconfig firewall addrgrp\nedit group\nset member host\n'
    else:
        body = leaf
    return parse_config('config vdom\nedit blue\n' + body + metadata + '\nnext\nend\nnext\nend\n')


def assess(parsed):
    return n.assess_addresses(parsed, selected_scope=BLUE, scope=SCOPE)


@pytest.mark.parametrize('group', [False, True])
@pytest.mark.parametrize('metadata', [
    'set color 1 2', 'set color -1', 'set color 33', 'set color ١',
    'set color １', 'set color +1', 'set color 1.0', 'set color ""',
    'set color ' + '9' * 5000,
    'set comment private_marker extra', 'set comment "' + 'x' * 256 + '"',
])
def test_invalid_metadata_blocks_item_and_compiler_candidate(metadata, group):
    parsed = source(metadata, group)
    result = assess(parsed)
    item = next(i for i in result.items if i.key == ('group' if group else 'host'))
    assert item.disposition == 'blocked'
    assert 'ambiguous_field_semantics' in {i.code for i in result.issues}
    assert next(f for f in item.fields if f.name == metadata.split()[1]).disposition == 'blocked'
    assert item.item_id not in {r.item_id for r in result.resources}
    draft = compile_ipv4_objects(parsed, selected_scope=BLUE, scope=SCOPE)
    record = next(r for r in draft.records if r.source_id == item.item_id)
    assert draft.blocked and record.status == 'blocked_candidate'
    assert 'ambiguous_field_semantics' in record.reasons and not record.admitted
    assert 'private_marker' not in repr(result.issues) + repr(draft)


@pytest.mark.parametrize('group', [False, True])
@pytest.mark.parametrize('metadata', [
    'set color 0', 'set color 32', 'set color 003', 'set color ' + '0' * 5000 + '32',
    'set comment ""', 'set comment "' + 'é' * 255 + '"',
    'set comment "escaped \\"quote\\" and \\\\ slash"',
    'set uuid synthetic', 'set uuid 00000000',
])
def test_valid_metadata_retains_disposition_without_entering_resources(metadata, group):
    result = assess(source(metadata, group))
    assert not result.blocked
    item = next(i for i in result.items if i.key == ('group' if group else 'host'))
    field = next(f for f in item.fields if f.name == metadata.split()[1])
    assert field.disposition == 'retained_metadata'
    assert not any(hasattr(r, field.name) for r in result.resources)


@pytest.mark.parametrize('metadata,code', [
    ('set color 1\nset color 2', 'duplicate_field'),
    ('set comment ok\nunset comment', 'ambiguous_field_semantics'),
    ('set uuid synthetic\nappend uuid other', 'ambiguous_field_semantics'),
    ('set color 1\nset associated-interface private_marker', 'unsupported_field'),
    ('set comment ok\nconfig tagging\nedit private_marker\nset category private_marker\nnext\nend', 'ambiguous_field_semantics'),
])
def test_existing_ambiguity_and_material_blockers_survive(metadata, code):
    result = assess(source(metadata))
    assert result.blocked and not result.resources
    assert code in {i.code for i in result.issues}


def test_private_metadata_stays_out_of_projection_and_compiler():
    parsed = source('set comment "private_comment_marker"\nset uuid private_uuid_marker\nset color 3')
    projection = build_assessment(parsed, selected_scope=BLUE, scope=SCOPE)
    draft = compile_ipv4_objects(parsed, selected_scope=BLUE, scope=SCOPE)
    visible = json.dumps(projection) + repr(draft) + repr(assess(parsed).issues)
    assert 'private_comment_marker' not in visible
    assert 'private_uuid_marker' not in visible


@pytest.mark.parametrize('group', [False, True])
@pytest.mark.parametrize('name', ['comment', 'uuid', 'color'])
def test_absent_operand_is_not_quoted_empty_metadata(name, group):
    result = assess(source('set ' + name, group))
    item = next(i for i in result.items if i.key == ('group' if group else 'host'))
    assert item.disposition == 'blocked'
    assert 'ambiguous_field_semantics' in {i.code for i in result.issues}


def test_invalid_private_operands_stay_out_of_projection_and_compiler_bodies():
    parsed = source('set comment private_comment_marker extra\nset uuid private_uuid_marker extra')
    projection = build_assessment(parsed, selected_scope=BLUE, scope=SCOPE)
    draft = compile_ipv4_objects(parsed, selected_scope=BLUE, scope=SCOPE)
    visible = json.dumps(projection) + json.dumps([r.body.to_dict() for r in draft.records if r.body])
    assert 'private_comment_marker' not in visible
    assert 'private_uuid_marker' not in visible


def test_ipv6_metadata_bounds_are_not_inferred_from_ipv4_documentation():
    parsed = parse_config('config vdom\nedit blue\nconfig firewall address6\nedit host6\n'
                          'set type ipprefix\nset ip6 2001:db8::/64\nset color 33\n'
                          'set comment one two\nset uuid synthetic\nnext\nend\nnext\nend\n')
    result = n.assess_ipv6_addresses(parsed, selected_scope=BLUE, scope=SCOPE)
    assert not result.blocked
    assert {f.name for f in result.items[0].fields if f.disposition == 'retained_metadata'} == {
        'color', 'comment', 'uuid'}


@pytest.mark.parametrize('group', [False, True])
def test_legacy_multioperand_uuid_remains_source_metadata(group):
    result = assess(source('set uuid synthetic arbitrary-label', group))
    assert not result.blocked
    item = next(i for i in result.items if i.key == ('group' if group else 'host'))
    assert next(f for f in item.fields if f.name == 'uuid').disposition == 'retained_metadata'


def test_invalid_child_blocks_parent_group():
    parsed = source('set color 33')
    text = parsed.source.decode().replace('next\nend\nnext\nend\n',
        'next\nend\nconfig firewall addrgrp\nedit parent\nset member host\nnext\nend\nnext\nend\n')
    result = assess(parse_config(text))
    assert result.blocked and not result.resources
    assert 'blocked_member' in {i.code for i in result.issues}
