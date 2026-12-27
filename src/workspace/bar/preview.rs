//! On-demand compositor thumbnails. No screen captures or image files.
use super::*;
use crate::{
    surface::halo,
    workspace::{controls, window::emit},
};
use new_win::{
    native::media::{Command, Playing},
    start::menu::pixels,
};
use windows::{
    Win32::{
        Graphics::{Dwm::*, Gdi::*},
        System::LibraryLoader::GetModuleHandleW,
        UI::Controls::DRAWITEMSTRUCT,
    },
    core::{Error, w},
};

pub const SHOW: usize = 2;
pub const LEAVE: usize = 3;
/// The live windows come after their cards.
pub const COME: usize = 27;
pub const CARD: u16 = 210;
pub const CLOSE: u16 = 220;
pub const PREVIOUS: u16 = 230;
pub const NEXT: u16 = 231;
pub const BODY: u16 = 240;
/// The sign of a window that stays above all others.
pub const ABOVE: u16 = 245;
/// The three buttons of the player, then its words.
pub const PLAYER: u16 = 250;
const WORDS: u16 = PLAYER + 3;
const LIMIT: usize = 5;

fn fit(source: SIZE, bounds: RECT) -> Option<RECT> {
    let (w, h) = (bounds.right - bounds.left, bounds.bottom - bounds.top);
    if source.cx <= 0 || source.cy <= 0 || w < 1 || h < 1 {
        return None;
    }
    let scale = (f64::from(w) / f64::from(source.cx)).min(f64::from(h) / f64::from(source.cy));
    let (width, height) = (
        (f64::from(source.cx) * scale).round() as i32,
        (f64::from(source.cy) * scale).round() as i32,
    );
    let left = bounds.left + (w - width) / 2;
    let top = bounds.top + (h - height) / 2;
    Some(RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    })
}

fn rect(window: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    unsafe { GetWindowRect(window, &mut r) }.ok()?;
    Some(r)
}

pub fn over(window: HWND) -> bool {
    let Some(r) = rect(window) else {
        return false;
    };
    let mut p = POINT::default();
    unsafe { GetCursorPos(&mut p).is_ok() && PtInRect(&r, p).as_bool() }
}

pub(super) struct Live(isize);
impl Live {
    /// Nothing is shown until `place`.
    pub(super) fn of(parent: HWND, source: HWND) -> Option<Self> {
        unsafe { DwmRegisterThumbnail(parent, source) }
            .ok()
            .map(Self)
    }

