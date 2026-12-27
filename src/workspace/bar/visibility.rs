use super::*;
use crate::surface::halo;
use new_win::{
    native::{displays, tray::strip},
    taskbar::Hide,
};
use windows::{
    Win32::{
        Graphics::{
            Dwm::DwmFlush,
            Gdi::{MONITOR_DEFAULTTONULL, MonitorFromPoint, PtInRect},
        },
        System::SystemServices::SS_NOTIFY,
    },
    core::w,
};
pub(super) const REVEAL: usize = 8;
const RISE: Duration = Duration::from_millis(120);
const LEAVE: Duration = Duration::from_millis(110);
/// The bar does not wait longer for the list of windows before it appears.
const LISTED: Duration = Duration::from_millis(if cfg!(test) { 5000 } else { 60 });
/// The bar does not wait longer for the window that it comes with.
const PREPARED: Duration = Duration::from_millis(300);

#[derive(Default)]
pub(super) struct Visibility {
    hidden: bool,
    since: Option<Instant>,
    pub fullscreen: bool,
    start_open: bool,
    /// The bar hides only from windows, and there is none in its place.
    free: bool,
    /// Painted, but not on the screen yet.
    prepared: Option<Instant>,
    requested: Option<Instant>,
    cover: Option<Cover>,
}

/// Nobody sees this window, but it takes the mouse. The hidden bar of Windows
/// waits for the mouse in the last pixels of the screen and would rise before
/// the own one.
pub(super) struct Cover(HWND);
impl Cover {
    pub fn new(area: RECT) -> Option<Self> {
        let style = WS_POPUP | WS_VISIBLE | WINDOW_STYLE(SS_NOTIFY.0);
        unsafe {
            let cover = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("STATIC"),
                None,
                style,
                area.left,
                area.top,
                area.right - area.left,
                area.bottom - area.top,
                None,
                None,
                None,
                None,
            );
            let cover = Self(cover.ok()?);
            // Windows leaves out a window with no opacity at all.
            SetLayeredWindowAttributes(cover.0, COLORREF(0), 1, LWA_ALPHA).ok()?;
            Some(cover)
        }
    }
}
impl Drop for Cover {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

fn pointer_in(area: RECT) -> bool {
    let mut p = POINT::default();
    unsafe { GetCursorPos(&mut p).is_ok() && PtInRect(&area, p).as_bool() }
}

/// Moves the bar over the edge of the screen. A bar on its way out comes back
/// when the pointer returns to it. Tells whether it is on the screen then.
fn slide(win: &Window, place: RECT, mut up: bool) -> bool {
    let height = (place.bottom - place.top) as f32;
    let (mut from, mut start) = (if up { height } else { 0.0 }, Instant::now());
    loop {
        let time = if up { RISE } else { LEAVE };
        let t = (start.elapsed().as_secs_f32() / time.as_secs_f32()).min(1.0);
        let below = if up {
            from * (1.0 - t).powi(3)
        } else {
            height * t * t
        };
        let top = place.top + below.round() as i32;
        move_to(win, (place.left, top));
        // A picture of the display for each step.
        let _ = unsafe { DwmFlush() };
        if t >= 1.0 {
            return up;
        }
        if !up && pointer_in(RECT { top, ..place }) {
            (up, from, start) = (true, below, Instant::now());
        }
    }
}

fn move_to(win: &Window, (x, y): (i32, i32)) {
    let flags = SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOSIZE;
    let _ = unsafe { SetWindowPos(win.handle, None, x, y, 0, 0, flags) };
}

impl Visibility {
    pub fn request(&mut self, now: Instant) {
        self.requested = Some(now);
    }
    fn change(&mut self, now: Instant, auto: bool, stay: bool, edge: bool) -> Option<bool> {
        let stay = stay
            || self
                .requested
                .is_some_and(|start| now.saturating_duration_since(start) < Duration::from_secs(2));
        let delay = if self.fullscreen {
            0
        } else if self.hidden {
            if !auto || stay {
                0
            } else if edge {
                120
            } else {
                self.since = None;
                return None;
            }
        } else if !auto || stay {
            self.since = None;
            return None;
        } else {
            500
        };
        if self.fullscreen && self.hidden {
            self.since = None;
            return None;
        }
        if now.duration_since(*self.since.get_or_insert(now)) < Duration::from_millis(delay) {
            return None;
        }
        self.hidden = !self.hidden;
        self.since = None;
        Some(!self.hidden)
    }

