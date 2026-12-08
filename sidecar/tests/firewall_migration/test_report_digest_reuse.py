"""Guard against repeated whole-model validation on report display."""
import test_assessment_v3 as fixture
import test_review_projection as projection_fixture
from ccie_sidecar.firewall_migration import assessment_v3 as v3, review_projection


def test_compact_report_reuses_one_validated_digest(monkeypatch):
    body = fixture.build()
    original = v3.assessment_v3_digest
    expected = original(body)
    calls = []
    def counted(value):
        calls.append(value)
        return original(value)
    monkeypatch.setattr(v3, 'assessment_v3_digest', counted)
    result = review_projection.render_compact_projection_with_requirements(body, projection_fixture.inputs(body))
    assert len(calls) == 1
    for key in ('questionsView', 'requirementsView', 'issuesView'):
        assert result[key]['binding']['assessmentDigest'] == expected
