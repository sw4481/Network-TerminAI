//! Main-thread native projection only. The coordinator supplies sanitized, ordered items
//! and validates every action against the authoritative model. Nothing enables collection here.
use std::{cell::RefCell, rc::Rc};

use objc2::{
    define_class, msg_send, rc::Retained, runtime::AnyObject, sel, AnyThread, DefinedClass,
    MainThreadOnly,
};
use objc2_app_kit::{
    NSAccessibility, NSAppearance, NSAppearanceCustomization, NSAppearanceNameVibrantDark,
    NSApplicationDidChangeScreenParametersNotification, NSBackingStoreType, NSButton, NSColor,
    NSEvent, NSFloatingWindowLevel, NSFont, NSLineBreakMode, NSPanel, NSScreen, NSScrollView,
    NSScrollerStyle, NSTextField, NSTrackingArea, NSTrackingAreaOptions, NSView,
    NSWindowCollectionBehavior, NSWindowDidChangeBackingPropertiesNotification, NSWindowStyleMask,
    NSWorkspace, NSWorkspaceDidWakeNotification, NSWorkspaceScreensDidWakeNotification,
};
use objc2_foundation::{
    ns_string, MainThreadMarker, NSNotification, NSNotificationCenter, NSObjectProtocol, NSPoint,
    NSRect, NSSize, NSString,
};

#[path = "geometry.rs"]
mod geometry;
use geometry::{content_layout, panel_frame, panel_frame_for_rows, Rect, ROW_HEIGHT};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub notice_id: String,
    pub source_label: String,
    pub status: String,
    pub preview: Option<String>,
    pub kind: String,
    pub timestamp: u64,
}

#[derive(Clone, Debug)]
pub struct Presentation {
    pub enabled: bool,
    pub revision: u64,
    pub items: Vec<Item>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Activate(String),
    Dismiss(String),
}

type ActionCallback = Rc<dyn Fn(Action)>;

#[derive(Default)]
struct RevisionGate(Option<u64>);
impl RevisionGate {
    fn accept(&mut self, revision: u64) -> bool {
        if self.0.is_some_and(|last| revision <= last) {
            return false;
        }
        self.0 = Some(revision);
        true
    }
}

#[derive(Default)]
struct Expansion {
    expanded: bool,
    keyboard_locked: bool,
}
impl Expansion {
    fn hover(&mut self, inside: bool) {
        self.expanded = inside || self.keyboard_locked;
    }
    fn keyboard(&mut self) {
        self.expanded = true;
        self.keyboard_locked = true;
    }
    fn escape(&mut self) {
        self.expanded = false;
        self.keyboard_locked = false;
    }
}

struct ButtonIvars {
    action: Action,
    callback: ActionCallback,
}
impl ButtonIvars {
    fn dispatch(&self) {
        let action = self.action.clone();
        let callback = self.callback.clone();
        callback(action);
    }
}

define_class!(
    // SAFETY: NSButton has no additional subclassing requirements; ivars own immutable action data.
    #[unsafe(super = NSButton)]
    #[thread_kind = MainThreadOnly]
    #[ivars = ButtonIvars]
    struct NoticeButton;
    unsafe impl NSObjectProtocol for NoticeButton {}
    impl NoticeButton {
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool { true }
        #[unsafe(method(becomeFirstResponder))]
        fn become_first_responder(&self) -> bool {
            // SAFETY: Standard superclass implementation with the unchanged receiver.
            let accepted: bool = unsafe { msg_send![super(self), becomeFirstResponder] };
            if accepted { self.scrollRectToVisible(self.bounds()); }
            accepted
        }
    }
);