    /// `rects` holds the place in the parent and the part of the source
    /// window, `frame` the source window on the screen.
    pub(super) fn place(&self, rects: Option<(RECT, RECT)>, frame: RECT) {
        let mut props = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_VISIBLE | DWM_TNP_SOURCECLIENTAREAONLY,
            fVisible: rects.is_some().into(),
            ..Default::default()
        };
        unsafe {
            if let Some((place, mut source)) = rects
                && let Ok(size) = DwmQueryThumbnailSourceSize(self.0)
            {
                // A window with another DPI has a source of another size.
                let (w, h) = (frame.right - frame.left, frame.bottom - frame.top);
                for (v, from, to) in [
                    (&mut source.left, w, size.cx),
                    (&mut source.right, w, size.cx),
                    (&mut source.top, h, size.cy),
                    (&mut source.bottom, h, size.cy),
                ] {
                    *v = (i64::from(*v) * i64::from(to) / i64::from(from.max(1))) as i32;
                }
                props.dwFlags |= DWM_TNP_RECTDESTINATION | DWM_TNP_RECTSOURCE;
                props.rcDestination = place;
                props.rcSource = source;
            }
            let _ = DwmUpdateThumbnailProperties(self.0, &props);
        }
    }

    pub(super) fn light(&self, solid: u8) {
        let props = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_OPACITY,
            opacity: solid,
            ..Default::default()
        };
        let _ = unsafe { DwmUpdateThumbnailProperties(self.0, &props) };
    }

    fn new(parent: HWND, target: Target, bounds: RECT) -> Option<Self> {
        let live = Self::shown(parent, target.window()?)?;
        live.show(Some(bounds)).then_some(live)
    }

    /// The same for a window that lets others see it.
    pub(super) fn shown(parent: HWND, source: HWND) -> Option<Self> {
        let mut affinity = 0;
        let asked = unsafe { GetWindowDisplayAffinity(source, &mut affinity) };
        if asked.is_ok() && affinity != 0 {
            return None;
        }
        Self::of(parent, source)
    }

    /// The width and the height of the window.
    pub(super) fn size(&self) -> Option<(i32, i32)> {
        let size = unsafe { DwmQueryThumbnailSourceSize(self.0) }.ok()?;
        (size.cx > 0 && size.cy > 0).then_some((size.cx, size.cy))
    }

    /// The whole window in the middle of this place, or nothing of it.
    pub(super) fn show(&self, bounds: Option<RECT>) -> bool {
        let place = bounds.and_then(|bounds| {
            let (cx, cy) = self.size()?;
            fit(SIZE { cx, cy }, bounds)
        });
        let props = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_SOURCECLIENTAREAONLY,
            rcDestination: place.unwrap_or_default(),
            fVisible: place.is_some().into(),
            ..Default::default()
        };
        unsafe { DwmUpdateThumbnailProperties(self.0, &props) }.is_ok() && place.is_some()
    }
}
impl Drop for Live {
    fn drop(&mut self) {
        unsafe {
            let _ = DwmUnregisterThumbnail(self.0);
        }
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => return crate::surface::whole::paint(hwnd),
            WM_PRINTCLIENT => {
                let dc = HDC(w.0 as *mut _);
                let (right, bottom) = crate::surface::whole::size(hwnd);
                let r = RECT {
                    right,
                    bottom,
                    ..Default::default()
                };
                controls::themed(|t, dpi, _| {
                    flyout::paint::sheet(dc, r, (0, 0), (right, bottom), t);
                    let (d, edge) = (pixels(32, dpi), t.edge(0xffffff30));
                    crate::ink::ring(dc, r, d, pixels(1, dpi), edge);
                });
            }
            WM_COMMAND if l.0 != 0 && (w.0 >> 16) as u32 == BN_CLICKED => {
                emit(Event::Button(w.0 as u16))
            }
            WM_DRAWITEM if l.0 != 0 => {
                controls::paint(&*(l.0 as *const DRAWITEMSTRUCT));
                return LRESULT(1);
            }
            WM_CLOSE => emit(Event::Button(0)),
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
    }
    LRESULT(0)
}

