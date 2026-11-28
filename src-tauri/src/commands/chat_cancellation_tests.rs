use super::*;

#[test]
fn general_stream_stops_forwarding_only_the_cancelled_run() {
    let flags = flags();
    let a = Registration::register(flags.clone(), "tab", Some("a")).unwrap();
    let b = Registration::register(flags.clone(), "tab", Some("b")).unwrap();
    let delivered = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = delivered.clone();
    let channel = tauri::ipc::Channel::<super::super::AgentChatEvent>::new(move |_| {
        count.fetch_add(1, Ordering::AcqRel);
        Ok(())
    });
    assert!(super::super::forward_general_token(&a.flag(), &channel, "before".into()).is_ok());
    request_cancel(&flags, "tab", Some("a")).unwrap();
    assert!(super::super::forward_general_token(&a.flag(), &channel, "discard".into()).is_err());
    assert!(super::super::forward_general_token(&b.flag(), &channel, "other run".into()).is_ok());
    assert_eq!(delivered.load(Ordering::Acquire), 2);
}

fn flags() -> Flags {
    Arc::new(Mutex::new(HashMap::new()))
}

fn cancelled(registration: &Registration) -> bool {
    registration.flag().load(Ordering::Acquire)
}

#[test]
fn exact_cancellation_does_not_cancel_another_run_on_same_tab() {
    let flags = flags();
    let a = Registration::register(flags.clone(), "tab", Some("a")).unwrap();
    let b = Registration::register(flags.clone(), "tab", Some("b")).unwrap();
    assert!(request_cancel(&flags, "tab", Some("a")).unwrap());
    assert!(cancelled(&a));
    assert!(!cancelled(&b));
    assert!(!request_cancel(&flags, "other-tab", Some("b")).unwrap());
    assert!(!cancelled(&b));
}

#[test]
fn old_drop_preserves_latest_legacy_alias() {
    let flags = flags();
    let a = Registration::register(flags.clone(), "tab", Some("a")).unwrap();
    let b = Registration::register(flags.clone(), "tab", Some("b")).unwrap();
    drop(a);
    assert!(request_cancel(&flags, "tab", None).unwrap());
    assert!(cancelled(&b));
    assert!(!request_cancel(&flags, "tab", Some("a")).unwrap());
}

#[test]
fn drop_removes_run_and_legacy_alias_without_stale_cancellation() {
    let flags = flags();
    let run = Registration::register(flags.clone(), "tab", Some("run")).unwrap();
    let old_flag = run.flag();
    drop(run);
    assert!(!request_cancel(&flags, "tab", Some("run")).unwrap());
    assert!(!request_cancel(&flags, "tab", None).unwrap());
    assert!(!old_flag.load(Ordering::Acquire));
    let replacement = Registration::register(flags.clone(), "tab", Some("run")).unwrap();
    assert!(request_cancel(&flags, "tab", Some("run")).unwrap());
    assert!(cancelled(&replacement));
    assert!(!old_flag.load(Ordering::Acquire));
}

#[test]
fn duplicate_live_run_is_rejected_without_replacing_owner() {
    let flags = flags();
    let owner = Registration::register(flags.clone(), "tab", Some("run")).unwrap();
    assert!(Registration::register(flags.clone(), "tab", Some("run")).is_err());
    assert!(request_cancel(&flags, "tab", Some("run")).unwrap());
    assert!(cancelled(&owner));
    let other = Registration::register(flags.clone(), "other-tab", Some("run")).unwrap();
    assert!(!cancelled(&other));
}

#[test]
fn invalid_ids_are_rejected_without_changing_latest_owner() {
    let flags = flags();
    let owner = Registration::register(flags.clone(), "tab", Some("run")).unwrap();
    for invalid in [
        "".to_owned(),
        "x".repeat(257),
        "a\n".into(),
        "a\0".into(),
        "a\u{7f}".into(),
    ] {
        assert!(Registration::register(flags.clone(), &invalid, Some("run")).is_err());
        assert!(Registration::register(flags.clone(), "tab", Some(&invalid)).is_err());
        assert!(request_cancel(&flags, &invalid, Some("run")).is_err());
        assert!(request_cancel(&flags, "tab", Some(&invalid)).is_err());
    }
    assert!(!cancelled(&owner));
    assert!(request_cancel(&flags, "tab", None).unwrap());
    assert!(cancelled(&owner));
}

#[test]
fn legacy_registration_and_cancel_keep_latest_slot_behavior() {
    let flags = flags();
    let a = Registration::register(flags.clone(), "tab", None).unwrap();
    let b = Registration::register(flags.clone(), "tab", None).unwrap();
    drop(a);
    assert!(request_cancel(&flags, "tab", None).unwrap());
    assert!(cancelled(&b));
    drop(b);
    assert!(!request_cancel(&flags, "tab", None).unwrap());
}

#[test]
fn legacy_registration_does_not_replace_an_exact_run_owner() {
    let flags = flags();
    let exact = Registration::register(flags.clone(), "tab", Some("run")).unwrap();
    let legacy = Registration::register(flags.clone(), "tab", None).unwrap();
    assert!(request_cancel(&flags, "tab", Some("run")).unwrap());
    assert!(cancelled(&exact));
    assert!(!cancelled(&legacy));
    drop(exact);
    assert!(request_cancel(&flags, "tab", None).unwrap());
    assert!(cancelled(&legacy));
}
