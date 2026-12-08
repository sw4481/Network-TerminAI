"""Synthetic v3 reports only; the installed assessment review path must expose issues."""
import copy
import json

import test_assessment_v3 as fixture
import test_review_projection as projection_fixture
from ccie_sidecar.firewall_migration import review_worker, review_projection, assessment_v3 as v3
from ccie_sidecar.firewall_migration.issues_report import _CATALOG


def test_runtime_project_review_produces_readable_issues():
    body = fixture.build()
    response = json.loads(review_worker.execute('project_review', {'kind': 'assessment'},
        [json.dumps(body).encode(), json.dumps(projection_fixture.inputs(body)).encode()]))
    view = response['issuesView']
    assert view['binding'] == response['questionsView']['binding']
    assert view['totalDiagnosticCount'] == len(body['issues'])
    assert view['findings']
    assert all(row['title'] and row['whatFound'] and row['nextStep'] for row in view['findings'])
    assert sum(row['diagnosticCount'] for row in view['findings']) == len(body['issues'])


def test_grouping_counts_distinct_sources_and_bounds_examples():
    body = fixture.build()
    result = review_projection.render_compact_projection_with_requirements(body, projection_fixture.inputs(body))
    view = result['issuesView']
    for finding in view['findings']:
        source_rows = [q for q in body['issues'] if finding['key'] == q['component'] + ':' + q['code']]
        assert finding['diagnosticCount'] == len(source_rows)
        assert finding['affectedCount'] == len({q['source_id'] for q in source_rows})
        assert finding['blocksMigration'] == any(q['blocking'] for q in source_rows)
        assert len(finding['examples']) <= 3
        assert len({(e['startLine'], e['endLine']) for e in finding['examples']}) == len(finding['examples'])
        assert all((e['startLine'], e['endLine']) in
                   {(q['span']['line_start'], q['span']['line_end']) for q in source_rows}
                   for e in finding['examples'])
    assert view['totalAffectedLocations'] == len({q['source_id'] for q in body['issues']})
    assert 'CANARY' not in json.dumps(view)
    assert 'source_id' not in json.dumps(view)
    assert 'byte_start' not in json.dumps(view)
    assert set(review_projection.render_projection(body, projection_fixture.inputs(body))) == {
        'assessmentView', 'questionsView'}


def test_uncataloged_valid_source_code_has_honest_fallback_without_ai():
    body = fixture.project(fixture.wrap('config firewall address\nedit synthetic\n'
        'set type ipmask\nset subnet 192.0.2.0 255.255.255.0\n'
        'set subnet 192.0.2.1 255.255.255.255\nnext\nend\n'), active=['network_objects'])
    finding = next(f for f in review_projection.render_compact_projection_with_requirements(
        body, projection_fixture.inputs(body))['issuesView']['findings']
        if f['key'] == 'ipv4_addresses:duplicate_field')
    assert finding['title'] == 'Review needed'
    assert finding['aiAvailable'] is False
    assert finding['diagnosticCount'] > 0


def test_excluded_identity_diagnostics_are_not_current_migration_blockers():
    body = fixture.project(fixture.source(), active=[])
    assert any(q['blocking'] for q in body['issues'])
    assert not next(c for c in body['components'] if c['name'] == 'identity')['blocked_features']
    view = review_projection.render_compact_projection_with_requirements(body, projection_fixture.inputs(body))['issuesView']
    finding = next(f for f in view['findings'] if f['key'] == 'identity:unsupported_identity_field')
    assert finding['diagnosticCount'] == 2
    assert finding['blocksMigration'] is False
    assert finding['category'] == 'review'
    assert finding['whatFound'].startswith('Recorded outside the selected migration scope.')
    assert 'Informational unless' in finding['nextStep']
    assert view['totalDiagnosticCount'] == len(body['issues'])


def test_catalog_is_closed_owned_prose_and_distinguishes_evidence():
    legacy = set(v3.a._SCHEMA['$defs']['issue']['properties']['code']['enum'])
    v2 = set(v3.v2._NEW_CODES)
    v3_codes = v3._CODES
    assert len(_CATALOG) >= 100
    for key, row in _CATALOG.items():
        component, code = key.split(':')
        assert component in v3._COMPONENTS
        assert code in (v3_codes[component] if component in v3_codes else legacy | v2)
        assert set(row) == {'title', 'category', 'whatFound', 'whyMatters', 'nextStep'}
        assert row['category'] in {'migration_blocker', 'review', 'verification'}
        assert 0 < len(row['title']) <= 160
        assert all(0 < len(row[field]) <= 768 for field in ('whatFound', 'whyMatters', 'nextStep'))
        assert len(row['whatFound']) + len('Recorded outside the selected migration scope. ') <= 768
        assert len(row['nextStep']) + len('Informational unless this component enters the migration scope. ') <= 768
    assert _CATALOG['nat:unsupported_vip_type']['category'] == 'migration_blocker'
    assert _CATALOG['nat:effective_nat_semantics_unresolved']['category'] == 'review'
    assert _CATALOG['identity:directory_product_not_verified']['category'] == 'verification'


def test_audited_source_code_catalog_covers_requested_evidence_and_patterns():
    expected = {
        'ipv4_addresses': 'blocked_member incompatible_field missing_member unknown_address_type unsupported_address_table unsupported_field',
        'ipv6_addresses': 'unknown_address_type',
        'networking': 'invalid_route_status missing_material_field unsupported_network_table',
        'policies': 'dependency_semantics_unresolved missing_material_field missing_reference unsupported_field',
        'protocol_services': 'ambiguous_field_semantics blocked_member empty_service incompatible_field unknown_icmp_code unknown_icmp_type unknown_protocol unknown_protocol_number unknown_source_port unknown_transport_default unsupported_field',
        'schedules': 'unknown_end unknown_recurring_end_semantics unknown_start unknown_status unknown_timezone',
    }
    assert sum(len(codes.split()) for codes in expected.values()) == 30
    for component, codes in expected.items():
        for code in codes.split():
            entry = _CATALOG[f'{component}:{code}']
            assert entry['title'] != 'Review needed'
            assert entry['category'] in {'migration_blocker', 'review', 'verification'}
    for key in ('ipv4_addresses:unknown_address_type', 'networking:missing_material_field',
                'policies:missing_material_field', 'protocol_services:unknown_transport_default',
                'schedules:unknown_timezone'):
        assert _CATALOG[key]['category'] == 'review'


def test_total_affected_locations_deduplicates_across_issue_codes():
    body = fixture.project(fixture.wrap('config firewall address\nedit synthetic\n'
        'set type ipmask\nset subnet 192.0.2.0 255.255.255.0\n'
        'set unexpected value\nnext\nend\n'), active=['network_objects'])
    assert len(body['issues']) == 2
    assert {q['code'] for q in body['issues']} == {'incompatible_field', 'unsupported_field'}
    assert len({q['source_id'] for q in body['issues']}) == 1
    view = review_projection.render_compact_projection_with_requirements(
        body, projection_fixture.inputs(body))['issuesView']
    assert view['totalDiagnosticCount'] == 2
    assert len(view['findings']) == 2
    assert [f['affectedCount'] for f in view['findings']] == [1, 1]
    assert view['totalAffectedLocations'] == 1


def test_producer_does_not_mutate_assessment():
    body = fixture.build()
    original = copy.deepcopy(body)
    review_projection.render_compact_projection_with_requirements(body, projection_fixture.inputs(body))
    assert body == original
