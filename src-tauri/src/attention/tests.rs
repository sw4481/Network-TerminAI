use super::*;

fn source() -> AttentionSource {
    AttentionSource::AgentPanel {
        tab_id: "tab".into(),
        agent_id: "general".into(),
    }
}
fn send(
    m: &AttentionManager,
    run: &str,
    sequence: u64,
    signal: AttentionSignal,
    incident: Option<&str>,
) -> Result<AttentionSnapshot, AttentionError> {
    m.publish(AttentionPublication {
        epoch: m.snapshot().epoch,
        source: source(),
        run_id: run.into(),
        sequence,
        signal,
        incident_id: incident.map(str::to_owned),
        reason: None,
    })
}
fn enabled() -> AttentionManager {
    let m = AttentionManager::new();
    m.set_enabled(true);
    m
}

#[test]
fn disabled_rejects_publication() {
    let m = AttentionManager::new();
    assert_eq!(
        send(&m, "a", 1, AttentionSignal::Started, None),
        Err(AttentionError::Disabled)
    );
    assert!(m.snapshot().notices.is_empty());
}
#[test]
fn enable_epochs_no_backfill() {
    let m = enabled();
    let epoch = m.snapshot().epoch;
    send(&m, "a", 1, AttentionSignal::Started, None).unwrap();
    send(&m, "a", 2, AttentionSignal::NeedsInput, Some("p")).unwrap();
    m.set_enabled(false);
    m.set_enabled(true);
    assert!(m.snapshot().notices.is_empty());
    assert_ne!(epoch, m.snapshot().epoch);
    let mut p = AttentionPublication {
        epoch,
        source: source(),
        run_id: "a".into(),
        sequence: 3,
        signal: AttentionSignal::Finished,
        incident_id: None,
        reason: None,
    };
    assert_eq!(m.publish(p.clone()), Err(AttentionError::StaleEpoch));
    p.epoch = m.snapshot().epoch;
    assert_eq!(m.publish(p), Err(AttentionError::StaleRun));
}
#[test]
fn wait_visit_retains_resume_clears() {
    let m = enabled();
    send(&m, "a", 1, AttentionSignal::Started, None).unwrap();
    send(&m, "a", 2, AttentionSignal::NeedsInput, Some("p")).unwrap();
    assert_eq!(m.visit(&source()).notices.len(), 1);
    assert_eq!(
        send(&m, "a", 3, AttentionSignal::Resumed, Some("wrong")),
        Err(AttentionError::StaleIncident)
    );
    assert!(send(&m, "a", 3, AttentionSignal::Resumed, Some("p"))
        .unwrap()
        .notices
        .is_empty());
}
#[test]
fn finished_failed_exact_visit_dismiss_and_duplicate_final() {
    for signal in [AttentionSignal::Finished, AttentionSignal::Failed] {
        let m = enabled();
        send(&m, "a", 1, AttentionSignal::Started, None).unwrap();
        let s = send(&m, "a", 2, signal, None).unwrap();
        let id = s.notices[0].notice_id.clone();
        assert_eq!(
            send(&m, "a", 3, signal, None),
            Err(AttentionError::SettledRun)
        );
        assert!(m.lookup_notice(&id).is_some());
        let other = AttentionSource::AgentPanel {
            tab_id: "other".into(),
            agent_id: "general".into(),
        };
        assert_eq!(m.visit(&other).notices.len(), 1);
        assert!(m.dismiss(&id).notices.is_empty());
        assert!(m.lookup_notice(&id).is_none());
    }
    let m = enabled();
    send(&m, "a", 1, AttentionSignal::Started, None).unwrap();
    send(&m, "a", 2, AttentionSignal::Failed, None).unwrap();
    assert!(m.visit(&source()).notices.is_empty());
}
#[test]
fn oldsequence_oldrun_and_new_approval_protected_from_late_final() {
    let m = enabled();
    send(&m, "a", 1, AttentionSignal::Started, None).unwrap();
    send(&m, "b", 3, AttentionSignal::Started, None).unwrap();
    assert_eq!(
        send(&m, "a", 4, AttentionSignal::Finished, None),
        Err(AttentionError::StaleRun)
    );
    assert_eq!(
        send(&m, "b", 2, AttentionSignal::Failed, None),
        Err(AttentionError::StaleSequence)
    );
    send(&m, "b", 4, AttentionSignal::NeedsInput, Some("new")).unwrap();
    assert_eq!(
        send(&m, "b", 5, AttentionSignal::Finished, None),
        Err(AttentionError::StaleIncident)
    );
    assert_eq!(
        m.visit(&source()).notices[0].kind,
        AttentionKind::NeedsInput
    );
    assert!(send(&m, "b", 6, AttentionSignal::Resumed, Some("new"))
        .unwrap()
        .notices
        .is_empty());
}
#[test]
fn dismiss_repeat_newincident_and_cancellation_not_success() {
    let m = enabled();
    send(&m, "a", 1, AttentionSignal::Started, None).unwrap();
    let s = send(&m, "a", 2, AttentionSignal::NeedsInput, Some("p")).unwrap();
    m.dismiss(&s.notices[0].notice_id);
    assert!(send(&m, "a", 3, AttentionSignal::NeedsInput, Some("p"))
        .unwrap()
        .notices
        .is_empty());
    assert_eq!(
        send(&m, "a", 4, AttentionSignal::NeedsInput, Some("q"))
            .unwrap()
            .notices
            .len(),
        1
    );
    assert!(send(&m, "a", 5, AttentionSignal::Cancelled, Some("q"))
        .unwrap()
        .notices
        .is_empty());
}
#[test]
fn source_context_retains_dismissed_input_and_tracks_resume() {
    let m = enabled();
    assert_eq!(m.source_context(&source()), None);
    send(&m, "a", 1, AttentionSignal::Started, None).unwrap();
    let waiting = send(&m, "a", 2, AttentionSignal::NeedsInput, Some("p")).unwrap();
    m.dismiss(&waiting.notices[0].notice_id);
    assert_eq!(
        m.source_context(&source()),
        Some(AttentionContext {
            run_id: "a".into(),
            sequence: 2,
            pending_incident_id: Some("p".into()),
            settled: false,
        })
    );
    send(&m, "a", 3, AttentionSignal::Resumed, Some("p")).unwrap();
    assert_eq!(
        m.source_context(&source()),
        Some(AttentionContext {
            run_id: "a".into(),
            sequence: 3,
            pending_incident_id: None,
            settled: false,
        })
    );
    send(&m, "a", 4, AttentionSignal::Finished, None).unwrap();
    assert!(m.source_context(&source()).unwrap().settled);
    m.remove_source(&source());
    assert_eq!(m.source_context(&source()), None);
}
#[test]
fn generation_cleanup_priority_static_labels_and_source_cursor() {
    let m = enabled();
    let terminal = |generation: &str| AttentionSource::Terminal {
        backend_pty_id: "pty".into(),
        pty_generation: generation.into(),
    };
    let publish = |source: AttentionSource, sequence, signal, reason| {
        m.publish(AttentionPublication {
            epoch: m.snapshot().epoch,
            run_id: if source == self::source() { "a" } else { "run" }.into(),
            source,
            sequence,
            signal,
            incident_id: Some("incident".into()),
            reason,
        })
        .unwrap()
    };
    for (generation, signal) in [
        ("old", AttentionSignal::Finished),
        ("new", AttentionSignal::Failed),
    ] {
        publish(terminal(generation), 1, AttentionSignal::Started, None);
        publish(terminal(generation), 2, signal, None);
    }
    send(&m, "a", 1, AttentionSignal::Started, None).unwrap();
    send(&m, "a", 2, AttentionSignal::NeedsInput, Some("p")).unwrap();
    assert_eq!(
        m.snapshot()
            .notices
            .iter()
            .map(|n| n.kind)
            .collect::<Vec<_>>(),
        vec![
            AttentionKind::NeedsInput,
            AttentionKind::Failed,
            AttentionKind::Finished
        ]
    );
    m.remove_source(&terminal("old"));
    assert_eq!(m.source_sequence(&terminal("new")), Some(2));
    assert_eq!(m.snapshot().notices.len(), 2);
    send(&m, "a", 3, AttentionSignal::Resumed, Some("p")).unwrap();
    let snapshot = publish(
        source(),
        4,
        AttentionSignal::NeedsInput,
        Some(AttentionReason::DevicePager),
    );
    assert_eq!(snapshot.notices[0].label, "Possible input needed");
    assert_eq!(
        snapshot.notices[0].confidence,
        AttentionConfidence::Heuristic
    );
    let revision = snapshot.revision;
    assert_eq!(m.set_enabled(true).revision, revision);
    m.set_enabled(false);
    assert_eq!(m.source_sequence(&source()), None);
}
#[test]
fn obsolete_final_does_not_settle_a_new_pending_approval() {
    for signal in [AttentionSignal::Finished, AttentionSignal::Failed] {
        for incident in [None, Some("p"), Some("q")] {
            let m = enabled();
            send(&m, "a", 1, AttentionSignal::Started, None).unwrap();
            send(&m, "a", 2, AttentionSignal::NeedsInput, Some("p")).unwrap();
            send(&m, "a", 3, AttentionSignal::Resumed, Some("p")).unwrap();
            send(&m, "a", 4, AttentionSignal::NeedsInput, Some("q")).unwrap();
            let before = m.snapshot();
            assert_eq!(
                send(&m, "a", 5, signal, incident),
                Err(AttentionError::StaleIncident)
            );
            assert_eq!(m.snapshot(), before);
            send(&m, "a", 6, AttentionSignal::Resumed, Some("q")).unwrap();
            let snapshot = send(&m, "a", 7, signal, None).unwrap();
            assert_eq!(
                snapshot.notices[0].kind,
                if signal == AttentionSignal::Failed {
                    AttentionKind::Failed
                } else {
                    AttentionKind::Finished
                }
            );
        }
    }
}
#[test]
fn prior_run_outcome_is_independent_and_exact_source_visit_acknowledges_it() {
    let m = enabled();
    send(&m, "a", 1, AttentionSignal::Started, None).unwrap();
    send(&m, "a", 2, AttentionSignal::Failed, None).unwrap();
    send(&m, "b", 3, AttentionSignal::Started, None).unwrap();
    send(&m, "b", 4, AttentionSignal::NeedsInput, Some("p")).unwrap();
    assert_eq!(
        m.visit(&source()).notices[0].kind,
        AttentionKind::NeedsInput
    );
    assert!(send(&m, "b", 5, AttentionSignal::Resumed, Some("p"))
        .unwrap()
        .notices
        .is_empty());
}
#[test]
fn visit_notice_rejects_stale_ack_and_current_input_ack_preserves_waiting() {
    let m = enabled();
    send(&m, "a", 1, AttentionSignal::Started, None).unwrap();
    let old = send(&m, "a", 2, AttentionSignal::Finished, None)
        .unwrap()
        .notices[0]
        .notice_id
        .clone();
    send(&m, "b", 3, AttentionSignal::Started, None).unwrap();
    let current = send(&m, "b", 4, AttentionSignal::Failed, None).unwrap();
    assert_eq!(m.visit_notice(&source(), &old), current);
    assert_eq!(m.visit_notice(&source(), "unknown"), current);
    let other = AttentionSource::AgentPanel {
        tab_id: "other".into(),
        agent_id: "general".into(),
    };
    assert_eq!(
        m.visit_notice(&other, &current.notices[0].notice_id),
        current
    );
    let cleared = m.visit_notice(&source(), &current.notices[0].notice_id);
    assert!(cleared.notices.is_empty());
    assert_eq!(cleared.revision, current.revision + 1);
    assert_eq!(
        m.visit_notice(&source(), &current.notices[0].notice_id),
        cleared
    );

    send(&m, "c", 5, AttentionSignal::Started, None).unwrap();
    send(&m, "c", 6, AttentionSignal::Finished, None).unwrap();
    send(&m, "d", 7, AttentionSignal::Started, None).unwrap();
    let waiting = send(&m, "d", 8, AttentionSignal::NeedsInput, Some("p")).unwrap();
    let acknowledged = m.visit_notice(&source(), &waiting.notices[0].notice_id);
    assert_eq!(acknowledged.notices, waiting.notices);
    assert_eq!(acknowledged.revision, waiting.revision + 1);
    assert_eq!(
        m.visit_notice(&source(), &waiting.notices[0].notice_id),
        acknowledged
    );
    assert!(send(&m, "d", 9, AttentionSignal::Resumed, Some("p"))
        .unwrap()
        .notices
        .is_empty());
}
#[test]
fn remove_tab_only_removes_matching_agent_sources_and_is_idempotent() {
    let m = enabled();
    let sources = [
        source(),
        AttentionSource::AgentPanel {
            tab_id: "tab".into(),
            agent_id: "other-agent".into(),
        },
        AttentionSource::AgentPanel {
            tab_id: "other-tab".into(),
            agent_id: "general".into(),
        },
        AttentionSource::Terminal {
            backend_pty_id: "tab".into(),
            pty_generation: "old".into(),
        },
        AttentionSource::Terminal {
            backend_pty_id: "tab".into(),
            pty_generation: "new".into(),
        },
    ];
    for source in &sources {
        for (sequence, signal) in [
            (1, AttentionSignal::Started),
            (2, AttentionSignal::NeedsInput),
        ] {
            m.publish(AttentionPublication {
                epoch: m.snapshot().epoch,
                source: source.clone(),
                run_id: "run".into(),
                sequence,
                signal,
                incident_id: Some("pending".into()),
                reason: None,
            })
            .unwrap();
        }
    }
    // Hidden pending incidents and source cursors must be removed too.
    let notice = m
        .snapshot()
        .notices
        .into_iter()
        .find(|n| n.source == sources[0])
        .unwrap();
    m.dismiss(&notice.notice_id);
    let before = m.snapshot().revision;
    let after = m.remove_tab("tab");
    assert_eq!(after.revision, before + 1);
    assert_eq!(after.notices.len(), 3);
    for source in &sources[..2] {
        assert_eq!(m.source_context(source), None);
    }
    for source in &sources[2..] {
        assert_eq!(m.source_sequence(source), Some(2));
        assert!(after.notices.iter().any(|n| &n.source == source));
    }
    assert_eq!(m.remove_tab("tab"), after);
    assert_eq!(m.remove_tab("missing"), after);
}
#[test]
fn bounded_source_lifecycle() {
    let m = enabled();
    for i in 1..100 {
        send(&m, &i.to_string(), i * 3, AttentionSignal::Started, None).unwrap();
        send(
            &m,
            &i.to_string(),
            i * 3 + 1,
            AttentionSignal::Finished,
            None,
        )
        .unwrap();
        assert_eq!(m.source_sequence(&source()), Some(i * 3 + 1));
        assert_eq!(m.snapshot().notices.len(), 1);
    }
    m.remove_source(&source());
    assert_eq!(m.source_sequence(&source()), None);
    assert!(m.snapshot().notices.is_empty());
}
