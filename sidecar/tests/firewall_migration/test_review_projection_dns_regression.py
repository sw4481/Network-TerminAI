"""DNS inspection inventory regression; existing synthetic v3 fixtures only."""
import test_assessment_v3 as fixture
from test_review_projection import inputs
from ccie_sidecar.firewall_migration import review_projection as projection


DNS_PROFILE = 'config dnsfilter profile\nedit DNS-PRIVATE-CANARY\nnext\nend\n'


def discovered(body):
    return projection.render_projection(body, inputs(body))['assessmentView']['discovered']


def test_selected_context_dns_profile_is_an_observed_inspection_declaration():
    body = fixture.project(fixture.wrap(DNS_PROFILE))
    assert discovered(body)['inspection'] == 1


def test_excluded_dns_profile_is_still_observed_without_selecting_inspection():
    body = fixture.project(fixture.wrap(DNS_PROFILE), ('access_policies',))
    result = projection.render_projection(body, inputs(body))['assessmentView']
    assert result['discovered']['inspection'] == 1
    assert result['selected'] == ['access_policies']
    assert 'inspection' in result['excluded']
    assert result['approvedDependencies'] == []
    assert 'DNS-PRIVATE-CANARY' not in repr(result)


def test_dns_profile_with_unresolved_context_has_unknown_count_not_zero():
    body = fixture.project(DNS_PROFILE.encode())
    assert discovered(body)['inspection'] is None


def test_unknown_relevant_dnsfilter_table_has_unknown_count_not_zero():
    body = fixture.project(fixture.wrap('config dnsfilter unknown-private-table\nedit x\nnext\nend\n'))
    result = projection.render_projection(body, inputs(body))['assessmentView']
    assert result['discovered']['inspection'] is None
    assert any('counts are unknown' in warning for warning in result['questions'])


def test_unrelated_context_unknown_dnsfilter_table_does_not_poison_selected_count():
    raw = ('config vdom\nedit blue\n' + DNS_PROFILE +
           'next\nedit red\nconfig dnsfilter unknown-private-table\nedit x\nnext\nend\nnext\nend\n').encode()
    body = fixture.project(raw)
    assert discovered(body)['inspection'] == 1