define_class!(
    // SAFETY: NSPanel has no additional subclassing requirements. All selectors match AppKit.
    #[unsafe(super = NSPanel)]
    #[thread_kind = MainThreadOnly]
    struct AttentionPanel;
    unsafe impl NSObjectProtocol for AttentionPanel {}
    impl AttentionPanel {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key(&self) -> bool { true }
        #[unsafe(method(canBecomeMainWindow))]
        fn can_become_main(&self) -> bool { false }
        #[unsafe(method(cancelOperation:))]
        fn cancel_operation(&self, _sender: Option<&AnyObject>) { let _ = collapse(); }
        #[unsafe(method(performKeyEquivalent:))]
        fn key_equivalent(&self, event: &NSEvent) -> bool {
            if event.keyCode() == 53 { let _ = collapse(); true }
            else {
                // SAFETY: Forward the unchanged NSEvent to NSPanel's implementation.
                unsafe { msg_send![super(self), performKeyEquivalent: event] }
            }
        }
    }
);

define_class!(
    // SAFETY: NSView has no additional subclassing requirements.
    // An opaque graphite layer avoids vibrant-material gray under reduced transparency.
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    struct AttentionView;
    unsafe impl NSObjectProtocol for AttentionView {}
    impl AttentionView {
        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _event: &NSEvent) { let _ = hover(true); }
        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &NSEvent) { let _ = hover(false); }
        #[unsafe(method(performNoticeAction:))]
        fn perform_action(&self, sender: &NoticeButton) {
            // A callback can replace/destroy this entire presenter. Retain both ObjC
            // participants AND copy the immutable sender action before calling outside code.
            let _target: Retained<Self> = self.into();
            let sender: Retained<NoticeButton> = sender.into();
            sender.ivars().dispatch();
        }
        #[unsafe(method(attentionDisplayChanged:))]
        fn display_changed(&self, _notification: &NSNotification) { let _ = layout(); }
    }
);

#[derive(Clone)]
struct Row {
    source: Retained<NoticeButton>,
    status: Retained<NSTextField>,
    title: Retained<NSTextField>,
    context: Retained<NSTextField>,
    preview: Retained<NSTextField>,
    avatar: Retained<NSTextField>,
    time: Retained<NSTextField>,
    dismiss: Retained<NoticeButton>,
}
struct Document {
    view: Retained<NSView>,
    rows: Vec<Row>,
}
impl Document {
    fn disconnect(&self) {
        for row in &self.rows {
            // SAFETY: Removing targets/actions is valid and prevents retained, removed
            // controls from messaging the old target after its lifetime ends.
            unsafe {
                row.source.setTarget(None);
                row.source.setAction(None);
                row.dismiss.setTarget(None);
                row.dismiss.setAction(None);
                row.source.setNextKeyView(None);
                row.dismiss.setNextKeyView(None);
            }
        }
    }
}
struct NativePanel {
    panel: Retained<AttentionPanel>,
    view: Retained<AttentionView>,
    summary: Retained<NSTextField>,
    scroll: Retained<NSScrollView>,
    document: RefCell<Document>,
    _tracking: Retained<NSTrackingArea>,
    centers: [Retained<NSNotificationCenter>; 2],
}
impl Drop for NativePanel {
    fn drop(&mut self) {
        // NativePanel is only constructed/accessed on the AppKit main thread. Remove
        // observer registrations before orderOut can reenter and before releasing the target.
        for center in &self.centers {
            // SAFETY: This exact retained AttentionView was registered as observer below.
            unsafe { center.removeObserver(&self.view) };
        }
        self.document.get_mut().disconnect();
        self.panel.orderOut(None);
        self.panel.close();
    }
}

#[derive(Default)]
struct State {
    revision: RevisionGate,
    native: Option<Rc<NativePanel>>,
    expansion: Expansion,
    preview_revision: Option<u64>,
    preview_sequence: u64,
    preview_dismissed: bool,
}
impl State {
    fn detach_native(&mut self) -> Option<Rc<NativePanel>> {
        self.expansion = Expansion::default();
        self.preview_revision = None;
        self.preview_dismissed = false;
        // Production watermark and synthetic generation survive native destruction.
        self.native.take()
    }
}
thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn main_thread() -> Result<MainThreadMarker, &'static str> {
    MainThreadMarker::new().ok_or("Attention presenter requires the AppKit main thread")
}
fn current() -> Option<Rc<NativePanel>> {
    STATE.with(|state| state.borrow().native.clone())
}
fn native(r: Rect) -> NSRect {
    NSRect::new(NSPoint::new(r.x, r.y), NSSize::new(r.width, r.height))
}
fn rect(r: NSRect) -> Rect {
    Rect {
        x: r.origin.x,
        y: r.origin.y,
        width: r.size.width,
        height: r.size.height,
    }
}