    /// A full screen program is on the display.
    pub fn covered(&self) -> bool {
        self.fullscreen
    }

    pub(super) fn sync_timer(win: &Window) {
        let options = win.bar_options();
        let height = options.hides().then(|| win.px(options.height.into()));
        tasks::hides(win.handle, height);
        if options.hides() {
            win.timer(REVEAL, 60)
        } else {
            win.stop_timer(REVEAL)
        }
    }
}

impl Bar {
    pub(super) fn visibility(&mut self, win: &Window, check_fullscreen: bool) {
        let hide = win.bar_options().hide;
        let auto = hide != Hide::Never;
        let late = |at: &mut Instant| at.elapsed() > PREPARED;
        if self.visibility.prepared.take_if(late).is_some() && halo::covered(win.handle) {
            halo::cover(win.handle, false);
        }
        if check_fullscreen {
            self.visibility.fullscreen = displays::covered(win.bounds.get());
            self.visibility.start_open = auto
                && win.primary()
                // A covered Start calls the bar itself.
                && tasks::own_window(Surface::Start).is_some_and(|h| {
                    unsafe { IsWindowVisible(h) }.as_bool() && !halo::covered(h)
                });
            let mut place = RECT::default();
            self.visibility.free = hide == Hide::Covered
                && unsafe { GetWindowRect(win.handle, &mut place) }.is_ok()
                && !tasks::taken(place);
        }
        let mut stay = false;
        let mut edge = false;
        if auto && !self.visibility.fullscreen {
            let mut r = RECT::default();
            let mut p = POINT::default();
            unsafe {
                if GetWindowRect(win.handle, &mut r).is_ok()
                    && GetCursorPos(&mut p).is_ok()
                    && (r.left..r.right).contains(&p.x)
                {
                    // In coexistence mode use the last free pixel above the Windows bar.
                    edge = p.y == r.bottom - 1 && !dropper::open();
                    stay = !self.visibility.hidden && (r.top..r.bottom).contains(&p.y);
                }
                stay |= self.held.is_some()
                    || self.icon_menu_open()
                    || self.popup.is_some()
                    || self.busy()
                    // After a menu that the mouse has opened it stays in front.
                    || GetForegroundWindow() == win.handle && !crate::workspace::window::by_mouse()
                    || self.visibility.start_open
                    || self.visibility.free;
            }
        }
        let place = |after, order| unsafe {
            let still = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE;
            let _ = SetWindowPos(win.handle, Some(after), 0, 0, 0, 0, still | order);
        };
        let touched = edge && self.visibility.hidden && self.visibility.since.is_none();
        let change = self.visibility.change(Instant::now(), auto, stay, edge);
        if touched && change.is_none() {
            // The answers come before the bar does.
            self.name_desktop();
            self.name_network();
            self.name_viewers();
            self.list_windows(win, true);
        }
        if change == Some(false) {
            // A screenshot and the volume stay without the bar.
            if self.busy() || self.visibility.fullscreen {
                self.hide_panel(win);
                self.loud = None;
            }
            self.dismiss(win);
        }
        match change {
            Some(true) if unsafe { IsWindowVisible(win.handle) }.as_bool() => {
                place(HWND_TOPMOST, Default::default());
            }
            Some(true) => {
                self.paint_covered(win);
                let slides = self.slides(win);
                if let Some(at) = slides {
                    move_to(win, (at.left, at.bottom));
                }
                halo::cover(win.handle, false);
                if let Some(at) = slides {
                    slide(win, at, true);
                }
            }
            Some(false) if auto => {
                let slides = self.slides(win).filter(|_| !self.visibility.fullscreen);
                if slides.is_some_and(|at| slide(win, at, false)) {
                    self.visibility.hidden = false;
                } else {
                    // Unlike SetWindowPos this gives the keyboard to the next window.
                    let _ = unsafe { ShowWindow(win.handle, SW_HIDE) };
                    if let Some(at) = slides {
                        move_to(win, (at.left, at.top));
                    }
                }
            }
            // Behind a full screen program the bar is ready for its end. The
            // picture of a screenshot, for one, covers all only for a moment.
            Some(false) => place(unsafe { GetForegroundWindow() }, Default::default()),
            None if !self.hidden() && check_fullscreen && strip::beneath(win.handle) => {
                place(HWND_TOPMOST, Default::default());
            }
            None => {}
        }
        if change.is_some() || check_fullscreen {
            self.cover_edge(win, auto);
        }
    }

