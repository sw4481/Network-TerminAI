"""Synthetic existing v3 fixtures only; the producer has no I/O or authority."""
import copy
import hashlib
import json
import socket

import pytest

import test_assessment_v3 as fixture
from ccie_sidecar.firewall_migration import assessment_v3 as v3
from ccie_sidecar.firewall_migration import analysis_protocol as protocol
from ccie_sidecar.firewall_migration import review_projection as projection


def inputs(body):
    return dict(version=3, kind='analysis_inputs', source_sha256=body['source_sha256'],
                selected_context=copy.deepcopy(body['selected_context']), scope=copy.deepcopy(body['scope']),
                component_decisions={c['name']: copy.deepcopy(c['decisions']) for c in body['components']})


@pytest.fixture(autouse=True)
def no_network(monkeypatch):
    def deny(*args, **kwargs):
        raise AssertionError('network forbidden')
    monkeypatch.setattr(socket.socket, 'connect', deny)
    monkeypatch.setattr(socket, 'create_connection', deny)


def test_actual_fixture_minimized_contract_and_privacy():
    body = fixture.build()
    before = copy.deepcopy(body)
    result = projection.render_projection(body, inputs(body))
    assert set(result) == {'assessmentView', 'questionsView'}
    view = result['assessmentView']
    assert set(view) == {'selected', 'approvedDependencies', 'excluded', 'discovered',
                         'blockers', 'questions', 'dependencies'}
    assert view['selected'] == fixture.FEATURES
    assert view['approvedDependencies'] == view['excluded'] == []
    assert view['discovered']['nat'] == 1
    assert view['discovered']['identity'] == 2
    assert view['discovered']['inspection'] == 2  # profile + profile-group, not policy witnesses
    assert view['discovered']['access_policies'] == 1
    assert view['discovered']['schedules'] == 0
    assert view['blockers'] and view['questions']
    binding = result['questionsView']['binding']
    assert binding == dict(sourceSha256=body['source_sha256'],
                           contextKey=hashlib.sha256(v3.a._canonical(body['selected_context'])).hexdigest(),
                           assessmentDigest=v3.assessment_v3_digest(body))
    q = result['questionsView']['questions'][0]
    assert q['kind'] == 'enum-choice' and q['answered'] is False
    assert q['choices'] == ['active_directory', 'other', 'unknown']
    assert 'displayAnswer' not in q
    encoded = json.dumps(result)
    for private in ('CANARY', '192.0.2.10', '10.0.0.10', 'blue', 'source_id', 'field_name',
                    'candidate_ids', 'span', 'execution_admitted', 'supported_total'):
        assert private not in encoded
    assert body == before
    assert projection.render_projection(body, inputs(body)) == result


@pytest.mark.parametrize('case', ['source', 'context', 'scope', 'version', 'float_version', 'extra',
                                   *fixture.COMPONENTS])
def test_matching_input_binding_fail_closed(case):
    body = fixture.build()
    value = inputs(body)
    if case == 'source':
        value['source_sha256'] = '0' * 64
    elif case == 'context':
        value['selected_context']['vdom'] = 'PRIVATE-CONTEXT-CANARY'
    elif case == 'scope':
        value['scope'] = fixture.scope(('nat',))
    elif case in ('version', 'float_version'):
        value['version'] = True if case == 'version' else 3.0
    elif case == 'extra':
        value['PRIVATE-KEY-CANARY'] = 'PRIVATE-VALUE-CANARY'
    else:
        # A valid empty decision bucket is distinct from absent decisions.
        value['component_decisions'][case] = dict(source_sha256=body['source_sha256'], answers=[])
    with pytest.raises(projection.ProjectionError) as error:
        projection.render_projection(body, value)
    assert str(error.value) == 'Review projection unavailable.'
    assert 'CANARY' not in repr(error.value)
    assert error.value.__context__ is None and error.value.__cause__ is None


def test_unique_inventory_entries_not_component_views_and_explicit_scope_states():
    raw = fixture.wrap('config firewall address\nedit a\nset subnet 192.0.2.0 255.255.255.0\nnext\nend\n'
                       'config firewall address6\nedit b\nset ip6 2001:db8::/64\nnext\nend\n'
                       'config firewall schedule recurring\nedit work\nnext\nend\n')
    selected = fixture.scope(('access_policies',))
    selected['approved_dependencies'] = ['network_objects']
    selected['excluded'].remove('network_objects')
    body = v3.build_assessment_v3(fixture.parse_config(raw), selected_scope=fixture.BLUE, scope=selected)
    view = projection.render_projection(body, inputs(body))['assessmentView']
    assert view['selected'] == ['access_policies']
    assert view['approvedDependencies'] == ['network_objects']
    assert view['excluded'] == selected['excluded']
    assert view['discovered']['network_objects'] == 2
    assert view['discovered']['schedules'] == 1


