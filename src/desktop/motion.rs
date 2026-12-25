//! Only presentation changes during a search transition. Queries, matches
//! and activation targets always belong to the current menu state.
use super::*;
use std::time::{Duration, Instant};

pub(super) const TIMER: usize = 22;
const EXPAND: Duration = Duration::from_millis(120);
const CONTRACT: Duration = Duration::from_millis(100);
const REVEAL: Duration = Duration::from_millis(55);

struct Resize {
    start: Instant,
    duration: Duration,
    from: i32,
    to: i32,
}

#[derive(Default)]
pub(super) struct SearchMotion {
    view: Option<View>,
    shown: i32,
    resize: Option<Resize>,
}

impl SearchMotion {
    pub(super) fn running(&self) -> bool {
        self.resize.is_some()
    }

    fn update(&mut self, view: View, target: i32, enabled: bool, now: Instant) {
        let last = self.view.replace(view);
        if !enabled {
            self.resize = None;
        } else if last != Some(view) {
            // Reverse from the last displayed frame, even if the timer was
            // delayed. A second character in the same view never restarts it.
            let duration = match (last, view) {
                (Some(View::Home), View::Results) => EXPAND,
                (Some(View::Results), View::Home) => CONTRACT,
                _ => Duration::ZERO,
            };
            self.resize = (!duration.is_zero() && self.shown != target).then_some(Resize {
                start: now,
                duration,
                from: self.shown,
                to: target,
            });
        }
        if let Some(step) = &self.resize {
            let elapsed = now.saturating_duration_since(step.start);
            if step.to == target && elapsed < step.duration {
                let t = elapsed.as_secs_f64() / step.duration.as_secs_f64();
                let progress = 1.0 - (1.0 - t).powi(3);
                self.shown = step.from + (f64::from(step.to - step.from) * progress).round() as i32;
                return;
            }
        }
        self.shown = target;
        self.resize = None;
    }
}

impl Ui {
    pub(super) fn finish_resize(&mut self) {
        if self.motion.running() {
            unsafe {
                let _ = KillTimer(Some(self.window.handle), TIMER);
            }
        }
        self.motion = SearchMotion::default();
    }

    pub(super) fn resize_search(&mut self, frame: &mut Frame, now: Instant) {
        let previous = self.motion.view;
        let running = self.motion.running();
        let view = self.menu.view();
        let enabled = self.window.animations
            && frame.overlay.is_none()
            && self.editor.is_none()
            && !self.drag.active()
            && !self.menu.details();
        self.motion.update(view, frame.height, enabled, now);
        if previous.is_some() && previous != Some(view) {
            self.window.pause_hover();
        }
        let Some(step) = &self.motion.resize else {
            if running {
                unsafe {
                    let _ = KillTimer(Some(self.window.handle), TIMER);
                }
            }
            return;
        };
        if !running && unsafe { SetTimer(Some(self.window.handle), TIMER, 15, None) } == 0 {
            self.motion.shown = frame.height;
            self.motion.resize = None;
            return;
        }
        let opacity = if view == View::Results {
            pin_opacity(now.saturating_duration_since(step.start))
        } else {
            0
        };
        frame.resize_search(self.motion.shown, opacity);
    }
}

fn pin_opacity(elapsed: Duration) -> u8 {
    (255 * REVEAL.saturating_sub(elapsed).as_nanos()).div_ceil(REVEAL.as_nanos()) as u8
}