    /// Nothing is painted outside of the screen, so all of the bar is painted
    /// in its place.
    fn paint_covered(&mut self, win: &Window) {
        self.tick(win, false);
        self.settle_windows(win);
        self.look_first(win);
        halo::cover(win.handle, true);
        let still = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW;
        let _ = unsafe { SetWindowPos(win.handle, Some(HWND_TOPMOST), 0, 0, 0, 0, still) };
        halo::draw(win.handle);
    }

    /// The first picture of the bar has no button of a closed window.
    fn settle_windows(&mut self, win: &Window) {
        let began = Instant::now();
        loop {
            self.ready(win);
            self.list_windows(win, self.stale);
            if !self.loading || began.elapsed() > LISTED {
                return;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Whether a program fills the display at this moment. No test asks which
    /// window is in front.
    pub(super) fn covered_now(&mut self, win: &Window) -> bool {
        if !cfg!(test) {
            self.visibility.fullscreen = displays::covered(win.bounds.get());
        }
        self.visibility.fullscreen
    }

    /// Paints a bar that has hidden itself, for a window that it comes with.
    pub(super) fn prepare(&mut self, win: &Window) -> bool {
        self.visibility.fullscreen = displays::covered(win.bounds.get());
        if !self.visibility.hidden
            || self.visibility.fullscreen
            || unsafe { IsWindowVisible(win.handle) }.as_bool()
        {
            return false;
        }
        self.visibility.hidden = false;
        self.visibility.since = None;
        self.visibility.prepared = Some(Instant::now());
        self.paint_covered(win);
        self.cover_edge(win, win.bar_options().hides());
        true
    }

    /// Opens a panel by a key. A hidden bar comes in the same frame, and stays
    /// away if nothing has opened.
    pub(super) fn together<T>(&mut self, win: &Window, open: impl FnOnce(&mut Self) -> T) -> T {
        let prepared = self.prepare(win);
        let result = open(self);
        if prepared {
            self.visibility.prepared = None;
            if self.panel().is_some() || self.popup.is_some() {
                halo::cover(win.handle, false);
                if let Some(panel) = self.panel() {
                    halo::coming(panel.hwnd);
                }
            } else {
                self.visibility.hidden = true;
                let _ = unsafe { ShowWindow(win.handle, SW_HIDE) };
            }
        }
        result
    }

    /// The place of the bar, unless it has to appear at once.
    fn slides(&self, win: &Window) -> Option<RECT> {
        let mut r = RECT::default();
        unsafe { GetWindowRect(win.handle, &mut r) }.ok()?;
        // shortcut: a display below would show the bar on its way there, cut
        // it with a region when someone has such displays.
        let below = POINT {
            x: (r.left + r.right) / 2,
            y: r.bottom,
        };
        let alone = unsafe { MonitorFromPoint(below, MONITOR_DEFAULTTONULL) }.is_invalid();
        (alone && win.animations()).then_some(r)
    }

    fn cover_edge(&mut self, win: &Window, auto: bool) {
        let cover = &mut self.visibility.cover;
        let area = (auto && self.visibility.hidden && !self.visibility.fullscreen)
            .then(|| strip::waiting(win.bounds.get()))
            .flatten();
        let Some(area) = area else {
            *cover = None;
            return;
        };
        let cover = match cover {
            Some(cover) => cover,
            None => match Cover::new(area) {
                Some(new) => cover.insert(new),
                None => return,
            },
        };
        if strip::beneath(cover.0) {
            let still = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE;
            let _ = unsafe { SetWindowPos(cover.0, Some(HWND_TOPMOST), 0, 0, 0, 0, still) };
        }
    }

    pub(super) fn hidden(&self) -> bool {
        self.visibility.hidden
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn relaunch_reveals_the_existing_bar_without_covering_a_game() {
        let t = Instant::now();
        let mut v = Visibility {
            hidden: true,
            ..Default::default()
        };
        v.request(t);
        assert_eq!(v.change(t, true, false, false), Some(true));
        assert_eq!(
            v.change(t + Duration::from_secs(1), true, false, false),
            None
        );
        v.fullscreen = true;
        assert_eq!(
            v.change(t + Duration::from_secs(1), true, false, false),
            Some(false)
        );
        assert_eq!(
            v.change(t + Duration::from_secs(1), true, false, false),
            None
        );
        v.fullscreen = false;
        assert_eq!(
            v.change(t + Duration::from_secs(4), true, false, false),
            None
        );
    }
    #[test]
    fn start_stands_above_a_hiding_bar_that_takes_nothing_from_other_windows() -> Result<()> {
        // On a desktop of its own, or it finds the bar of another test.
        crate::message::tests::unseen(|| {
            let win = Window::isolated(Surface::Bar)?;
            // A bar that runs beside the tests changes the area of the display.
            let areas = || -> Result<_> {
                loop {
                    let all = tasks::work_area(false)?;
                    let seen = (tasks::free_area()?, tasks::work_area(true)?);
                    if tasks::work_area(false)? == all {
                        return Ok((all, seen.0, seen.1));
                    }
                }
            };
            tasks::hides(win.handle, Some(40));
            let (all, free, above) = areas()?;
            assert_eq!(free, all);
            assert_eq!(above.bottom, all.bottom - 40);
            tasks::hides(win.handle, None);
            let (_, free, above) = areas()?;
            assert_eq!(free, above);
            Ok(())
        })
    }
    #[test]
    fn a_hidden_bar_comes_with_a_panel_that_a_key_opens_and_only_then() -> Result<()> {
        crate::message::tests::unseen(|| {
            let mut win = Window::isolated(Surface::Bar)?;
            let mut bar = Bar::build(&mut win, None, Writers::new())?;
            win.bounds.set(RECT {
                right: win.px(1440),
                bottom: win.px(900),
                ..Default::default()
            });
            let there = |bar: &Bar| {
                let there = unsafe { IsWindowVisible(win.handle) }.as_bool();
                assert_eq!(there, !bar.visibility.hidden);
                there && !halo::covered(win.handle)
            };
            bar.visibility.hidden = true;
            bar.together(&win, |_| ());
            assert!(!there(&bar));
            bar.key_command(&win, new_win::native::keys::Command::Quick)?;
            assert!(there(&bar) && bar.panel().is_some());
            Ok(())
        })
    }
    #[test]
    fn a_hidden_bar_has_no_button_of_a_closed_window_when_it_comes_back() -> Result<()> {
        crate::message::tests::unseen(|| {
            let mut win = Window::isolated(Surface::Bar)?;
            win.test_bar_options(new_win::taskbar::Options {
                hide: Hide::Always,
                ..win.bar_options()
            });
            let mut bar = Bar::build(&mut win, None, Writers::new())?;
            win.resize_hidden(1440, 48)?;
            // The window of the test itself is on no list of programs.
            let gone = Task {
                target: Target::capture(win.handle).unwrap(),
                app: AppKey::Image(r"C:\new_win-test\one.exe".into()),
                title: "One".into(),
                active: true,
            };
            let there = |bar: &Bar| {
                let mut all = bar.buttons.iter().flat_map(|g| &g.windows);
                all.any(|t| t.target == gone.target)
            };
            let open = |bar: &mut Bar| {
                bar.inventory.update(vec![gone.clone()]);
                bar.layout(&win);
                assert!(there(bar));
            };
            // Windows tells that a window has closed while nobody sees the bar.
            open(&mut bar);
            bar.visibility.hidden = true;
            bar.event(&win, Event::WindowsChanged)?;
            bar.event(&win, Event::Timer(CHANGED))?;
            assert!(bar.loading && bar.hidden());
            let began = Instant::now();
            while bar.loading && began.elapsed() < LISTED {
                bar.ready(&win);
                std::thread::sleep(Duration::from_millis(1));
            }
            assert!(!there(&bar));
            // It closes in the last moment before the bar comes.
            open(&mut bar);
            bar.stale = true;
            bar.paint_covered(&win);
            assert!(!there(&bar));
            Ok(())
        })
    }
    #[test]
    fn a_screenshot_comes_and_stays_while_the_bar_hides_itself() -> Result<()> {
        crate::message::tests::unseen(|| {
            let mut win = Window::isolated(Surface::Bar)?;
            win.test_bar_options(new_win::taskbar::Options {
                hide: Hide::Always,
                ..win.bar_options()
            });
            let mut bar = Bar::build(&mut win, None, Writers::new())?;
            win.bounds.set(RECT {
                right: win.px(1440),
                bottom: win.px(900),
                ..Default::default()
            });
            let picture = || shot::tests::taken((1920, 1080));
            let shown = |bar: &Bar| matches!(bar.overlay, Some(Overlay::Shot(_)));
            bar.visibility.hidden = true;
            bar.shot_panel(&win, picture(), None);
            assert!(shown(&bar));
            let mut place = RECT::default();
            unsafe { GetWindowRect(bar.panel().unwrap().hwnd, &mut place)? };
            assert!(
                place.bottom <= win.px(900 - 48),
                "above the place of the bar"
            );
            // It neither calls the bar nor goes away with it.
            bar.visibility(&win, false);
            assert!(bar.hidden() && shown(&bar));
            bar.visibility.hidden = false;
            bar.visibility.since = Some(Instant::now() - Duration::from_secs(1));
            bar.visibility(&win, false);
            assert!(bar.hidden() && shown(&bar));
            // Windows still covers the screen with the choice of the part.
            bar.hide_panel(&win);
            bar.visibility.fullscreen = true;
            bar.shot_panel(&win, picture(), None);
            bar.event(&win, Event::Timer(shot::COME))?;
            assert!(!shown(&bar));
            bar.visibility.fullscreen = false;
            bar.event(&win, Event::Timer(shot::COME))?;
            assert!(shown(&bar));
            Ok(())
        })
    }
    #[test]
    fn one_edge_pixel_needs_dwell_and_fullscreen_cancels_reveal() {
        let t = Instant::now();
        let at = |n| t + Duration::from_millis(n);
        let mut v = Visibility::default();
        assert_eq!(v.change(t, true, false, false), None);
        assert_eq!(v.change(at(490), true, true, false), None);
        assert_eq!(v.change(at(500), true, false, false), None);
        assert_eq!(v.change(at(1000), true, false, false), Some(false));
        assert_eq!(v.change(at(1200), true, false, true), None);
        assert_eq!(v.change(at(1319), true, false, true), None);
        v.fullscreen = true;
        assert_eq!(v.change(at(1500), true, false, true), None);
        v.fullscreen = false;
        assert_eq!(v.change(at(1700), true, false, true), None);
        assert_eq!(v.change(at(1820), true, false, true), Some(true));
        v.fullscreen = true;
        assert_eq!(v.change(at(1840), false, true, true), Some(false));
        v.fullscreen = false;
        assert_eq!(v.change(at(1841), false, false, false), Some(true));
    }
}