def policy_body(addresses='', selector='vip'):
    return fixture.project(fixture.wrap('config system settings\nset central-nat disable\nset ngfw-mode profile-based\nend\n'
        'config firewall vip\nedit vip\nset type static-nat\nset extip 192.0.2.10\nset mappedip 10.0.0.10\n'
        'set extintf any\nset portforward disable\nnext\nend\n' + addresses +
        'config firewall policy\nedit p\nset action accept\nset dstaddr ' + selector + '\nnext\nend\n'))


@pytest.mark.parametrize('addresses,selector,expected', [
    ('', 'vip', {'nat'}),
    ('config firewall address\nedit addr\nset subnet 192.0.2.0 255.255.255.0\nnext\nend\n', 'addr', {'network_objects'}),
    ('config firewall address\nedit vip\nset subnet 192.0.2.0 255.255.255.0\nnext\nend\n', 'vip', {'nat', 'network_objects'}),
    ('', 'absent', set()),
])
def test_policy_dependency_edges_are_candidate_witnesses(addresses, selector, expected):
    body = policy_body(addresses, selector)
    view = projection.render_projection(body, inputs(body))['assessmentView']
    required = {e['required'] for e in view['dependencies'] if e['dependent'] == 'access_policies'}
    assert required == expected
    assert len({(e['dependent'], e['required']) for e in view['dependencies']}) == len(view['dependencies'])
    assert any('closure' in warning for warning in view['questions'])


def test_retained_identity_inspection_and_nat_interface_witnesses():
    body = fixture.build()
    edges = projection.render_projection(body, inputs(body))['assessmentView']['dependencies']
    pairs = {(e['dependent'], e['required']) for e in edges}
    assert {('access_policies', 'identity'), ('access_policies', 'inspection'),
            ('nat', 'interfaces_zones')} <= pairs


@pytest.mark.parametrize('fragment,feature', [
    ('config firewall address\nedit a\nnext\nend\n', 'network_objects'),
    ('config system interface\nedit port\nnext\nend\n', 'interfaces_zones'),
    ('config firewall unknown-private-table\nedit item\nnext\nend\n', 'nat'),
])
def test_unresolved_or_unclassified_counts_are_unknown_not_zero(fragment, feature):
    # Explicit context for unknown table; unscoped declarations otherwise.
    raw = fixture.wrap(fragment) if 'unknown' in fragment else fragment.encode()
    body = fixture.project(raw)
    result = projection.render_projection(body, inputs(body))['assessmentView']
    assert result['discovered'][feature] is None
    assert any('count' in warning for warning in result['questions'])


@pytest.mark.parametrize('path', ['vip6', 'vipgrp6', 'ippool6'])
def test_ipv6_nat_classification_gap_is_counted_from_table_path(path):
    body = fixture.project(fixture.wrap('config firewall ' + path + '\nedit x\nnext\nend\n'))
    assert projection.render_projection(body, inputs(body))['assessmentView']['discovered']['nat'] == 1


@pytest.mark.parametrize('family,fragment', [
    ('nat', 'config firewall vip6\nedit x\nnext\nend\n'),
    ('identity', 'config user fsso\nedit c\nset server ENDPOINT-CANARY\nnext\nend\n'),
    ('inspection', 'config antivirus profile\nedit av\nset feature-set flow\nnext\nend\n'),
])
def test_new_component_context_bindings_are_projected_without_original(family, fragment):
    from ccie_sidecar.firewall_migration import nat, identity, inspection
    raw = fragment.encode()
    decisions = {'nat': nat.NatDecisions, 'identity': identity.IdentityDecisions,
                 'inspection': inspection.InspectionDecisions}[family](hashlib.sha256(raw).hexdigest(), fixture.BLUE)
    body = fixture.project(raw, **{family + '_decisions': decisions})
    assert projection.render_projection(body, inputs(body))['assessmentView']['discovered'][family] == 1


