use super::{Action, ButtonIvars, Expansion, Presentation, RevisionGate, State};
use std::{cell::RefCell, rc::Rc};

#[test]
fn attention_rich_card_preserves_source_and_uses_millisecond_age() {
    assert_eq!(
        super::source_parts("Network Architect · /bin/zsh"),
        ("Network Architect", "/bin/zsh")
    );
    assert_eq!(super::source_parts("Terminal"), ("Terminal", ""));
    assert_eq!(super::age_label(120_000, 180_000), "1m ago");
    assert_eq!(super::age_label(200_000, 180_000), "now");
    assert_eq!(super::age_label(0, 3_600_000), "1h ago");
    assert_eq!(super::age_label(0, 86_400_000), "1d ago");
}

#[test]
fn attention_renderer_rejects_late_equal_and_pre_disable_revisions() {
    let mut gate = RevisionGate::default();
    assert!(gate.accept(0), "initial revision zero is valid");
    assert!(gate.accept(10));
    assert!(!gate.accept(10), "same projection is idempotent");
    assert!(!gate.accept(9));
    assert!(
        gate.accept(11),
        "disabled revision advances the same watermark"
    );
    // UI destruction never resets this gate; a queued enabled revision stays obsolete.
    assert!(!gate.accept(10));
    assert!(!gate.accept(11));
    assert!(gate.accept(12));
}

#[test]
fn attention_native_detach_preserves_watermark_and_preview_generation() {
    let mut state = State::default();
    assert!(state.revision.accept(42));
    state.expansion.keyboard();
    state.preview_revision = Some(7);
    state.preview_sequence = 7;
    state.preview_dismissed = true;
    assert!(state.detach_native().is_none());
    assert!(!state.revision.accept(41));
    assert!(!state.revision.accept(42));
    assert!(state.revision.accept(43));
    assert_eq!(state.preview_sequence, 7);
    assert!(state.preview_revision.is_none());
    assert!(!state.preview_dismissed);
    assert!(!state.expansion.expanded && !state.expansion.keyboard_locked);
    assert!(
        state.detach_native().is_none(),
        "native destruction is idempotent"
    );
    assert!(!state.revision.accept(42));
}

#[test]
fn attention_public_api_rejects_worker_thread_without_creating_native_ui() {
    std::thread::spawn(|| {
        assert!(super::present(
            Presentation {
                enabled: false,
                revision: 0,
                items: Vec::new()
            },
            |_| {}
        )
        .is_err());
        for expanded in [false, true] {
            for keyboard in [false, true] {
                assert!(super::set_expanded(expanded, keyboard).is_err());
            }
        }
        assert!(super::expand_for_keyboard().is_err());
        assert!(super::destroy().is_err());
        assert!(super::show_preview(|| {}).is_err());
        assert!(super::expand_preview().is_err());
        assert!(super::hide_preview().is_err());
        assert!(super::destroy_preview().is_err());
        assert!(super::preview_info().is_err());
    })
    .join()
    .expect("worker guard must not panic");
}

#[test]
fn attention_keyboard_expansion_survives_pointer_exit_until_escape() {
    let mut expansion = Expansion::default();
    expansion.hover(true);
    assert!(expansion.expanded);
    expansion.hover(false);
    assert!(!expansion.expanded);
    expansion.keyboard();
    expansion.hover(false);
    assert!(expansion.expanded && expansion.keyboard_locked);
    expansion.escape();
    assert!(!expansion.expanded && !expansion.keyboard_locked);
    expansion.hover(true);
    expansion.hover(false);
    assert!(!expansion.expanded);
}

#[test]
fn attention_actions_carry_owned_notice_identity_not_row_position() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let recorded = calls.clone();
    let callback: super::ActionCallback = Rc::new(move |action| recorded.borrow_mut().push(action));
    let mut rows = [
        ButtonIvars {
            action: Action::Activate("first-incident".into()),
            callback: callback.clone(),
        },
        ButtonIvars {
            action: Action::Dismiss("second-incident".into()),
            callback,
        },
    ];
    rows.reverse();
    rows[0].dispatch();
    rows[1].dispatch();
    assert_eq!(
        *calls.borrow(),
        [
            Action::Dismiss("second-incident".into()),
            Action::Activate("first-incident".into())
        ]
    );
}
