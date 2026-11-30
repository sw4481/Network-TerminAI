use super::{content_layout, panel_frame, panel_frame_for_rows, Rect};

#[test]
fn attention_multiple_rows_grow_then_scroll_without_moving_top() {
    let screen = Rect {
        x: -1440.0,
        y: 200.0,
        width: 1440.0,
        height: 900.0,
    };
    let one = panel_frame_for_rows(screen, screen, 32.0, true, 1);
    let many = panel_frame_for_rows(screen, screen, 32.0, true, 200);
    assert_eq!(one.height, 208.0);
    assert_eq!(one.width, 600.0);
    assert_eq!(many.height, 520.0);
    assert_eq!(one.y + one.height, many.y + many.height);
}

#[test]
fn attention_controls_stay_inside_clamped_panel() {
    for (width, height) in [(360.0, 128.0), (164.0, 84.0), (12.0, 9.0), (0.0, 0.0)] {
        let layout = content_layout(width, height);
        for r in [layout.summary, layout.source, layout.dismiss] {
            assert!(r.x >= 0.0 && r.y >= 0.0, "{r:?}");
            assert!(r.x + r.width <= width, "{r:?} exceeds width {width}");
            assert!(r.y + r.height <= height, "{r:?} exceeds height {height}");
        }
        assert_eq!(layout.show_actions, width >= 120.0 && height >= 116.0);
    }
}

#[test]
fn attention_geometry_avoids_camera_and_menu_and_keeps_top_edge_on_expansion() {
    for (x, y, safe_top) in [(0.0, 0.0, 32.0), (-1920.0, 200.0, 0.0)] {
        let screen = Rect {
            x,
            y,
            width: 1440.0,
            height: 900.0,
        };
        let visible = Rect {
            x,
            y: y + 50.0,
            width: 1440.0,
            height: 826.0,
        };
        let small = panel_frame(screen, visible, safe_top, false);
        let large = panel_frame(screen, visible, safe_top, true);
        assert!(small.width < large.width);
        assert_eq!(small.y + small.height, large.y + large.height);
        assert!(large.y >= visible.y);
        assert!(large.y + large.height <= y + 900.0 - safe_top - 8.0);
        assert!(large.y + large.height <= visible.y + visible.height - 8.0);
        assert!(large.x >= visible.x);
        assert!(large.x + large.width <= visible.x + visible.width);
    }
}

#[test]
fn attention_geometry_clamps_small_work_area() {
    let r = Rect {
        x: -300.0,
        y: -100.0,
        width: 180.0,
        height: 100.0,
    };
    let p = panel_frame(r, r, 0.0, true);
    assert!(p.x >= r.x && p.y >= r.y);
    assert!(p.x + p.width <= r.x + r.width);
    assert!(p.y + p.height <= r.y + r.height);
}