def test_answer_display_joins_validated_decisions_and_digest_changes():
    from ccie_sidecar.firewall_migration import identity
    initial = fixture.build()
    ldap = next(r for r in initial['resources'] if r['component'] == 'identity' and r['definition']['kind'] == 'ldap')
    decision = identity.IdentityDecisions(initial['source_sha256'], directory_attestations=(
        identity.DirectoryAttestation(ldap['item_id'], 'unknown'),))
    answered = fixture.build(identity_decisions=decision)
    result = projection.render_projection(answered, inputs(answered))
    q = result['questionsView']['questions'][0]
    assert q['answered'] is True and q['displayAnswer'] == 'unknown'
    assert result['assessmentView']['blockers']  # recording an answer is not verification
    assert result['questionsView']['binding']['assessmentDigest'] != v3.assessment_v3_digest(initial)
    with pytest.raises(projection.ProjectionError):
        projection.render_projection(answered, inputs(initial))


def test_relationship_candidate_display_is_not_an_enum_or_identity():
    from ccie_sidecar.firewall_migration import identity
    raw = fixture.wrap('config user fsso\nedit c\nset server ENDPOINT-CANARY\nnext\nend\n'
                       'config user adgrp\nedit g\nnext\nend\n')
    assessed = identity.assess_identity(fixture.parse_config(raw), selected_scope=fixture.BLUE, scope=fixture.scope())
    question = next(q for q in assessed.questions if q.code == 'missing_identity_relationship')
    decision = identity.IdentityDecisions(hashlib.sha256(raw).hexdigest(), relationships=(
        identity.RelationshipDecision(question.question_id, question.candidate_ids[0]),))
    body = fixture.project(raw, identity_decisions=decision)
    result = projection.render_projection(body, inputs(body))
    row = next(q for q in result['questionsView']['questions'] if q['kind'] == 'relationship')
    assert row['answered'] is True and row['choices'] == []
    assert row['displayAnswer'] == 'unverified source candidate recorded'
    serialized = json.dumps(result)
    assert 'CANARY' not in serialized
    assert question.candidate_ids[0] not in serialized


@pytest.mark.parametrize('family', ['nat', 'identity', 'inspection'])
def test_fixed_missing_value_questions_show_only_recorded_enum(family):
    from ccie_sidecar.firewall_migration import nat, identity, inspection
    if family == 'nat':
        raw = fixture.wrap('config system settings\nend\n')
        first = fixture.project(raw)
        owner = first['components'][6]['tables'][0]['table_id']
        decision = nat.NatDecisions(first['source_sha256'], missing_modes=(
            nat.MissingModeDecision(owner, 'central-nat', 'disable'),))
        kwargs = {'nat_decisions': decision}
        code, expected = 'missing_nat_mode', 'disable'
    elif family == 'identity':
        raw = fixture.source().replace(b'set group-type firewall\n', b'')
        first = fixture.project(raw)
        owner = next(r['item_id'] for r in first['resources'] if r['component'] == 'identity' and r['definition']['kind'] == 'group')
        decision = identity.IdentityDecisions(first['source_sha256'], missing_values=(
            identity.MissingValueDecision(owner, 'group-type', 'firewall'),))
        kwargs = {'identity_decisions': decision}
        code, expected = 'missing_identity_value', 'firewall'
    else:
        raw = fixture.wrap('config firewall policy\nedit p\nset action accept\nnext\nend\n')
        first = fixture.project(raw)
        owner = next(r['item_id'] for r in first['resources'] if r['component'] == 'inspection')
        decision = inspection.InspectionDecisions(first['source_sha256'], missing_values=(
            inspection.MissingInspectionValue(owner, 'utm-status', 'disable'),))
        kwargs = {'inspection_decisions': decision}
        code, expected = 'missing_material_control', 'disable'
    body = fixture.project(raw, **kwargs)
    result = projection.render_projection(body, inputs(body))
    answered_ids = {q['id'] for q in body['questions'] if q['code'] == code and q['answered']}
    row = next(q for q in result['questionsView']['questions'] if q['id'] in answered_ids)
    assert row['kind'] == 'enum-choice' and row['displayAnswer'] == expected
    assert row['displayAnswer'] in row['choices']
    for q in result['questionsView']['questions']:
        if not q['answered']:
            assert 'displayAnswer' not in q