fn primary_frame(
    mtm: MainThreadMarker,
    expanded: bool,
    rows: usize,
) -> Result<NSRect, &'static str> {
    // mainScreen follows keyboard focus; screens[0] is the primary/menu display.
    let screens = NSScreen::screens(mtm);
    let screen = screens.firstObject().ok_or("No primary screen available")?;
    let safe_top = if screen.respondsToSelector(sel!(safeAreaInsets)) {
        screen.safeAreaInsets().top
    } else {
        0.0
    };
    let screen_frame = rect(screen.frame());
    let visible = rect(screen.visibleFrame());
    Ok(native(if rows == 1 {
        panel_frame(screen_frame, visible, safe_top, expanded)
    } else {
        panel_frame_for_rows(screen_frame, visible, safe_top, expanded, rows)
    }))
}

fn create(mtm: MainThreadMarker) -> Result<Rc<NativePanel>, &'static str> {
    let frame = primary_frame(mtm, false, 1)?;
    // SAFETY: Main-thread checked. Window close autorelease is disabled; all targets,
    // tracking owners, observers, and native controls have explicit main-thread owners.
    Ok(unsafe {
        let panel: Retained<AttentionPanel> = msg_send![AttentionPanel::alloc(mtm),
            initWithContentRect: frame,
            styleMask: NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
            backing: NSBackingStoreType::Buffered, defer: false];
        panel.setReleasedWhenClosed(false);
        panel.setTitle(ns_string!("TerminAI Attention"));
        panel.setLevel(NSFloatingWindowLevel);
        panel.setFloatingPanel(true);
        panel.setBecomesKeyOnlyIfNeeded(true);
        panel.setHidesOnDeactivate(false);
        panel.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary,
        );
        panel.setOpaque(false);
        panel.setBackgroundColor(Some(&NSColor::clearColor()));
        panel.setHasShadow(true);
        let view: Retained<AttentionView> = msg_send![AttentionView::alloc(mtm), initWithFrame: NSRect::new(NSPoint::ZERO, frame.size)];
        view.setAppearance(NSAppearance::appearanceNamed(NSAppearanceNameVibrantDark).as_deref());
        view.setWantsLayer(true);
        if let Some(layer) = view.layer() {
            // Public CALayer setter (installed CALayer.rs:705-709). Its generated
            // convenience method is feature-gated; CGFloat is f64 on supported macOS.
            let _: () = msg_send![&layer, setCornerRadius: 26.0_f64];
            let _: () = msg_send![&layer, setBorderWidth: 1.0_f64];
            let color = NSColor::colorWithSRGBRed_green_blue_alpha(0.11, 0.12, 0.14, 1.0);
            let border = NSColor::colorWithSRGBRed_green_blue_alpha(0.7, 0.74, 0.8, 0.18);
            let background: *const std::ffi::c_void = msg_send![&color, CGColor];
            let stroke: *const std::ffi::c_void = msg_send![&border, CGColor];
            let _: () = msg_send![&layer, setBackgroundColor: background];
            let _: () = msg_send![&layer, setBorderColor: stroke];
            layer.setMasksToBounds(true);
        }
        let summary = NSTextField::labelWithString(ns_string!("TerminAI Attention"), mtm);
        summary.setFont(Some(&NSFont::systemFontOfSize(13.0)));
        summary.setTextColor(Some(&NSColor::labelColor()));
        let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), NSRect::ZERO);
        scroll.setDrawsBackground(false);
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(true);
        scroll.setScrollerStyle(NSScrollerStyle::Overlay);
        let document = NSView::initWithFrame(NSView::alloc(mtm), NSRect::ZERO);
        scroll.setDocumentView(Some(&document));
        view.addSubview(&summary);
        view.addSubview(&scroll);
        panel.setContentView(Some(&view));
        let tracking = NSTrackingArea::initWithRect_options_owner_userInfo(
            NSTrackingArea::alloc(),
            NSRect::ZERO,
            NSTrackingAreaOptions::MouseEnteredAndExited
                | NSTrackingAreaOptions::ActiveAlways
                | NSTrackingAreaOptions::InVisibleRect,
            Some(&view),
            None,
        );
        view.addTrackingArea(&tracking);
        let center = NSNotificationCenter::defaultCenter();
        let workspace = NSWorkspace::sharedWorkspace().notificationCenter();
        center.addObserver_selector_name_object(
            &view,
            sel!(attentionDisplayChanged:),
            Some(NSApplicationDidChangeScreenParametersNotification),
            None,
        );
        center.addObserver_selector_name_object(
            &view,
            sel!(attentionDisplayChanged:),
            Some(NSWindowDidChangeBackingPropertiesNotification),
            Some(&panel),
        );
        for name in [
            NSWorkspaceDidWakeNotification,
            NSWorkspaceScreensDidWakeNotification,
        ] {
            workspace.addObserver_selector_name_object(
                &view,
                sel!(attentionDisplayChanged:),
                Some(name),
                None,
            );
        }
        Rc::new(NativePanel {
            panel,
            view,
            summary,
            scroll,
            document: RefCell::new(Document {
                view: document,
                rows: Vec::new(),
            }),
            _tracking: tracking,
            centers: [center, workspace],
        })
    })
}

