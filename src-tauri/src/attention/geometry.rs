//! AppKit point geometry. Intentionally below the camera/menu region: no hit targets in it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

pub const ROW_HEIGHT: f64 = 164.0;

pub fn panel_frame(screen: Rect, visible: Rect, safe_top: f64, expanded: bool) -> Rect {
    panel_frame_for_rows(screen, visible, safe_top, expanded, 1)
}

pub fn panel_frame_for_rows(
    screen: Rect,
    visible: Rect,
    safe_top: f64,
    expanded: bool,
    rows: usize,
) -> Rect {
    let left = screen.x.max(visible.x);
    let right = (screen.x + screen.width).min(visible.x + visible.width);
    let bottom = screen.y.max(visible.y);
    let top = (screen.y + screen.height - safe_top.max(0.0)).min(visible.y + visible.height);
    let width = (if expanded { 600.0_f64 } else { 300.0_f64 }).min((right - left - 16.0).max(0.0));
    let desired_height = if expanded {
        (44.0 + ROW_HEIGHT * rows.max(1) as f64).min(520.0)
    } else {
        44.0
    };
    let height = desired_height.min((top - bottom - 16.0).max(0.0));
    Rect {
        x: ((screen.x + screen.width / 2.0) - width / 2.0)
            .max(left + 8.0)
            .min((right - width - 8.0).max(left)),
        y: (top - height - 8.0).max(bottom),
        width,
        height,
    }
}

pub struct ContentLayout {
    pub summary: Rect,
    pub source: Rect,
    pub dismiss: Rect,
    pub show_actions: bool,
}

pub fn content_layout(width: f64, height: f64) -> ContentLayout {
    let inset = 12.0_f64.min(width / 2.0);
    let control_width = (width - 2.0 * inset).max(0.0);
    let button_height = 28.0_f64.min(height);
    ContentLayout {
        summary: Rect {
            x: inset,
            y: (height - 27.0).max(0.0),
            width: control_width,
            height: 22.0_f64.min(height),
        },
        source: Rect {
            x: inset,
            y: 12.0_f64.min((height - button_height).max(0.0)),
            width: control_width.min(84.0),
            height: button_height,
        },
        dismiss: Rect {
            x: (inset + 94.0).min((width - inset).max(inset)),
            y: 12.0_f64.min((height - button_height).max(0.0)),
            width: (control_width - 94.0).clamp(0.0, 84.0),
            height: button_height,
        },
        // An unusually small work area cannot fit legible, separate native actions.
        show_actions: width >= 120.0 && height >= 116.0,
    }
}

#[cfg(test)]
#[path = "geometry_tests.rs"]
mod tests;