def test_reimport_relationship_is_ambiguous_not_a_dropdown():
    import test_normalize_identity as identity_fixture
    raw = fixture.wrap(identity_fixture.GROUP + identity_fixture.LDAP +
                       identity_fixture.table('user radius', 'set server ignored', 'directory'))
    body = fixture.project(raw)
    result = projection.render_projection(body, inputs(body))
    reimport_ids = {q['id'] for q in body['questions'] if q['requires_reimport']}
    assert reimport_ids
    for row in result['questionsView']['questions']:
        if row['id'] in reimport_ids:
            assert row['kind'] == 'ambiguous' and row['choices'] == []
            assert row['requiresReimport'] and 'displayAnswer' not in row
    # Existing schema cannot represent a free-text answer, even for directory facts.
    bad = inputs(body)
    bad['component_decisions']['identity'] = {'source_sha256': body['source_sha256'],
        'answers': [{'id': '0' * 64, 'item_id': None, 'answer': {'type': 'directory_attestation',
            'question_id': body['questions'][0]['id'], 'value': 'RAW-ANSWER-CANARY'}}]}
    with pytest.raises(projection.ProjectionError) as error:
        projection.render_projection(body, bad)
    assert 'CANARY' not in repr(error.value)


def test_global_assigned_interface_count_and_static_route_device_witness():
    import test_normalize_networking as network_fixture
    raw = ('config global\n' + network_fixture.table('system interface', network_fixture.physical()) +
           'end\n' + network_fixture.vdom(network_fixture.route())).encode()
    body = fixture.project(raw)
    view = projection.render_projection(body, inputs(body))['assessmentView']
    assert view['discovered']['interfaces_zones'] == 1
    assert view['discovered']['static_routes'] == 1
    assert any(e['dependent'] == 'static_routes' and e['required'] == 'interfaces_zones' for e in view['dependencies'])


def test_requirements_and_nonblocking_identity_diagnostics_are_not_source_blockers():
    import test_normalize_identity as identity_fixture
    raw = fixture.wrap(identity_fixture.LDAP + identity_fixture.GROUP + identity_fixture.POLICY)
    body = fixture.project(raw, ('identity',))
    assert body['requirements'] and not any(i['blocking'] for i in body['issues'])
    view = projection.render_projection(body, inputs(body))['assessmentView']
    assert view['blockers'] == []
    assert any('requirements remain unverified' in q for q in view['questions'])


def test_output_byte_reservation_precedes_view_building(monkeypatch):
    body = fixture.build()
    monkeypatch.setattr(projection, '_MAX_OUTPUT_BYTES', 16)
    def forbidden(*args, **kwargs):
        pytest.fail('view construction reached after output budget exceeded')
    monkeypatch.setattr(projection, '_discovered', forbidden)
    with pytest.raises(projection.ProjectionError):
        projection.render_projection(body, inputs(body))


def test_private_budget_rejects_before_validation_or_output_allocation(monkeypatch):
    body = fixture.build()
    value = inputs(body)
    monkeypatch.setattr(projection, '_MAX_PRIVATE_BYTES', 32)
    def forbidden(*args, **kwargs):
        pytest.fail('validation/output allocation reached after private budget exceeded')
    monkeypatch.setattr(v3, 'validate_assessment_v3', forbidden)
    with pytest.raises(projection.ProjectionError, match='Review projection unavailable'):
        projection.render_projection(body, value)


def test_private_row_budget_rejects_without_serializing_source(monkeypatch):
    body = fixture.build()
    monkeypatch.setattr(projection, '_MAX_PRIVATE_ROWS', 2)
    with pytest.raises(projection.ProjectionError):
        projection.render_projection(body, inputs(body))


def test_inconsistent_answered_flag_without_record_fails_closed():
    body = fixture.build()
    body['questions'][0]['answered'] = True
    with pytest.raises(projection.ProjectionError):
        projection.render_projection(body, inputs(body))


def test_question_budget_rejects_before_building_views(monkeypatch):
    body = fixture.build()
    monkeypatch.setattr(projection, '_MAX_QUESTIONS', 0)
    with pytest.raises(projection.ProjectionError):
        projection.render_projection(body, inputs(body))


def test_input_validation_reuses_public_helpers():
    body = fixture.build()
    assert json.loads(protocol.canonical_analysis_inputs(inputs(body))) == inputs(body)
    bad = copy.deepcopy(body)
    bad['resources'][0]['definition']['PRIVATE-CANARY'] = 'RAW-CANARY'
    with pytest.raises(projection.ProjectionError) as error:
        projection.render_projection(bad, inputs(body))
    assert 'CANARY' not in repr(error.value)
    assert error.value.__context__ is None
