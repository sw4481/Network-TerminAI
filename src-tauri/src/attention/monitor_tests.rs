use super::*;

fn source(generation: &str) -> AttentionSource {
    AttentionSource::Terminal {
        backend_pty_id: "pty-1".into(),
        pty_generation: generation.into(),
    }
}

#[test]
fn repeats_are_deduplicated_and_resume_matches_the_opaque_incident() {
    let mut streams = DeviceStreams::default();
    let source = source("one");
    let first = streams
        .push_output(&source, "epoch", b"Password:", false)
        .remove(0);
    assert_eq!(first.kind, Some(RequestKind::Password));
    assert!(first.incident_id.starts_with("device:"));
    assert!(!first.incident_id.contains("pty-1"));
    assert!(streams
        .push_output(&source, "epoch", b"\rPassword:", false)
        .is_empty());
    streams.note_successful_input(&source, "epoch", b"secret\r");
    assert!(streams
        .push_output(&source, "epoch", b"secret\r\n", false)
        .is_empty());
    let resumed = streams.push_output(&source, "epoch", b"Router#", false);
    assert_eq!(
        resumed,
        vec![Decoded {
            epoch: "epoch".into(),
            incident_id: first.incident_id,
            kind: None
        }]
    );
}

#[test]
fn capture_clears_existing_pager_and_suppresses_new_pager_only() {
    let mut streams = DeviceStreams::default();
    let source = source("one");
    let first = streams
        .push_output(&source, "epoch", b"--More--", false)
        .remove(0);
    assert_eq!(
        streams.push_output(&source, "epoch", b"", true),
        vec![Decoded {
            epoch: "epoch".into(),
            incident_id: first.incident_id.clone(),
            kind: None
        }]
    );
    assert!(streams
        .push_output(&source, "epoch", b"--More--", true)
        .is_empty());
    let password = streams.push_output(&source, "epoch", b"Password:", true);
    assert_eq!(password.len(), 1);
    assert_eq!(password[0].kind, Some(RequestKind::Password));
    streams.reset_source(&source);
    assert!(streams
        .push_output(&source, "epoch", b"--More--", true)
        .is_empty());
    let next = streams.push_output(&source, "epoch", b"--More--", false);
    assert_eq!(next[0].kind, Some(RequestKind::Pager));
    assert_ne!(next[0].incident_id, first.incident_id);
}

#[test]
fn capture_does_not_clear_confirmation() {
    let mut streams = DeviceStreams::default();
    let source = source("one");
    let first = streams.push_output(&source, "epoch", b"Proceed? [confirm]", true);
    assert_eq!(first[0].kind, Some(RequestKind::Confirmation));
    assert!(streams.push_output(&source, "epoch", b"", true).is_empty());
    streams.note_successful_input(&source, "epoch", b"\r");
    let resumed = streams.push_output(&source, "epoch", b"\r\nRouter#", true);
    assert_eq!(resumed[0].incident_id, first[0].incident_id);
    assert_eq!(resumed[0].kind, None);
}

#[test]
fn new_epoch_generation_and_reset_never_reuse_an_incident_id() {
    let mut streams = DeviceStreams::default();
    let one = source("one");
    let first = streams
        .push_output(&one, "old", b"Password:", false)
        .remove(0);
    let second = streams
        .push_output(&one, "new", b"Password:", false)
        .remove(0);
    assert_eq!(first.epoch, "old"); // captured actions are never retagged
    assert_eq!(second.epoch, "new");
    assert_ne!(first.incident_id, second.incident_id);
    let two = source("two");
    let third = streams
        .push_output(&two, "new", b"Password:", false)
        .remove(0);
    assert_eq!(streams.len(), 1);
    assert_ne!(third.incident_id, second.incident_id);
    streams.reset_source(&two);
    assert!(streams.is_empty());
    let fourth = streams
        .push_output(&two, "new", b"Password:", false)
        .remove(0);
    assert_ne!(fourth.incident_id, third.incident_id);
}

#[test]
fn wrong_epoch_input_never_arms_submission_and_input_alone_allocates_nothing() {
    let mut streams = DeviceStreams::default();
    let source = source("one");
    streams.note_successful_input(&source, "epoch", b"\r");
    assert!(streams.is_empty());
    streams.push_output(&source, "new", b"Password:", false);
    streams.note_successful_input(&source, "old", b"\r");
    assert!(streams
        .push_output(&source, "new", b"\r\nRouter#", false)
        .is_empty());
}

#[test]
fn cleanup_is_exact_source_and_clear_drops_all_decoder_state() {
    let mut streams = DeviceStreams::default();
    let one = source("one");
    let two = AttentionSource::Terminal {
        backend_pty_id: "pty-2".into(),
        pty_generation: "one".into(),
    };
    streams.push_output(&one, "epoch", b"Password:", false);
    let other = streams
        .push_output(&two, "epoch", b"--More--", false)
        .remove(0);
    streams.reset_source(&source("stale"));
    assert_eq!(streams.len(), 2);
    streams.reset_source(&one);
    assert_eq!(streams.len(), 1);
    streams.note_successful_input(&two, "epoch", b" ");
    let resumed = streams.push_output(&two, "epoch", b"\r\x1b[2KRouter#", false);
    assert_eq!(resumed[0].incident_id, other.incident_id);
    streams.clear();
    assert!(streams.is_empty());
}

#[test]
fn non_terminal_sources_never_allocate_decoders() {
    let mut streams = DeviceStreams::default();
    let source = AttentionSource::AgentPanel {
        tab_id: "tab".into(),
        agent_id: "agent".into(),
    };
    assert!(streams
        .push_output(&source, "epoch", b"Password:", false)
        .is_empty());
    assert!(streams.is_empty());
}