fn button(
    mtm: MainThreadMarker,
    target: &AttentionView,
    title: &str,
    accessible: &str,
    action: Action,
    callback: ActionCallback,
) -> Retained<NoticeButton> {
    // SAFETY: Initialized immutable ivars precede NSButton initialization. The root
    // view outlives connected controls; disconnect() clears them before target teardown.
    unsafe {
        let button = NoticeButton::alloc(mtm).set_ivars(ButtonIvars { action, callback });
        let button: Retained<NoticeButton> = msg_send![super(button), initWithFrame: NSRect::ZERO];
        button.setTitle(&NSString::from_str(title));
        button.setAccessibilityLabel(Some(&NSString::from_str(accessible)));
        button.setToolTip(Some(&NSString::from_str(accessible)));
        button.setFont(Some(&NSFont::systemFontOfSize(12.0)));
        button.setBordered(false);
        button.setContentTintColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
            0.95, 0.96, 0.98, 1.0,
        )));
        button.setWantsLayer(true);
        if let Some(layer) = button.layer() {
            let _: () = msg_send![&layer, setCornerRadius: 10.0_f64];
            let _: () = msg_send![&layer, setBorderWidth: 1.0_f64];
            let color = NSColor::colorWithSRGBRed_green_blue_alpha(0.8, 0.84, 0.9, 0.10);
            let cg: *const std::ffi::c_void = msg_send![&color, CGColor];
            let _: () = msg_send![&layer, setBackgroundColor: cg];
            let _: () = msg_send![&layer, setBorderColor: cg];
        }
        button.setTarget(Some(target));
        button.setAction(Some(sel!(performNoticeAction:)));
        button
    }
}

fn source_parts(source: &str) -> (&str, &str) {
    source.split_once(" · ").unwrap_or((source, ""))
}

fn age_label(timestamp: u64, now: u64) -> String {
    let minutes = now.saturating_sub(timestamp) / 60_000;
    match minutes {
        0 => "now".into(),
        1..=59 => format!("{minutes}m ago"),
        60..=1439 => format!("{}h ago", minutes / 60),
        _ => format!("{}d ago", minutes / 1440),
    }
}

