use ccie_terminal_lib::courses::store::{
    Budget, CourseStore, CoverageMode, Intake, TaskKind, Usage,
};
use parking_lot::Mutex;
use std::{path::Path, sync::Arc};
fn open(path: &Path) -> CourseStore {
    CourseStore::new(Arc::new(Mutex::new(
        ccie_terminal_lib::db::open_and_migrate(path).unwrap(),
    )))
}
fn setup(store: &CourseStore, limit: i64) -> (String, String) {
    let intake = Intake {
        baseline: String::new(),
        goals: "BGP".into(),
        study_minutes: 60,
        mode: CoverageMode::Concise,
        generate_videos: false,
    };
    let c = store.create("BGP", intake.clone()).unwrap();
    store
        .save_plan(&c.id, intake, serde_json::json!({}))
        .unwrap();
    let a = store
        .approve(
            &c.id,
            Budget {
                currency: "USD".into(),
                limit_micros: limit,
            },
        )
        .unwrap();
    for key in ["a", "b", "c"] {
        store.begin_task(&c.id, &a.id, key, TaskKind::Text).unwrap();
    }
    (c.id, a.id)
}
#[test]
fn reservations_are_priced_owned_unique_and_bounded_by_total_authorization() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(&dir.path().join("courses.db"));
    let (c, a) = setup(&store, 100);
    assert!(store.reserve_cost(&c, &a, "a", 1, "req_a", None).is_err());
    assert!(store
        .reserve_cost(&c, "wrong", "a", 1, "req_a", Some(1))
        .is_err());
    assert!(store
        .reserve_cost(&c, &a, "a", 2, "req_a", Some(1))
        .is_err());
    store
        .reserve_cost(&c, &a, "a", 1, "req_a", Some(60))
        .unwrap();
    store
        .reserve_cost(&c, &a, "a", 1, "req_a", Some(60))
        .unwrap();
    assert!(store
        .reserve_cost(&c, &a, "a", 1, "other", Some(1))
        .is_err());
    assert!(store
        .reserve_cost(&c, &a, "a", 1, "req_a", Some(61))
        .is_err());
    assert!(store
        .reserve_cost(&c, &a, "b", 1, "req_b", Some(41))
        .is_err());
    store
        .reserve_cost(&c, &a, "b", 1, "req_b", Some(40))
        .unwrap();
    let summary = store.cost_summary(&c).unwrap();
    assert_eq!(summary.held_micros, 100);
    assert_eq!(summary.remaining_micros, Some(0));
    store.release_cost(&c, "req_a").unwrap();
    store.release_cost(&c, "req_a").unwrap();
    assert_eq!(store.cost_summary(&c).unwrap().remaining_micros, Some(60));
}
#[test]
fn submission_is_exclusive_and_late_unknown_or_excess_cost_is_never_lost() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("courses.db");
    let store = open(&path);
    let (c, a) = setup(&store, 100);
    store
        .reserve_cost(&c, &a, "a", 1, "paid", Some(50))
        .unwrap();
    store.mark_cost_submitted(&c, "paid").unwrap();
    assert!(store.mark_cost_submitted(&c, "paid").is_err());
    assert!(store.release_cost(&c, "paid").is_err());
    let amended = store
        .approve(
            &c,
            Budget {
                currency: "USD".into(),
                limit_micros: 200,
            },
        )
        .unwrap();
    let usage = Usage {
        input_tokens: Some(10),
        output_tokens: Some(20),
        provider_request_id: Some("remote-1".into()),
    };
    store.settle_cost(&c, "paid", None, usage.clone()).unwrap();
    store
        .begin_task(&c, &amended.id, "a", TaskKind::Text)
        .unwrap();
    assert!(store
        .reserve_cost(&c, &amended.id, "a", 1, "new", Some(0))
        .is_err());
    assert!(store
        .approve(
            &c,
            Budget {
                currency: "EUR".into(),
                limit_micros: 200
            }
        )
        .is_err());
    drop(store);
    let store = open(&path);
    assert_eq!(store.cost_summary(&c).unwrap().unknown_count, 1);
    assert_eq!(store.cost_summary(&c).unwrap().held_micros, 50);
    store
        .settle_cost(&c, "paid", Some(250), usage.clone())
        .unwrap();
    store
        .settle_cost(&c, "paid", Some(250), usage.clone())
        .unwrap();
    assert!(store.settle_cost(&c, "paid", Some(249), usage).is_err());
    let summary = store.cost_summary(&c).unwrap();
    assert_eq!(summary.known_micros, 250);
    assert_eq!(summary.held_micros, 0);
    assert_eq!(summary.remaining_micros, Some(-50));
    assert!(summary.overrun);
    assert!(store
        .reserve_cost(&c, &amended.id, "a", 1, "new", Some(0))
        .is_err());
    assert!(store
        .approve(
            &c,
            Budget {
                currency: "USD".into(),
                limit_micros: 249
            }
        )
        .is_err());
}
#[test]
fn restart_releases_only_unsubmitted_holds_and_invalidated_plans_retain_accounting() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("courses.db");
    let store = open(&path);
    let (c, a) = setup(&store, 100);
    store
        .reserve_cost(&c, &a, "a", 1, "held", Some(30))
        .unwrap();
    store
        .reserve_cost(&c, &a, "b", 1, "sent", Some(40))
        .unwrap();
    store.mark_cost_submitted(&c, "sent").unwrap();
    let mut intake = store.get(&c).unwrap().intake;
    intake.goals = "new goals".into();
    store.save_plan(&c, intake, serde_json::json!({})).unwrap();
    assert!(store.mark_cost_submitted(&c, "held").is_err());
    let summary = store.cost_summary(&c).unwrap();
    assert_eq!(summary.authorized_micros, None);
    assert_eq!(summary.remaining_micros, None);
    assert_eq!(summary.held_micros, 70);
    drop(store);
    let store = open(&path);
    assert_eq!(store.reconcile_costs().unwrap(), 2);
    assert_eq!(store.reconcile_costs().unwrap(), 0);
    let summary = store.cost_summary(&c).unwrap();
    assert_eq!(summary.held_micros, 40);
    assert_eq!(summary.unknown_count, 1);
    assert!(store.release_cost(&c, "sent").is_err());
    store
        .settle_cost(&c, "sent", Some(0), Usage::default())
        .unwrap();
    store
        .approve(
            &c,
            Budget {
                currency: "EUR".into(),
                limit_micros: 0,
            },
        )
        .unwrap();
    assert_eq!(
        store.cost_summary(&c).unwrap().currency.as_deref(),
        Some("EUR")
    );
}
#[test]
fn explicit_amendment_acknowledges_old_overrun_without_resetting_total_spend() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(&dir.path().join("courses.db"));
    let (c, a) = setup(&store, 100);
    store.reserve_cost(&c, &a, "a", 1, "old", Some(10)).unwrap();
    store.mark_cost_submitted(&c, "old").unwrap();
    store
        .settle_cost(&c, "old", Some(20), Usage::default())
        .unwrap();
    assert!(store
        .reserve_cost(&c, &a, "b", 1, "blocked", Some(1))
        .is_err());
    let revised = store
        .approve(
            &c,
            Budget {
                currency: "USD".into(),
                limit_micros: 110,
            },
        )
        .unwrap();
    store
        .begin_task(&c, &revised.id, "b", TaskKind::Text)
        .unwrap();
    store
        .begin_task(&c, &revised.id, "c", TaskKind::Text)
        .unwrap();
    store
        .reserve_cost(&c, &revised.id, "b", 1, "amended", Some(90))
        .unwrap();
    assert!(store
        .reserve_cost(&c, &revised.id, "c", 1, "excess", Some(1))
        .is_err());
    assert_eq!(store.cost_summary(&c).unwrap().known_micros, 20);
    assert_eq!(store.cost_summary(&c).unwrap().remaining_micros, Some(0));
    assert!(store
        .approve(
            &c,
            Budget {
                currency: "EUR".into(),
                limit_micros: 110
            }
        )
        .is_err());
}
#[test]
fn checked_totals_fail_closed_but_actual_reports_remain_durable() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("courses.db");
    let store = open(&path);
    let (c, a) = setup(&store, i64::MAX);
    store
        .reserve_cost(&c, &a, "a", 1, "huge", Some(i64::MAX))
        .unwrap();
    assert!(store
        .reserve_cost(&c, &a, "b", 1, "overflow", Some(1))
        .is_err());
    store.mark_cost_submitted(&c, "huge").unwrap();
    store
        .settle_cost(&c, "huge", Some(i64::MAX), Usage::default())
        .unwrap();
    store.reserve_cost(&c, &a, "b", 1, "late", Some(0)).unwrap();
    store.mark_cost_submitted(&c, "late").unwrap();
    assert!(store
        .settle_cost(&c, "late", Some(-1), Usage::default())
        .is_err());
    assert!(store
        .settle_cost(
            &c,
            "late",
            Some(1),
            Usage {
                input_tokens: Some(u64::MAX),
                ..Usage::default()
            }
        )
        .is_err());
    assert!(store
        .settle_cost(
            &c,
            "late",
            Some(1),
            Usage {
                provider_request_id: Some("x".repeat(257)),
                ..Usage::default()
            }
        )
        .is_err());
    assert_eq!(
        store
            .settle_cost(&c, "late", Some(1), Usage::default())
            .unwrap()
            .actual_micros,
        Some(1)
    );
    drop(store);
    let store = open(&path);
    assert_eq!(
        store
            .settle_cost(&c, "late", Some(1), Usage::default())
            .unwrap()
            .actual_micros,
        Some(1)
    );
    assert!(store.cost_summary(&c).is_err());
    assert!(store
        .reserve_cost(&c, &a, "c", 1, "blocked", Some(0))
        .is_err());
}
#[test]
fn held_request_cannot_submit_after_task_ends_and_late_overrun_needs_later_approval() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(&dir.path().join("courses.db"));
    let (c, a) = setup(&store, 100);
    store
        .reserve_cost(&c, &a, "a", 1, "ended", Some(0))
        .unwrap();
    store
        .complete(&c, &a, "a", 1, serde_json::json!({}))
        .unwrap();
    store
        .reserve_cost(&c, &a, "a", 1, "ended", Some(0))
        .unwrap();
    assert!(store.mark_cost_submitted(&c, "ended").is_err());
    store.release_cost(&c, "ended").unwrap();
    store
        .reserve_cost(&c, &a, "b", 1, "remote", Some(10))
        .unwrap();
    store.mark_cost_submitted(&c, "remote").unwrap();
    let b = store
        .approve(
            &c,
            Budget {
                currency: "USD".into(),
                limit_micros: 110,
            },
        )
        .unwrap();
    store.begin_task(&c, &b.id, "c", TaskKind::Text).unwrap();
    store
        .settle_cost(&c, "remote", Some(20), Usage::default())
        .unwrap();
    assert!(store
        .reserve_cost(&c, &b.id, "c", 1, "blocked", Some(1))
        .is_err());
    let d = store
        .approve(
            &c,
            Budget {
                currency: "USD".into(),
                limit_micros: 120,
            },
        )
        .unwrap();
    store.begin_task(&c, &d.id, "c", TaskKind::Text).unwrap();
    store
        .reserve_cost(&c, &d.id, "c", 1, "approved", Some(1))
        .unwrap();
}
#[test]
fn approval_after_late_settlement_in_unapproved_revision_acknowledges_cost() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(&dir.path().join("courses.db"));
    let (c, a) = setup(&store, 100);
    store.reserve_cost(&c, &a, "a", 1, "old", Some(10)).unwrap();
    store.mark_cost_submitted(&c, "old").unwrap();
    let mut intake = store.get(&c).unwrap().intake;
    intake.goals = "changed".into();
    let draft = store.save_plan(&c, intake, serde_json::json!({})).unwrap();
    assert!(draft.active_approval_id.is_none());
    store
        .settle_cost(&c, "old", Some(20), Usage::default())
        .unwrap();
    let approved = store
        .approve(
            &c,
            Budget {
                currency: "USD".into(),
                limit_micros: 100,
            },
        )
        .unwrap();
    assert_eq!(approved.revision, draft.revision);
    store
        .begin_task(&c, &approved.id, "b", TaskKind::Text)
        .unwrap();
    store
        .reserve_cost(&c, &approved.id, "b", 1, "new", Some(80))
        .unwrap();
    assert_eq!(store.cost_summary(&c).unwrap().remaining_micros, Some(0));
}
