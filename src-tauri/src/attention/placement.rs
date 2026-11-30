//! Windows desktop coordinates are physical pixels; dimensions start in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Single-card convenience for the geometry regression harness.
#[cfg(test)]
pub fn placement(
    monitor: Placement,
    work: Placement,
    scale: f64,
    expanded: bool,
) -> Result<Placement, String> {
    placement_for_count(monitor, work, scale, expanded, 1)
}

/// Center on the primary monitor, clamped inside its OS work area (including taskbars).
pub fn placement_for_count(
    monitor: Placement,
    work: Placement,
    scale: f64,
    expanded: bool,
    count: usize,
) -> Result<Placement, String> {
    if !scale.is_finite() || scale <= 0.0 || work.width == 0 || work.height == 0 {
        return Err("Primary monitor has an invalid scale factor or empty work area".into());
    }
    let inset = (8.0 * scale).round() as i64;
    let left = i64::from(work.x);
    let top = i64::from(work.y);
    let right = left + i64::from(work.width);
    let bottom = top + i64::from(work.height);
    let margin_x = inset.min(i64::from(work.width) / 2);
    let margin_y = inset.min(i64::from(work.height) / 2);
    let width = ((if expanded { 600.0 } else { 300.0 }) * scale).round() as i64;
    let logical_height = if expanded {
        (44 + count.clamp(1, 3) * 164).min(520) as f64
    } else {
        44.0
    };
    let height = (logical_height * scale).round() as i64;
    let width = width.min((right - left - 2 * margin_x).max(1));
    let height = height.min((bottom - top - 2 * margin_y).max(1));
    let centered = i64::from(monitor.x) + (i64::from(monitor.width) - width) / 2;
    let x = centered.clamp(
        left + margin_x,
        (right - margin_x - width).max(left + margin_x),
    );
    let y = top + margin_y;
    Ok(Placement {
        x: i32::try_from(x).map_err(|_| "Primary monitor x is outside desktop coordinates")?,
        y: i32::try_from(y).map_err(|_| "Primary monitor y is outside desktop coordinates")?,
        width: width as u32,
        height: height as u32,
    })
}

/// Window lifecycle/geometry metadata only: no notice data or source actions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Presentation {
    ready: bool,
    pending_keyboard: bool,
    pub expanded: bool,
    pub keyboard: bool,
}

pub struct PresentationUpdate {
    pub announce_keyboard: bool,
    pub release_focus: bool,
}

impl Presentation {
    pub const fn new() -> Self {
        Self {
            ready: false,
            pending_keyboard: false,
            expanded: false,
            keyboard: false,
        }
    }

    /// false/false is the hydrated view's first handshake. true keyboard intent before it
    /// is queued; after it, keyboard=false hover requests cannot undo keyboard operation.
    /// Escape is explicit keyboard intent with expanded=false, keyboard=true.
    pub fn request(&mut self, expanded: bool, keyboard: bool) -> Option<PresentationUpdate> {
        if !self.ready {
            if expanded && keyboard {
                self.pending_keyboard = true;
            }
            if expanded || keyboard {
                return None;
            }
            self.ready = true;
            self.expanded = self.pending_keyboard;
            self.keyboard = self.pending_keyboard;
            self.pending_keyboard = false;
            return Some(PresentationUpdate {
                announce_keyboard: self.keyboard,
                release_focus: false,
            });
        }
        if self.keyboard && !keyboard {
            return None;
        }
        let was_keyboard = self.keyboard;
        self.expanded = expanded;
        self.keyboard = expanded && keyboard;
        Some(PresentationUpdate {
            announce_keyboard: self.keyboard && !was_keyboard,
            release_focus: was_keyboard && !self.keyboard,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keyboard_intent_waits_for_hydration_and_does_not_echo() {
        let mut state = Presentation::new();
        assert!(state.request(true, true).is_none());
        assert!(!state.expanded && !state.keyboard);
        assert!(state.request(true, false).is_none());
        let ready = state.request(false, false).unwrap();
        assert!(ready.announce_keyboard && state.expanded && state.keyboard);
        assert!(!ready.release_focus);
        assert!(!state.request(true, true).unwrap().announce_keyboard);
    }
    #[test]
    fn hover_exit_cannot_break_keyboard_lock_but_escape_can() {
        let mut state = Presentation::new();
        assert!(!state.request(false, false).unwrap().announce_keyboard);
        assert!(state.request(true, true).unwrap().announce_keyboard);
        assert!(state.request(false, false).is_none());
        assert!(state.expanded && state.keyboard);
        let escape = state.request(false, true).unwrap();
        assert!(escape.release_focus && !escape.announce_keyboard);
        assert!(!state.expanded && !state.keyboard);
        assert!(state.request(true, false).is_some());
        assert!(state.expanded && !state.keyboard);
    }
    #[test]
    fn a_new_window_forgets_readiness_and_pending_keyboard_intent() {
        let mut state = Presentation::new();
        state.request(true, true);
        state = Presentation::new();
        let ready = state.request(false, false).unwrap();
        assert!(!ready.announce_keyboard && !state.expanded && !state.keyboard);
    }
}

#[cfg(test)]
mod geometry_tests {
    use super::*;
    #[test]
    fn card_count_caps_height_without_losing_work_area_clamping() {
        let work = Placement {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        };
        for (count, height) in [(0, 208), (1, 208), (2, 372), (3, 520), (usize::MAX, 520)] {
            let frame = placement_for_count(work, work, 1.0, true, count).unwrap();
            assert_eq!((frame.width, frame.height), (600, height));
        }
        let tiny = Placement {
            height: 100,
            ..work
        };
        assert_eq!(
            placement_for_count(work, tiny, 1.0, true, 80)
                .unwrap()
                .height,
            84
        );
    }
    #[test]
    fn negative_origin_and_scaled_taskbar_work_area() {
        let monitor = Placement {
            x: -2560,
            y: -300,
            width: 2560,
            height: 1440,
        };
        let work = Placement {
            x: -2480,
            y: -300,
            width: 2480,
            height: 1360,
        };
        let frame = placement(monitor, work, 1.5, true).unwrap();
        assert_eq!(
            frame,
            Placement {
                x: -1730,
                y: -288,
                width: 900,
                height: 312
            }
        );
        assert!(frame.x >= work.x && frame.y >= work.y);
        assert!(frame.x + frame.width as i32 <= work.x + work.width as i32);
        assert!(frame.y + frame.height as i32 <= work.y + work.height as i32);
    }
    #[test]
    fn compact_and_tiny_work_areas_are_clamped() {
        let monitor = Placement {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        };
        assert_eq!(
            placement(monitor, monitor, 2.0, false).unwrap(),
            Placement {
                x: 660,
                y: 16,
                width: 600,
                height: 88
            }
        );
        let tiny = Placement {
            x: -10,
            y: 30,
            width: 1,
            height: 1,
        };
        assert_eq!(placement(monitor, tiny, 2.0, true).unwrap(), tiny);
        let narrow = Placement {
            x: 0,
            y: 45,
            width: 200,
            height: 200,
        };
        assert_eq!(
            placement(monitor, narrow, 1.0, true).unwrap(),
            Placement {
                x: 8,
                y: 53,
                width: 184,
                height: 184
            }
        );
    }
    #[test]
    fn invalid_geometry_is_an_error_not_a_guessed_desktop() {
        let work = Placement {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        };
        for scale in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(placement(work, work, scale, false).is_err());
        }
        assert!(placement(work, Placement { width: 0, ..work }, 1.0, false).is_err());
    }
}
