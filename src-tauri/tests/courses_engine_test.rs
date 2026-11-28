//! Deterministic content-boundary checks. No provider calls.
use ccie_terminal_lib::courses::engine::*;
use std::collections::BTreeMap;

#[test]
fn coverage_cannot_silently_drop_the_last_source_section() {
    let inventory = BTreeMap::from([
        ("book:0".into(), "start".into()),
        ("book:999".into(), "late sentinel".into()),
    ]);
    let coverage = vec![CoverageEntry {
        evidence_id: "book:0".into(),
        category: CoverageCategory::Included,
        lesson_ids: vec!["lesson".into()],
        reason: None,
    }];
    assert!(validate_coverage(&inventory, &["lesson".into()], &coverage).is_err());
}

#[test]
fn foreign_and_fabricated_quotes_fail_even_when_the_id_exists() {
    let inventory = BTreeMap::from([("book:0".into(), "retained source".into())]);
    assert!(validate_citations(
        &inventory,
        &["other:0".into()],
        &[Citation {
            evidence_id: "book:0".into(),
            quote: None
        }]
    )
    .is_err());
    assert!(validate_citations(
        &inventory,
        &["book:0".into()],
        &[Citation {
            evidence_id: "book:0".into(),
            quote: Some("invented".into())
        }]
    )
    .is_err());
    assert!(validate_citations(
        &inventory,
        &["book:0".into()],
        &[Citation {
            evidence_id: "book:0".into(),
            quote: Some("retained".into())
        }]
    )
    .is_ok());
}

#[test]
fn assessment_fields_are_not_an_extension_point() {
    let value = serde_json::json!({"evidence_id":"book:0","quote":null,"quiz":"not allowed"});
    assert!(serde_json::from_value::<Citation>(value).is_err());
}