fn label(mtm: MainThreadMarker, text: &str, size: f64, secondary: bool) -> Retained<NSTextField> {
    let field = NSTextField::labelWithString(&NSString::from_str(text), mtm);
    field.setFont(Some(&NSFont::systemFontOfSize(size)));
    let color = if secondary {
        NSColor::secondaryLabelColor()
    } else {
        NSColor::labelColor()
    };
    field.setTextColor(Some(&color));
    field
}

fn document(
    mtm: MainThreadMarker,
    target: &AttentionView,
    items: Vec<Item>,
    callback: ActionCallback,
) -> Document {
    let view = NSView::initWithFrame(NSView::alloc(mtm), NSRect::ZERO);
    let mut rows: Vec<Row> = Vec::with_capacity(items.len());
    for item in items {
        let source = button(
            mtm,
            target,
            "Open",
            &format!("Open {}, {}", item.source_label, item.status),
            Action::Activate(item.notice_id.clone()),
            callback.clone(),
        );
        let status = NSTextField::labelWithString(&NSString::from_str(&item.status), mtm);
        status.setFont(Some(&NSFont::systemFontOfSize(12.0)));
        status.setTextColor(Some(&NSColor::secondaryLabelColor()));
        status.setToolTip(Some(&NSString::from_str(&format!(
            "{}: {}",
            item.source_label, item.status
        ))));
        let (primary, detail) = source_parts(&item.source_label);
        let title = label(mtm, primary, 15.0, false);
        title.setFont(Some(&NSFont::boldSystemFontOfSize(15.0)));
        let context = label(mtm, detail, 11.0, true);
        // Plain NSTextField string only: never interpret model text as HTML/markup.
        let preview = label(mtm, item.preview.as_deref().unwrap_or(""), 13.0, false);
        preview.setUsesSingleLineMode(false);
        preview.setMaximumNumberOfLines(2);
        preview.setLineBreakMode(NSLineBreakMode::ByWordWrapping);
        if let Some(cell) = preview.cell() {
            cell.setScrollable(false);
            cell.setWraps(true);
            cell.setLineBreakMode(NSLineBreakMode::ByWordWrapping);
        }
        let avatar = label(
            mtm,
            match item.kind.as_str() {
                "finished" => "✓",
                "failed" => "!",
                _ => "✦",
            },
            24.0,
            false,
        );
        avatar.setDrawsBackground(true);
        avatar.setBackgroundColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
            0.24, 0.28, 0.34, 1.0,
        )));
        avatar.setWantsLayer(true);
        if let Some(layer) = avatar.layer() {
            layer.setMasksToBounds(true);
            // SAFETY: Public CALayer selector on a main-thread owned glyph surface.
            unsafe {
                let _: () = msg_send![&layer, setCornerRadius: 12.0_f64];
            }
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_millis().min(u64::MAX as u128) as u64)
            .unwrap_or(item.timestamp);
        let time = label(mtm, &age_label(item.timestamp, now), 11.0, true);
        let (red, green, blue) = match item.kind.as_str() {
            "finished" => (0.45, 0.84, 0.68),
            "failed" => (0.98, 0.52, 0.52),
            _ => (0.98, 0.77, 0.43),
        };
        status.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
            red, green, blue, 1.0,
        )));
        status.setDrawsBackground(true);
        status.setBackgroundColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
            red, green, blue, 0.12,
        )));
        status.setWantsLayer(true);
        if let Some(layer) = status.layer() {
            layer.setMasksToBounds(true);
            // SAFETY: Public CALayer selector, main-thread owned label.
            unsafe {
                let _: () = msg_send![&layer, setCornerRadius: 7.0_f64];
            }
        }
        let dismiss = button(
            mtm,
            target,
            "Dismiss",
            &format!("Dismiss {}, {}", item.source_label, item.status),
            Action::Dismiss(item.notice_id),
            callback.clone(),
        );
        view.addSubview(&source);
        view.addSubview(&status);
        view.addSubview(&dismiss);
        for field in [&title, &context, &preview, &avatar, &time] {
            view.addSubview(field);
        }
        rows.push(Row {
            source,
            status,
            title,
            context,
            preview,
            avatar,
            time,
            dismiss,
        });
    }
    // Explicit tab order covers even offscreen rows; native scrollRectToVisible is
    // requested on keyboard focus by AppKit's NSControl/NSScrollView machinery.
    for (i, row) in rows.iter().enumerate() {
        // SAFETY: Native key-view links refer to retained controls in this document.
        unsafe {
            row.source.setNextKeyView(Some(&row.dismiss));
            row.dismiss
                .setNextKeyView(Some(&rows[(i + 1) % rows.len()].source));
        }
    }
    Document { view, rows }
}