impl Frame {
    pub(super) fn resize_search(&mut self, height: i32, pin_opacity: u8) {
        let delta = height - self.height;
        self.pin_opacity = pin_opacity;
        let reveal = pin_opacity == 0;
        self.height = height;
        let bottom = height - self.appearance.footer();
        // Keep the search field at the top, the commands at the bottom,
        // and remove hidden rows from both hit testing and the tab order.
        self.controls.retain_mut(|control| match control.id {
            CLEAR => true,
            ALL | PREV | NEXT | PAGE | WEB | APPEARANCE | POWER => {
                control.bounds.1 += delta;
                true
            }
            _ => reveal && control.bounds.1 + control.bounds.3 <= bottom,
        });
        if !reveal {
            self.card = None;
            self.result = None;
            self.status.clear();
            self.empty.clear();
            self.hint.clear();
        } else if let Some(results) = &mut self.result {
            if let Some((_, _, h)) = &mut results.divider {
                *h = (*h + delta).max(0);
            }
            results.status.1 += delta;
            results.headings.retain(|((_, y, _, h), _)| y + h <= bottom);
            results.caption = results
                .caption
                .take()
                .filter(|c| c.bounds.1 + c.bounds.3 <= bottom);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use new_win::start::menu::Layout;

    #[test]
    fn the_handoff_between_pins_and_results_is_exactly_55_ms() {
        assert_eq!(pin_opacity(Duration::ZERO), 255);
        assert_eq!(pin_opacity(REVEAL / 2), 128);
        assert_eq!(pin_opacity(REVEAL - Duration::from_nanos(1)), 1);
        assert_eq!(pin_opacity(REVEAL), 0);
        assert_eq!(pin_opacity(EXPAND), 0);
    }

    #[test]
    fn a_native_reversal_keeps_the_latest_query_and_does_not_expose_old_targets() -> Result<()> {
        fn bounds(ui: &Ui, height: i32) -> Result<RECT> {
            let mut rect = RECT::default();
            unsafe {
                GetWindowRect(ui.window.handle, &mut rect)?;
            }
            assert_eq!(rect.bottom - rect.top, pixels(height, ui.window.dpi));
            Ok(rect)
        }
        let mut ui = Ui::new()?;
        ui.menu.resize(Layout::fit(664, 448));
        ui.menu.replace_catalog(Index::new(vec![
            App {
                id: "alpha".into(),
                name: "Alpha".into(),
            },
            App {
                id: "beta".into(),
                name: "Beta".into(),
            },
        ]));
        ui.icon_request = true;
        ui.window.animations = true;
        let start = Instant::now();
        let mid = start + Duration::from_millis(60);
        ui.redraw_at(start)?;
        let baseline = bounds(&ui, 248)?.bottom;
        assert_eq!(ui.motion.shown, 248);
        let tick = MSG {
            hwnd: ui.window.handle,
            message: WM_TIMER,
            wParam: WPARAM(TIMER),
            ..Default::default()
        };
        ui.window.set_query("alp")?;
        ui.sync_query();
        ui.redraw_at(start)?;
        assert!(ui.motion.running());
        assert!(ui.window.order.contains(&CLEAR));
        assert!(!ui.window.order.contains(&FIRST));
        assert!(!ui.window.order.contains(&POWER));
        ui.act(FIRST);
        assert!(!ui.launching);
        ui.redraw_at(mid)?;
        assert_eq!(bounds(&ui, 402)?.bottom, baseline);
        assert!(ui.window.order.contains(&FIRST));
        assert_eq!(ui.menu.default_target().unwrap().name, "Alpha");
        ui.window.clear();
        ui.sync_query();
        ui.redraw_at(mid)?;
        assert_eq!(bounds(&ui, 402)?.bottom, baseline);
        assert!(!ui.window.order.contains(&FIRST));
        ui.window.set_query("bet")?;
        ui.sync_query();
        ui.redraw_at(mid)?;
        assert_eq!(bounds(&ui, 402)?.bottom, baseline);
        ui.redraw_at(mid + EXPAND)?;
        assert_eq!(bounds(&ui, 424)?.bottom, baseline);
        assert_eq!(ui.motion.shown, 424);
        assert!(!ui.motion.running());
        assert_eq!(ui.menu.default_target().unwrap().name, "Beta");
        assert_eq!(ui.window.text(EDIT), "bet");
        assert!(ui.window.order.contains(&FIRST));
        ui.window.animations = false;
        ui.window.clear();
        ui.drain()?;
        assert_eq!(ui.motion.shown, 248);
        ui.window.set_query("alp")?;
        ui.drain()?;
        ui.dispatch(&tick)?;
        assert!(!ui.motion.running());
        assert_eq!(ui.motion.shown, 424);
        assert_eq!(ui.window.text(EDIT), "alp");
        assert!(ui.window.order.contains(&FIRST));
        Ok(())
    }

    #[test]
    fn moving_frames_keep_every_live_control_inside_the_visible_area() {
        for (width, height) in [(376, 294), (496, 360), (640, 424), (736, 512)] {
            for large in [false, true] {
                let mut settings = Settings::default();
                settings.appearance.large = large;
                let mut menu = Menu::new(Layout::fit(width + 24, height + 24), settings);
                menu.replace_catalog(Index::new(
                    (0..24)
                        .map(|n| App {
                            id: n.to_string(),
                            name: format!("Test {n}"),
                        })
                        .collect(),
                ));
                let compact = menu.height();
                for query in ["test", "2.5 GiB in MiB", "1/0", "unknown"] {
                    menu.set_query(query.into());
                    for ms in [0, 54, 55, 60, 95, 119] {
                        let mut frame = Frame::build(&menu, 96, Notice::Idle, &HashMap::new());
                        let mut motion = SearchMotion::default();
                        let start = Instant::now();
                        motion.update(View::Home, compact, true, start);
                        motion.update(View::Results, frame.height, true, start);
                        let target = frame.height;
                        motion.update(
                            View::Results,
                            target,
                            true,
                            start + Duration::from_millis(ms),
                        );
                        if !motion.running() {
                            continue;
                        }
                        frame.resize_search(motion.shown, pin_opacity(Duration::from_millis(ms)));
                        let bottom = frame.height - frame.appearance.footer();
                        for c in &frame.controls {
                            let (x, y, w, h) = c.bounds;
                            assert!(
                                x >= 0 && y >= 0 && x + w <= frame.width && y + h <= frame.height,
                                "{query} {width} {large} {ms} {} {:?}",
                                c.id,
                                c.bounds
                            );
                            if matches!(c.id, ALL | PREV | NEXT | PAGE | WEB) {
                                assert!(y >= bottom);
                            } else {
                                assert!(y + h <= bottom);
                                assert!(ms >= 55 || c.id == CLEAR);
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn halfway_with_more_input_and_reversal_starts_at_the_displayed_height() {
        let mut m = SearchMotion::default();
        let now = Instant::now();
        let at = |ms| now + Duration::from_millis(ms);
        m.update(View::Home, 248, true, now);
        m.update(View::Results, 424, true, now);
        assert_eq!(m.shown, 248);
        m.update(View::Results, 424, true, at(23));
        m.update(View::Results, 424, true, at(60));
        assert_eq!(m.shown, 402);
        m.update(View::Home, 248, true, at(60));
        assert_eq!(m.shown, 402);
        m.update(View::Results, 424, true, at(60));
        assert_eq!(m.shown, 402);
        m.update(View::Results, 424, true, at(180));
        assert_eq!(m.shown, 424);
        assert!(!m.running());
        m.update(View::Home, 248, true, at(181));
        m.update(View::Home, 248, true, at(231));
        assert_eq!(m.shown, 270);
        m.update(View::Home, 248, true, at(281));
        assert_eq!(m.shown, 248);
        assert!(!m.running());
    }

    #[test]
    fn reduced_motion_reflow_and_catalog_never_leave_a_timer_running() {
        let mut m = SearchMotion::default();
        let now = Instant::now();
        m.update(View::Home, 248, true, now);
        m.update(View::Results, 424, true, now);
        assert!(m.running());
        for (view, target, enabled) in [
            (View::Results, 424, false),
            (View::Home, 248, false),
            (View::Catalog, 424, true),
            (View::Results, 424, true),
            (View::Home, 424, true),
        ] {
            m.update(view, target, enabled, now);
            assert_eq!(m.shown, target);
            assert!(!m.running());
        }
    }
}
