//! Developer-only T1 native check; no database, sidecar, hooks or terminal data.
//! cargo run --manifest-path src-tauri/Cargo.toml --locked --example attention_preview
//! Add -- --interactive for manual pointer/VoiceOver checks (Ctrl-C exits).

#[cfg(target_os = "macos")]
// The library checks the full production API; this standalone fixture uses preview wrappers.
#[expect(
    dead_code,
    reason = "production-only entry points are unused by the standalone preview"
)]
#[path = "../src/attention/macos.rs"]
mod macos;

#[cfg(target_os = "macos")]
fn main() {
    use objc2::rc::Retained;
    use objc2_app_kit::{
        NSApplication, NSApplicationActivationPolicy, NSButton, NSEvent, NSEventMask,
        NSEventModifierFlags, NSEventType, NSView, NSWorkspace,
    };
    use objc2_foundation::{MainThreadMarker, NSDate, NSDefaultRunLoopMode, NSPoint};
    use std::{cell::Cell, rc::Rc};

    fn native_buttons(view: &NSView) -> Vec<Retained<NSButton>> {
        let initial: Retained<NSView> = view.into();
        let mut pending = vec![initial];
        let mut found = Vec::new();
        while let Some(view) = pending.pop() {
            pending.extend(view.subviews().iter());
            if let Ok(button) = view.downcast::<NSButton>() {
                found.push(button);
            }
        }
        found
    }

    fn pump(app: &NSApplication) {
        let until = NSDate::dateWithTimeIntervalSinceNow(0.2);
        // Dispatch real AppKit events; running NSRunLoop alone does not draw all native controls.
        while let Some(event) = app.nextEventMatchingMask_untilDate_inMode_dequeue(
            NSEventMask::Any,
            Some(&until),
            unsafe { NSDefaultRunLoopMode },
            true,
        ) {
            app.sendEvent(&event);
        }
        app.updateWindows();
    }
    let mtm = MainThreadMarker::new().expect("main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    app.finishLaunching();
    let frontmost = || {
        NSWorkspace::sharedWorkspace()
            .frontmostApplication()
            .map(|application| application.processIdentifier())
    };
    let original_frontmost = frontmost();
    let calls = Rc::new(Cell::new(0));
    let callback_calls = calls.clone();
    macos::show_preview(move || callback_calls.set(callback_calls.get() + 1)).expect("show");
    pump(&app);
    let small = macos::preview_info().unwrap().expect("preview exists");
    assert!(small.visible, "native panel must be visible");
    assert!(!small.key, "appearance must not make panel key");
    assert_eq!(
        frontmost(),
        original_frontmost,
        "appearance must not activate app"
    );
    assert_eq!(calls.get(), 0, "appearance is not source activation");
    println!(
        "native appearance: visible, non-key, frontmost unchanged; frame={:?}",
        small.frame
    );

    if std::env::args().any(|arg| arg == "--interactive") {
        if std::env::args().any(|arg| arg == "--expanded") {
            macos::expand_preview().expect("intentional interactive expansion");
        }
        let windows = app.windows();
        if let Some(window) = windows
            .iter()
            .find(|window| window.windowNumber() == small.window_number)
        {
            let view = window.contentView().expect("content view");
            println!(
                "native tracking: visible_rect={:?}, areas={}, accepts_moves={}, ignores_mouse={}",
                view.visibleRect(),
                view.trackingAreas().len(),
                window.acceptsMouseMovedEvents(),
                window.ignoresMouseEvents()
            );
        }
        println!(
            "Synthetic preview only. window_number={}. Hover to expand. Ctrl-C exits.",
            small.window_number
        );
        app.run();
        return;
    }
    if std::env::args().any(|arg| arg == "--verify-hover") {
        // Start collapsed and non-key: explicit expansion would mask inactive-hover failures.
        let driver = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("examples/attention_hover_check.swift");
        let mut child = std::process::Command::new("swift")
            .arg(driver)
            .arg(small.window_number.to_string())
            .spawn()
            .expect("start developer pointer check");
        let status = loop {
            if let Some(status) = child.try_wait().expect("pointer check status") {
                break status;
            }
            pump(&app);
        };
        if !status.success() {
            eprintln!(
                "Native state after failed pointer check: {:?}",
                macos::preview_info()
            );
        }
        assert!(
            status.success(),
            "actual inactive tracking-area hover check must pass"
        );
        assert!(
            !macos::preview_info().unwrap().unwrap().key,
            "hover must never make panel key"
        );
        assert_eq!(
            frontmost(),
            original_frontmost,
            "hover must not activate app"
        );
    }
    macos::expand_preview().expect("expand");
    pump(&app);
    let expanded = macos::preview_info().unwrap().unwrap();
    assert!(expanded.frame.2 > small.frame.2);
    assert!(
        expanded.actions_visible,
        "expanded native actions must not be hidden"
    );
    for (x, y, width, height) in [expanded.source_frame, expanded.dismiss_frame] {
        assert!(
            x >= 0.0 && y >= 0.0 && x + width <= expanded.frame.2 && y + height <= expanded.frame.3,
            "native actions must fit actual panel bounds"
        );
    }
    assert_eq!(calls.get(), 0, "expansion is not source activation");
    let windows = app.windows();
    let window = windows
        .iter()
        .find(|window| window.windowNumber() == expanded.window_number)
        .expect("panel registered with AppKit");
    let view = window.contentView().expect("content view");
    // Exercise native hover selectors independently of the explicit keyboard expansion API.
    for (kind, expected_width) in [
        (NSEventType::MouseExited, expanded.frame.2),
        (NSEventType::MouseEntered, expanded.frame.2),
    ] {
        // SAFETY: No userData, nil graphics context; event belongs to this synthetic panel.
        let event = unsafe {
            NSEvent::enterExitEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_trackingNumber_userData(
                kind, NSPoint::ZERO, NSEventModifierFlags::empty(), 0.0,
                expanded.window_number, None, 0, 0, std::ptr::null_mut(),
            )
        }.expect("synthetic hover event");
        if kind == NSEventType::MouseEntered {
            view.mouseEntered(&event);
        } else {
            view.mouseExited(&event);
        }
        assert_eq!(
            macos::preview_info().unwrap().unwrap().frame.2,
            expected_width
        );
    }
    macos::set_expanded(false, true).expect("Escape collapses keyboard expansion");
    assert_eq!(
        macos::preview_info().unwrap().unwrap().frame.2,
        small.frame.2
    );
    macos::expand_preview().expect("reopen native actions");
    pump(&app);
    let buttons = native_buttons(&view);
    let source = buttons
        .iter()
        .find(|button| {
            button
                .title()
                .to_string()
                .starts_with("Open Synthetic terminal")
        })
        .expect("native source button");
    // SAFETY: A nil sender has no type requirement; the retained button stays alive during the click.
    unsafe { source.performClick(None) };
    assert_eq!(calls.get(), 1, "explicit source activates once");
    let dismiss = buttons
        .iter()
        .find(|button| button.title().to_string().starts_with("Dismiss"))
        .expect("native dismiss button");
    // SAFETY: A nil sender has no type requirement; the retained button stays alive during the click.
    unsafe { dismiss.performClick(None) };
    pump(&app);
    let dismissed = macos::preview_info().unwrap().unwrap();
    assert!(dismissed.dismissed && !dismissed.visible);
    assert_eq!(calls.get(), 1, "dismiss is not source activation");
    macos::show_preview(|| panic!("dismissed source must stay dismissed")).unwrap();
    assert!(!macos::preview_info().unwrap().unwrap().visible);
    macos::hide_preview().unwrap();
    macos::destroy_preview().unwrap();
    macos::destroy_preview().unwrap();
    assert!(macos::preview_info().unwrap().is_none());
    println!(
        "native controls: source callback, independent dismiss, no resurrection, cleanup: PASS"
    );
    macos::show_preview(|| macos::destroy_preview().expect("destroy inside action")).unwrap();
    macos::expand_preview().unwrap();
    let number = macos::preview_info().unwrap().unwrap().window_number;
    let destructive_source = {
        let windows = app.windows();
        let panel = windows
            .iter()
            .find(|window| window.windowNumber() == number)
            .unwrap();
        let view = panel.contentView().unwrap();
        native_buttons(&view)
            .into_iter()
            .find(|button| {
                button
                    .title()
                    .to_string()
                    .starts_with("Open Synthetic terminal")
            })
            .expect("destructive source action")
    };
    // SAFETY: Retained button, nil sender. The action deliberately destroys its own panel.
    unsafe { destructive_source.performClick(None) };
    assert!(macos::preview_info().unwrap().is_none());
    println!("native destructive source callback: PASS");
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("Native attention preview requires macOS.");
    std::process::exit(1);
}