fn layout() -> Result<(), &'static str> {
    let mtm = main_thread()?;
    let Some(p) = current() else {
        return Ok(());
    };
    // Clone handles before AppKit calls: notifications/mouse events may synchronously reenter.
    let (doc, rows) = {
        let doc = p.document.borrow();
        (doc.view.clone(), doc.rows.clone())
    };
    let expanded = STATE.with(|state| state.borrow().expansion.expanded);
    let frame = primary_frame(mtm, expanded, rows.len())?;
    let content = content_layout(frame.size.width, frame.size.height);
    p.panel.setFrame_display(frame, true);
    p.view.setFrame(NSRect::new(NSPoint::ZERO, frame.size));
    p.summary.setFrame(native(content.summary));
    let viewport_height = (frame.size.height - 44.0).max(0.0);
    let viewport_width = (frame.size.width - 16.0).max(0.0);
    p.scroll.setFrame(NSRect::new(
        NSPoint::new(
            8.0_f64.min(frame.size.width),
            8.0_f64.min(frame.size.height),
        ),
        NSSize::new(viewport_width, viewport_height),
    ));
    p.scroll.setHidden(!expanded || !content.show_actions);
    let document_height = ROW_HEIGHT * rows.len() as f64;
    doc.setFrame(NSRect::new(
        NSPoint::ZERO,
        NSSize::new(viewport_width, document_height),
    ));
    let row_layout = content_layout(viewport_width, ROW_HEIGHT);
    for (index, row) in rows.iter().enumerate() {
        let y = document_height - (index + 1) as f64 * ROW_HEIGHT;
        let mut source_frame = row_layout.source;
        source_frame.y += y;
        let mut dismiss_frame = row_layout.dismiss;
        dismiss_frame.y += y;
        row.source.setFrame(native(source_frame));
        row.dismiss.setFrame(native(dismiss_frame));
        let text_width = (viewport_width - 90.0).max(0.0);
        for (field, x, offset, width, height) in [
            (&row.avatar, 16.0, 114.0, 36.0, 36.0),
            (&row.title, 64.0, 130.0, text_width, 22.0),
            (&row.context, 64.0, 111.0, text_width, 17.0),
            (&row.status, 16.0, 84.0, 150.0, 19.0),
            (
                &row.time,
                (viewport_width - 100.0).max(0.0),
                86.0,
                80.0,
                17.0,
            ),
            (
                &row.preview,
                16.0,
                42.0,
                (viewport_width - 40.0).max(0.0),
                38.0,
            ),
        ] {
            field.setFrame(NSRect::new(
                NSPoint::new(x.min(viewport_width), y + offset),
                NSSize::new(width.min((viewport_width - x).max(0.0)), height),
            ));
        }
    }
    Ok(())
}

/// Project a newer model revision. Disabled/empty projections destroy native UI but
/// preserve the revision watermark. No renderer-owned notices or dismiss decisions exist.
pub fn present(
    presentation: Presentation,
    on_action: impl Fn(Action) + 'static,
) -> Result<(), &'static str> {
    main_thread()?;
    if !STATE.with(|state| state.borrow_mut().revision.accept(presentation.revision)) {
        return Ok(());
    }
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        state.preview_revision = None;
        state.preview_dismissed = false;
    });
    if !presentation.enabled || presentation.items.is_empty() {
        return destroy();
    }
    render(presentation.items, Rc::new(on_action))
}