pub struct Popup {
    handle: HWND,
    live: Vec<Option<Live>>,
    pub from: u16,
    pub offset: usize,
    pub tasks: Vec<Target>,
    pub selected: usize,
    /// Where the keyboard is: 0 is the window, 1 its cross, then the player.
    pub stop: usize,
    pub keyboard: bool,
    player: Option<Playing>,
    /// The buttons of the player with their signs.
    taps: Vec<(u16, &'static str)>,
    /// The card under the middle button while it is down.
    pressed: Option<(u16, Target)>,
    /// The window of the card that the left button holds.
    carried: Option<Target>,
    /// How solid the live windows are.
    light: u8,
    /// Other cards are already in the place of these.
    pub followed: bool,
    away: Option<Instant>,
    /// The pointer has not moved since the cards changed under it.
    still: Option<POINT>,
    pub total: usize,
    buttons: Vec<HWND>,
    labels: Vec<String>,
    notes: Vec<&'static str>,
}

fn part(card: paint::Card) -> Option<paint::Item> {
    Some(paint::Item {
        card: Some(card),
        ..paint::Item::new(Role::App(0))
    })
}

fn symbol(id: u16, mark: &'static str, active: bool) {
    let bar = part(paint::Card::Symbol(mark));
    controls::button(
        id,
        Button {
            active,
            bar,
            ..Default::default()
        },
    );
}

fn picture(n: u16, note: &str, active: bool) {
    controls::button(
        BODY + n,
        Button {
            label: note.into(),
            active,
            bar: part(paint::Card::Picture),
            ..Default::default()
        },
    );
}

impl Popup {
    pub fn new(
        win: &Window,
        from: u16,
        group: &Group,
        icon: Option<Rc<controls::Icon>>,
        offset: usize,
        keyboard: bool,
        player: Option<&Playing>,
    ) -> Result<Self> {
        let area = win.bounds.get();
        let p = |x| win.px(x);
        let space = (area.right - area.left - p(38)).max(1);
        let max = (space / p(266)).clamp(1, LIMIT as i32) as usize;
        let count = group.windows.len().min(max);
        let offset = offset.min(group.windows.len().saturating_sub(count));
        let slice = &group.windows[offset..offset + count];
        let width = p(14 + 266 * count as i32);
        // One row for all windows: it is the program that plays, not a window.
        let height = p(if player.is_some() { 246 } else { 211 });
        let anchor = rect(win.child(from)).ok_or_else(Error::from_thread)?;
        let left = ((anchor.left + anchor.right - width) / 2)
            .min(area.right - p(12) - width)
            .max(area.left + p(12));
        let top = (anchor.top - height - p(12)).max(area.top);
        unsafe {
            let class = w!("new_win.Thumbnails");
            let instance: HINSTANCE = GetModuleHandleW(None)?.into();
            let spec = WNDCLASSW {
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                lpfnWndProc: Some(proc),
                hInstance: instance,
                lpszClassName: class,
                ..Default::default()
            };
            if RegisterClassW(&spec) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err(Error::from_thread());
            }
            let handle = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class,
                w!("new_win · Previews"),
                WS_POPUP | WS_CLIPCHILDREN,
                left,
                top,
                width,
                height,
                Some(win.handle),
                None,
                Some(instance),
                None,
            )?;
            let mut popup = Self {
                handle,
                live: Vec::new(),
                from,
                offset,
                selected: 0,
                stop: 0,
                player: player.cloned(),
                taps: Vec::new(),
                pressed: None,
                carried: None,
                keyboard,
                light: 255,
                followed: false,
                away: None,
                still: None,
                tasks: slice.iter().map(|t| t.target).collect(),
                total: group.windows.len(),
                buttons: Vec::new(),
                labels: Vec::new(),
                notes: Vec::new(),
            };
            halo::popup(handle, (width, height), p(32));
            for (n, task) in slice.iter().enumerate() {
                let x = 11 + n as i32 * 266;
                let bounds = RECT {
                    left: p(x) + p(2),
                    top: p(44) + p(2),
                    right: p(x + 258) - p(2),
                    bottom: p(200) - p(2),
                };
                let live = Live::new(handle, task.target, bounds);
                let caption = task.title.clone();
                let leading = if n == 0 && offset > 0 { 32 } else { 0 };
                let trailing = if n + 1 == count && offset + count < group.windows.len() {
                    32
                } else {
                    0
                };
                let above = if task.target.above() { 32 } else { 0 };
                let id = CARD + n as u16;
                let card = |id: u16, start: i32, w: i32, name: &str| -> Result<HWND> {
                    CreateWindowExW(
                        WINDOW_EX_STYLE::default(),
                        w!("BUTTON"),
                        &HSTRING::from(name),
                        WS_CHILD | WS_VISIBLE | WINDOW_STYLE(BS_OWNERDRAW as u32),
                        p(start),
                        p(7),
                        p(w),
                        p(32),
                        Some(handle),
                        Some(HMENU(id as usize as *mut _)),
                        Some(instance),
                        None,
                    )
                };
                let mut bar = part(paint::Card::Title);
                if let Some(item) = &mut bar {
                    item.mark = match group.app {
                        AppKey::Files => paint::Mark::Files,
                        AppKey::Manager => paint::Mark::Manager,
                        _ => paint::Mark::App,
                    };
                }
                controls::button(
                    id,
                    Button {
                        label: task.label().into(),
                        icon: icon.clone(),
                        bar,
                        ..Default::default()
                    },
                );
                symbol(CLOSE + n as u16, "\u{e711}", false);
                popup.buttons.push(card(
                    id,
                    x + leading,
                    226 - leading - trailing - above,
                    &caption,
                )?);
                popup.labels.push(caption.clone());
                let close = win.tr("Close", "Закрити");
                popup.buttons.push(card(
                    CLOSE + n as u16,
                    x + 226,
                    32,
                    &format!("{close} {caption}"),
                )?);
                if above != 0 {
                    let id = ABOVE + n as u16;
                    symbol(id, super::above::SIGN, false);
                    let name = win.tr("No longer keep on top", "Не тримати поверх інших");
                    let name = format!("{name} · {caption}");
                    popup.buttons.push(card(id, x + 194 - trailing, 32, &name)?);
                }
                if leading != 0 {
                    symbol(PREVIOUS, "\u{e76b}", false);
                    let name = win.tr("Previous", "Попередні");
                    popup.buttons.push(card(PREVIOUS, x, 32, name)?);
                }
                if trailing != 0 {
                    symbol(NEXT, "\u{e76c}", false);
                    let name = win.tr("Next", "Наступні");
                    popup.buttons.push(card(NEXT, x + 194, 32, name)?);
                }
                let body = BODY + n as u16;
                let note = if live.is_some() {
                    ""
                } else {
                    win.tr("Preview unavailable", "Перегляд недоступний")
                };
                picture(n as u16, note, false);
                popup.notes.push(note);
                let child = CreateWindowExW(
                    WINDOW_EX_STYLE::default(),
                    w!("BUTTON"),
                    &HSTRING::from(&caption),
                    WS_CHILD | WS_VISIBLE | WINDOW_STYLE(BS_OWNERDRAW as u32),
                    p(x),
                    p(44),
                    p(258),
                    p(156),
                    Some(handle),
                    Some(HMENU(body as usize as *mut _)),
                    Some(instance),
                    None,
                )?;
                popup.buttons.push(child);
                popup.live.push(live);
            }
            if let Some(now) = player {
                popup.play(win, now, instance, 14 + 266 * count as i32)?;
            }
            if keyboard {
                popup.highlight();
            }
            Ok(popup)
        }
    }

    /// Brings the cards to the screen. `next` to others they are there at once.
    pub fn appear(&mut self, win: &Window, next: bool) {
        // The picture on the way has no live windows.
        if !next {
            halo::rise(self.handle, 16);
            self.shine(85);
        }
        halo::live(self.handle);
        halo::reveal(self.handle, || {
            let flags = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW;
            let _ = unsafe { SetWindowPos(self.handle, Some(HWND_TOP), 0, 0, 0, 0, flags) };
        });
        if next {
            // They fade like all panels when they close.
            halo::rise(self.handle, 0);
        } else if halo::rising(self.handle) {
            win.timer(COME, 15);
        } else {
            self.shine(255);
        }
    }

    fn shine(&mut self, light: u8) {
        self.light = light;
        for live in self.live.iter().flatten() {
            live.light(light);
        }
    }

    /// One more step of the live windows. False when there is nothing left to do.
    pub fn comes(&mut self) -> bool {
        if !halo::rising(self.handle) {
            self.shine(self.light.saturating_add(85));
        }
        self.light < 255
    }

    /// Adds the row of the player to a preview that is so wide.
    fn play(&mut self, win: &Window, now: &Playing, instance: HINSTANCE, width: i32) -> Result<()> {
        let known = [&now.title, &now.artist];
        let known = known.into_iter().filter(|words| !words.is_empty());
        let words = known.cloned().collect::<Vec<_>>().join(" · ");
        let row = |id: u16, x: i32, w: i32, name: &str, style: WINDOW_STYLE| unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("BUTTON"),
                &HSTRING::from(name),
                WS_CHILD | WS_VISIBLE | WINDOW_STYLE(BS_OWNERDRAW as u32) | style,
                win.px(x),
                win.px(205),
                win.px(w),
                win.px(32),
                Some(self.handle),
                Some(HMENU(id as usize as *mut _)),
                Some(instance),
                None,
            )
        };
        let middle = |c: &Command| matches!(c, Command::Play | Command::Pause);
        // A button that goes must not bring another one under the pointer.
        let alone = now.commands.iter().all(middle);
        let place = |command: Command| match command {
            Command::Previous => 0,
            Command::Play | Command::Pause if alone => 2,
            Command::Play | Command::Pause => 1,
            Command::Next | Command::To(_) => 2,
        };
        let right = width - 11;
        let left = |command| right - 96 + 32 * i32::from(place(command));
        for &command in &now.commands {
            let id = PLAYER + place(command);
            let (mark, name) = sound::tap(win, command);
            symbol(id, mark, false);
            let name = match (middle(&command), &*words) {
                (true, words) if !words.is_empty() => format!("{name} · {words}"),
                _ => name.to_owned(),
            };
            let button = row(id, left(command), 32, &name, WINDOW_STYLE(0))?;
            self.buttons.push(button);
            self.taps.push((id, mark));
        }
        controls::button(
            WORDS,
            Button {
                label: words.clone(),
                bar: part(paint::Card::Words),
                ..Default::default()
            },
        );
        let end = now.commands.first().map_or(right, |&c| left(c) - 8);
        let words = row(WORDS, 16, end - 16, &words, WS_DISABLED)?;
        self.buttons.push(words);
        Ok(())
    }

    /// The program of the player and what this button asks of it.
    pub fn tapped(&self, id: u16) -> Option<(String, Command)> {
        let n = self.taps.iter().position(|tap| tap.0 == id)?;
        let now = self.player.as_ref()?;
        Some((now.app.clone(), *now.commands.get(n)?))
    }
    pub fn plays(&self) -> Option<&Playing> {
        self.player.as_ref()
    }

    /// The button that the keyboard would press.
    pub fn chosen(&self) -> u16 {
        match self.stop {
            0 => CARD + self.selected as u16,
            1 => CLOSE + self.selected as u16,
            n => self.taps.get(n - 2).map_or(0, |tap| tap.0),
        }
    }
    pub fn next_stop(&mut self) {
        self.keyboard = true;
        self.stop = (self.stop + 1) % (2 + self.taps.len());
        self.highlight();
    }

    pub fn matches(&self, group: &Group) -> bool {
        self.total == group.windows.len()
            && self.tasks.iter().zip(&self.labels).eq(group
                .windows
                .iter()
                .skip(self.offset)
                .take(self.tasks.len())
                .map(|t| (&t.target, &t.title)))
    }

    pub fn highlight(&self) {
        for (n, note) in self.notes.iter().enumerate() {
            // The pointer shows by itself where it is.
            let here = n == self.selected && self.keyboard;
            symbol(CLOSE + n as u16, "\u{e711}", here && self.stop == 1);
            picture(n as u16, note, here && self.stop == 0);
        }
        for (n, &(id, mark)) in self.taps.iter().enumerate() {
            symbol(id, mark, self.keyboard && self.stop == n + 2);
        }
        for &child in &self.buttons {
            unsafe {
                let _ = InvalidateRect(Some(child), None, false);
            }
        }
    }
    /// The card that a control belongs to, and its window.
    pub fn card(&self, id: u16) -> Option<(u16, Target)> {
        let n = match id {
            CARD..=214 => id - CARD,
            CLOSE..=224 => id - CLOSE,
            BODY..=244 => id - BODY,
            ABOVE..=249 => id - ABOVE,
            _ => return None,
        };
        Some((n, *self.tasks.get(usize::from(n))?))
    }
    #[cfg(test)]
    pub fn has(&self, id: u16) -> bool {
        unsafe { GetDlgItem(Some(self.handle), id.into()) }.is_ok()
    }
    /// The card that was pressed and released with the middle button.
    pub fn middle(&mut self, id: u16, down: bool) -> Option<u16> {
        let card = self.card(id);
        if down {
            self.pressed = card;
            return None;
        }
        let same = self.pressed.take() == card;
        card.filter(|_| same).map(|(n, _)| n)
    }
    /// A card can be dragged to another display. The answer is its window when
    /// the button is released there.
    pub fn carry(&mut self, id: u16, msg: u32, there: bool) -> Option<Target> {
        match msg {
            WM_LBUTTONDOWN if !(CLOSE..=224).contains(&id) => {
                self.carried = self.card(id).map(|(_, target)| target);
            }
            WM_MOUSEMOVE if self.carried.is_some() => unsafe {
                let shape = if there { IDC_SIZEALL } else { IDC_ARROW };
                let _ = LoadCursorW(None, shape).map(|shape| SetCursor(Some(shape)));
            },
            WM_LBUTTONUP => return self.carried.take().filter(|_| there),
            _ => {}
        }
        None
    }
    /// The pointer came to a control of the cards or left them.
    pub fn point(&mut self, id: u16) {
        let card = self.card(id);
        self.pressed = self.pressed.filter(|_| self.pressed == card);
        if let Some((card, _)) = card.filter(|_| !self.keyboard) {
            self.selected = usize::from(card);
        }
        self.highlight();
    }
    /// Windows shows a white sheet instead of a window that is closing.
    pub fn leaves(&mut self, card: u16) {
        self.live[usize::from(card)] = None;
    }
    /// The cards changed. They stay until the pointer moves.
    pub fn rest(&mut self) {
        let mut mouse = POINT::default();
        self.still = unsafe { GetCursorPos(&mut mouse) }.is_ok().then_some(mouse);
    }
    pub fn expired(&mut self, win: &Window) -> bool {
        if self.keyboard {
            return unsafe { GetForegroundWindow() } != win.handle;
        }
        let Some(mut region) = rect(self.handle) else {
            return true;
        };
        // The pressed card keeps the mouse until it is released.
        if self.carried.is_some() {
            if unsafe { IsChild(self.handle, GetCapture()) }.as_bool() {
                return false;
            }
            self.carried = None;
        }
        let Some(anchor) = rect(win.child(self.from)) else {
            return true;
        };
        let mut mouse = POINT::default();
        region.bottom = anchor.top;
        if unsafe {
            let known = GetCursorPos(&mut mouse).is_ok();
            if self.still != Some(mouse) {
                self.still = None;
            }
            known
                && (self.still.is_some()
                    || PtInRect(&anchor, mouse).as_bool()
                    || PtInRect(&region, mouse).as_bool())
        } {
            self.away = None;
            false
        } else {
            self.away.get_or_insert_with(Instant::now).elapsed() >= Duration::from_millis(220)
        }
    }
}
impl Drop for Popup {
    fn drop(&mut self) {
        // The next cards appear in the same frame.
        if self.followed {
            halo::cover(self.handle, true);
            self.live.clear();
        }
        unsafe {
            let _ = DestroyWindow(self.handle);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires Windows Desktop Window Manager"]
    fn live_two_card_preview() -> Result<()> {
        // A tool window like the bar itself is deliberately filtered out.
        let mut win = Window::isolated(Surface::Files)?;
        win.button(FILES, "Test")?;
        win.place(FILES, 100, 0, 44, 48);
        unsafe {
            let _ = ShowWindow(win.handle, SW_SHOWNOACTIVATE);
            let _ = UpdateWindow(win.handle);
        }
        // A second top-level HWND avoids duplicating the first source and
        // does not share the app's thread-local control registry.
        let second = unsafe {
            CreateWindowExW(
                WS_EX_APPWINDOW,
                w!("STATIC"),
                w!("Test B"),
                WS_OVERLAPPEDWINDOW,
                40,
                40,
                360,
                240,
                None,
                None,
                None,
                None,
            )?
        };
        unsafe {
            let _ = ShowWindow(second, SW_SHOWNOACTIVATE);
            let _ = UpdateWindow(second);
        }
        let first = Target::capture(win.handle).unwrap();
        let other = Target::capture(second).unwrap();
        assert_ne!(first, other);
        let task = |target, title: &str| Task {
            target,
            app: AppKey::Files,
            title: title.into(),
            active: false,
        };
        let mut group = Group {
            app: AppKey::Files,
            windows: vec![task(first, "Test A"), task(other, "Test B")],
        };
        let mut popup = Popup::new(&win, FILES, &group, None, 0, true, None)?;
        popup.appear(&win, false);
        assert_eq!(popup.live.len(), 2);
        unsafe {
            let _ = RedrawWindow(
                Some(popup.handle),
                None,
                None,
                RDW_UPDATENOW | RDW_INVALIDATE | RDW_ALLCHILDREN,
            );
        }
        assert_eq!(popup.tasks, [first, other]);
        assert!(popup.matches(&group));
        group.windows.swap(0, 1);
        assert!(!popup.matches(&group));
        drop(popup);
        assert!(first.window().is_some());
        assert!(other.window().is_some());
        unsafe { DestroyWindow(second)? };
        assert!(other.window().is_none());
        assert!(first.window().is_some());
        Ok(())
    }

    #[test]
    fn thumbnail_keeps_the_source_aspect_ratio() {
        let bounds = RECT {
            left: 11,
            top: 44,
            right: 269,
            bottom: 200,
        };
        let wide = fit(SIZE { cx: 1920, cy: 1080 }, bounds).unwrap();
        assert_eq!((wide.right - wide.left, wide.bottom - wide.top), (258, 145));
        let tall = fit(SIZE { cx: 1080, cy: 1920 }, bounds).unwrap();
        assert_eq!((tall.right - tall.left, tall.bottom - tall.top), (88, 156));
        assert!(fit(SIZE::default(), bounds).is_none());
    }
}