fn render(items: Vec<Item>, on_action: ActionCallback) -> Result<(), &'static str> {
    let mtm = main_thread()?;
    let p = match current() {
        Some(p) => p,
        None => create(mtm)?,
    };
    let focused = p
        .panel
        .firstResponder()
        .and_then(|responder| responder.downcast::<NoticeButton>().ok())
        .map(|button| button.ivars().action.clone());
    let new_document = document(mtm, &p.view, items, on_action);
    let count = new_document.rows.len();
    p.scroll.setDocumentView(Some(&new_document.view));
    let old_document = p.document.replace(new_document);
    old_document.disconnect();
    drop(old_document);
    p.summary.setStringValue(&NSString::from_str(&format!(
        "TerminAI · {} {}",
        count,
        if count == 1 { "notice" } else { "notices" }
    )));
    STATE.with(|state| state.borrow_mut().native = Some(p.clone()));
    layout()?;
    let (doc, rows) = {
        let doc = p.document.borrow();
        (doc.view.clone(), doc.rows.clone())
    };
    doc.scrollPoint(NSPoint::new(
        0.0,
        (ROW_HEIGHT * count as f64 - p.scroll.contentSize().height).max(0.0),
    ));
    // Updating a key panel can restore its own first responder without activating any app.
    if p.panel.isKeyWindow() && STATE.with(|state| state.borrow().expansion.keyboard_locked) {
        let button = focused.and_then(|action| {
            rows.iter()
                .flat_map(|row| [&row.source, &row.dismiss])
                .find(|button| button.ivars().action == action)
        });
        if let Some(button) = button.or_else(|| rows.first().map(|row| &row.source)) {
            p.panel.makeFirstResponder(Some(button));
        }
    }
    p.panel.orderFrontRegardless();
    Ok(())
}

fn hover(inside: bool) -> Result<(), &'static str> {
    main_thread()?;
    // A final orderOut during TLS teardown can deliver an exit event. Treat it
    // as shutdown rather than panicking across an Objective-C callback boundary.
    STATE
        .try_with(|state| state.borrow_mut().expansion.hover(inside))
        .map_err(|_| "Attention presenter is shutting down")?;
    layout()
}
fn collapse() -> Result<(), &'static str> {
    main_thread()?;
    STATE.with(|state| state.borrow_mut().expansion.escape());
    layout()?;
    if let Some(p) = current() {
        p.panel.resignKeyWindow();
    }
    Ok(())
}

/// Coordinator expansion intents: keyboard requests lock/unlock; hover preserves the lock.
pub fn set_expanded(expanded: bool, keyboard: bool) -> Result<(), &'static str> {
    main_thread()?;
    match (expanded, keyboard) {
        (true, true) => expand_for_keyboard(),
        (false, true) => collapse(),
        (inside, false) => hover(inside),
    }
}

/// Explicit menu/keyboard route; hover/automatic updates never call this.
pub fn expand_for_keyboard() -> Result<(), &'static str> {
    main_thread()?;
    if current().is_none() || STATE.with(|state| state.borrow().preview_dismissed) {
        return Ok(());
    }
    STATE.with(|state| state.borrow_mut().expansion.keyboard());
    layout()?;
    if let Some(p) = current() {
        p.panel.makeKeyAndOrderFront(None);
        let first = p
            .document
            .borrow()
            .rows
            .first()
            .map(|row| row.source.clone());
        if let Some(first) = first {
            p.panel.makeFirstResponder(Some(&first));
        }
    }
    Ok(())
}

/// Remove observers, controls and window on the main thread. Revision watermark survives.
pub fn destroy() -> Result<(), &'static str> {
    main_thread()?;
    let old = STATE.with(|state| state.borrow_mut().detach_native());
    drop(old);
    Ok(())
}

fn next_preview_revision() -> Result<u64, &'static str> {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        let next = state
            .preview_sequence
            .checked_add(1)
            .ok_or("Attention preview revision exhausted")?;
        state.preview_sequence = next;
        Ok(next)
    })
}

/// Opt-in synthetic wrapper over the SAME presenter, never a production enabled preference.
/// Do not use synthetic and production presentations concurrently.
pub fn show_preview(on_source: impl Fn() + 'static) -> Result<(), &'static str> {
    main_thread()?;
    let (preview, dismissed) = STATE.with(|state| {
        let state = state.borrow();
        (state.preview_revision, state.preview_dismissed)
    });
    if preview.is_some() {
        if !dismissed {
            if let Some(p) = current() {
                p.panel.orderFrontRegardless();
            }
        }
        return Ok(());
    }
    if current().is_some() {
        return Err("Destroy the production presenter before starting a synthetic preview");
    }
    let revision = next_preview_revision()?;
    // Preview generations must not advance the production model's revision watermark.
    render(
        vec![Item {
            notice_id: "synthetic-preview-incident".into(),
            source_label: "Network Architect · /bin/zsh".into(),
            status: "Response finished".into(),
            preview: Some("The topology review is complete. Both uplinks are healthy and the redundant path is available. No device configuration has been changed.".into()),
            kind: "finished".into(),
            timestamp: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_millis() as u64).unwrap_or(0),
        }],
        Rc::new(move |action| {
            if !STATE.with(|state| {
                let state = state.borrow();
                state.preview_revision == Some(revision) && !state.preview_dismissed
            }) {
                return;
            }
            match action {
                Action::Activate(_) => on_source(),
                Action::Dismiss(_) => {
                    STATE.with(|state| state.borrow_mut().preview_dismissed = true);
                    let _ = hide_preview();
                }
            }
        }),
    )?;
    STATE.with(|state| state.borrow_mut().preview_revision = Some(revision));
    Ok(())
}
pub fn expand_preview() -> Result<(), &'static str> {
    expand_for_keyboard()
}
pub fn hide_preview() -> Result<(), &'static str> {
    main_thread()?;
    if let Some(p) = current() {
        p.panel.orderOut(None);
    }
    Ok(())
}
pub fn destroy_preview() -> Result<(), &'static str> {
    destroy()
}

/// Primitive native diagnostics for the opt-in harness; never a native object/pointer.
#[derive(Debug)]
pub struct PreviewInfo {
    pub window_number: isize,
    pub visible: bool,
    pub key: bool,
    pub dismissed: bool,
    pub frame: (f64, f64, f64, f64),
    pub source_frame: (f64, f64, f64, f64),
    pub dismiss_frame: (f64, f64, f64, f64),
    pub actions_visible: bool,
}
fn coordinates(r: NSRect) -> (f64, f64, f64, f64) {
    (r.origin.x, r.origin.y, r.size.width, r.size.height)
}
pub fn preview_info() -> Result<Option<PreviewInfo>, &'static str> {
    main_thread()?;
    Ok(current().map(|p| {
        let first = p.document.borrow().rows.first().cloned();
        PreviewInfo {
            window_number: p.panel.windowNumber(),
            visible: p.panel.isVisible(),
            key: p.panel.isKeyWindow(),
            dismissed: STATE.with(|state| state.borrow().preview_dismissed),
            frame: coordinates(p.panel.frame()),
            source_frame: first
                .as_ref()
                .map(|row| coordinates(row.source.frame()))
                .unwrap_or_default(),
            dismiss_frame: first
                .as_ref()
                .map(|row| coordinates(row.dismiss.frame()))
                .unwrap_or_default(),
            actions_visible: !p.scroll.isHidden(),
        }
    }))
}

#[cfg(test)]
#[path = "macos_tests.rs"]
mod tests;
