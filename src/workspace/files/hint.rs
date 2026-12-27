//! The hint of a row uses only the visible listing. Never open the hovered object or select it.
//! A button without words shows its name in the same way, and also why it
//! cannot be used now.
use super::{overlay::Layer, *};
use crate::workspace::{
    chrome::{self, Beside, FileOverlay},
    controls,
};
use new_win::start::menu::pixels;
use std::time::Duration;
use windows::Win32::{
    Foundation::{POINT, RECT},
    Graphics::Gdi::*,
    System::SystemServices::{MK_LBUTTON, MK_MBUTTON, MK_RBUTTON, MK_XBUTTON1, MK_XBUTTON2},
    UI::{Controls::WM_MOUSELEAVE, WindowsAndMessaging::*},
};

const DELAY: u32 = 500;
const LIFETIME: u32 = 5000;

#[derive(Default)]
pub(super) struct Hint {
    keyboard: bool,
    last: Option<(u16, POINT)>,
    timer: Option<Pending>,
    layer: Option<Layer>,
}

struct Pending {
    /// Zero for the button that will have the focus.
    id: u16,
    cursor: Option<POINT>,
    due: Instant,
}

enum Target {
    Row(POINT, String, Beside),
    /// Below the button.
    Name(RECT, String),
}

impl Target {
    fn part(&self) -> FileOverlay<'_> {
        match self {
            Self::Row(_, text, beside) => FileOverlay::Row(text, beside),
            Self::Name(_, text) => FileOverlay::Name(text),
        }
    }

    fn corner(&self) -> POINT {
        match self {
            Self::Row(at, ..) => *at,
            Self::Name(r, _) => POINT {
                x: r.left,
                y: r.top,
            },
        }
    }

    fn place(&self, work: RECT, dpi: u32) -> Option<RECT> {
        match self {
            Self::Row(at, ..) => placement(*at, work, dpi),
            Self::Name(button, text) => {
                below(*button, work, chrome::name_size(text, dpi), pixels(6, dpi))
            }
        }
    }
}

fn below(button: RECT, work: RECT, (w, h): (i32, i32), gap: i32) -> Option<RECT> {
    if w > work.right - work.left {
        return None;
    }
    let left = button.left.clamp(work.left, work.right - w);
    let top = if button.bottom + gap + h <= work.bottom {
        button.bottom + gap
    } else {
        button.top - gap - h
    };
    (top >= work.top).then_some(RECT {
        left,
        top,
        right: left + w,
        bottom: top + h,
    })
}

/// A tab cuts its folder short, and a narrow button has only a picture.
fn has_name(win: &Window, id: u16) -> bool {
    (TAB..TAB_END).contains(&id) || win.wordless(id)
}

fn placement(pt: POINT, work: RECT, dpi: u32) -> Option<RECT> {
    let p = |n| pixels(n, dpi);
    let (w, h, gap) = (p(315), p(106), p(22));
    if w > work.right - work.left || h > work.bottom - work.top {
        return None;
    }
    let left = (pt.x + gap).clamp(work.left, work.right - w);
    let top = if pt.y + gap + h <= work.bottom {
        pt.y + gap
    } else if pt.y - gap - h >= work.top {
        pt.y - gap - h
    } else {
        return None;
    };
    Some(RECT {
        left,
        top,
        right: left + w,
        bottom: top + h,
    })
}

fn description(win: &Window, view: &Directory, row: usize) -> Option<String> {
    let entry = view.entry(row)?;
    let glyph = if entry.link {
        "\u{e71b}"
    } else if entry.folder {
        "\u{e8b7}"
    } else {
        model::entry_icon(entry).0
    };
    // The native caption holds the icon and four single-line fields.
    let clean = |s: String| s.replace(char::is_control, " ");
    let mut lines = vec![
        glyph.to_owned(),
        clean(view.value(row, 0)),
        clean(view::entry_type(win, entry)),
        clean(view.value(row, 2)),
        // With its day also in a narrow pane.
        entry
            .modified
            .and_then(|time| local::short_date(time, win.uk()))
            .unwrap_or_else(|| "—".into()),
    ];
    // A dash alone says nothing without the head of its column.
    lines.retain(|line| line != "—");
    Some(lines.join("\n"))
}

fn show(win: &Window, target: &Target) -> Option<Layer> {
    let pt = target.corner();
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        if !GetMonitorInfoW(MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST), &mut info).as_bool() {
            return None;
        }
    }
    let mut layer = Layer::new(win.handle, target.part()).ok()?;
    let round = match target {
        Target::Row(..) => 22,
        Target::Name(..) => 16,
    };
    let mut dpi = win.dpi();
    for _ in 0..2 {
        let r = target.place(info.rcWork, dpi)?;
        layer.place(r, pixels(round, dpi)).ok()?;
        let actual = crate::theme::dpi(layer.hwnd);
        if actual == dpi || actual == 0 {
            break;
        }
        dpi = actual;
    }
    Some(layer)
}

fn keyboard_row(win: &Window, id: u16) -> Option<usize> {
    if win.focused() != id {
        return None;
    }
    // Ctrl+Arrow can move focus without changing the single selection.
    let row = win.selection(id)?;
    (Selection::context_row(win.child(id)) == Some(row)).then_some(row)
}

impl Hint {
    pub(super) fn measurement_changed(&mut self, win: &Window, id: u16) {
        if self.layer.is_some() && self.timer.as_ref().is_some_and(|t| t.id == id) {
            self.dismiss(win);
        }
    }

    pub(super) fn dismiss(&mut self, win: &Window) -> bool {
        if self.timer.take().is_some() {
            win.stop_timer(HINT_TIMER);
        }
        self.layer.take().is_some()
    }

    pub(super) fn key(&mut self, win: &Window, key: VIRTUAL_KEY) -> bool {
        self.keyboard = true;
        let shown = self.dismiss(win);
        let list = (LIST..LABEL).contains(&win.focused());
        let arrow = matches!(key, VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN);
        if matches!(key, VK_TAB | VK_F6) || arrow && !list {
            // The focus moves after this.
            self.schedule(win, 0, None, DELAY);
        }
        shown && key == VK_ESCAPE
    }

    fn schedule(&mut self, win: &Window, id: u16, cursor: Option<POINT>, ms: u32) {
        if win.try_timer(HINT_TIMER, ms) {
            self.timer = Some(Pending {
                id,
                cursor,
                due: Instant::now() + Duration::from_millis(ms.into()),
            });
        } else {
            self.layer = None;
        }
    }

    pub(super) fn focus(&mut self, win: &Window, id: u16) {
        if self.keyboard && (LIST..LABEL).contains(&id) && keyboard_row(win, id).is_some() {
            self.schedule(win, id, None, DELAY);
        }
    }

    pub(super) fn pointer(&mut self, win: &Window, id: u16, msg: &MSG) {
        if msg.message == WM_MOUSELEAVE {
            if self.last.is_some_and(|(old, _)| old == id || id == 0) {
                self.last = None;
                if !self.keyboard {
                    self.dismiss(win);
                }
            }
            return;
        }
        let off = (id == 0 && msg.hwnd == win.handle)
            .then(|| win.off_at(msg.pt))
            .flatten();
        let id = off.unwrap_or(id);
        // Use the buttons recorded for this move. A drag can begin at the
        // very same point. Check live state separately when the timer fires.
        let buttons = MK_LBUTTON | MK_MBUTTON | MK_RBUTTON | MK_XBUTTON1 | MK_XBUTTON2;
        let hover = msg.message == WM_MOUSEMOVE && msg.wParam.0 & buttons.0 as usize == 0;
        if hover && self.last == Some((id, msg.pt)) {
            return;
        }
        self.keyboard = false;
        self.dismiss(win);
        self.last = Some((id, msg.pt));
        let named = (LIST..LABEL).contains(&id) || id == PREVIEW || has_name(win, id);
        if hover && named && (off.is_some() || msg.hwnd == win.child(id)) {
            self.schedule(win, id, Some(msg.pt), DELAY);
        }
    }
}

impl Pane {
    /// Only what is here already. A hint never reads a file.
    pub(super) fn beside(&self, row: usize) -> Option<Beside> {
        Some(if let Some(image) = self.view.thumbnail(row) {
            Beside::Thumbnail(image)
        } else if let Some(icon) = self.view.sign(row, true) {
            Beside::Icon(icon)
        } else {
            Beside::Sign(model::entry_icon(self.view.entry(row)?).1)
        })
    }
}

fn buttons_down() -> bool {
    [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON, VK_XBUTTON1, VK_XBUTTON2]
        .into_iter()
        .any(held)
}

impl Files {
    fn hint_target(
        &self,
        win: &Window,
        id: u16,
        cursor: Option<POINT>,
        pointer: POINT,
    ) -> Option<Target> {
        if self.launching
            || self.filter_pending
            || self.tab_drag.is_some()
            || self.handoff.is_some()
            || self.arrival.is_some()
            || win.minimized()
            || buttons_down()
            || unsafe {
                GetForegroundWindow() != win.handle
                    || !GetCapture().is_invalid()
                    || !IsWindowEnabled(win.handle).as_bool()
            }
        {
            return None;
        }
        let id = if id == 0 { win.focused() } else { id };
        // A link says where it leads.
        if id == PREVIEW {
            let at = cursor.filter(|&pt| pt == pointer)?;
            let (area, mut address) = controls::reader::link_at(win.child(id), at)?;
            const MOST: usize = 90;
            if let Some((end, _)) = address.char_indices().nth(MOST) {
                address.truncate(end);
                address.push('…');
            }
            return Some(Target::Name(area, address));
        }
        if !(LIST..LABEL).contains(&id) {
            return self.name_target(win, id, cursor, pointer);
        }
        if self.preview.is_some() || !win.tab_stop(id) {
            return None;
        }
        let pane = self.tab().panes.get(usize::from(id.checked_sub(LIST)?))?;
        if !pane.ready() {
            return None;
        }
        let (pt, row) = match cursor {
            Some(pt) => {
                if pt != pointer || unsafe { WindowFromPoint(pt) } != win.child(id) {
                    return None;
                }
                (pt, win.row_at(id, pt)?)
            }
            None => {
                let row = keyboard_row(win, id)?;
                if pane.selected() != Some(row) {
                    return None;
                }
                let mut pt = controls::visible_anchor(win.child(id), Some(row), win.px(12))?;
                pt.y -= 1;
                if win.row_at(id, pt) != Some(row) {
                    return None;
                }
                (pt, row)
            }
        };
        let beside = pane.beside(row)?;
        Some(Target::Row(pt, description(win, &pane.view, row)?, beside))
    }

    fn name_target(
        &self,
        win: &Window,
        id: u16,
        cursor: Option<POINT>,
        pointer: POINT,
    ) -> Option<Target> {
        let button = win.child(id);
        let off = !unsafe { IsWindowEnabled(button) }.as_bool();
        let below = |pt| match off {
            true => (unsafe { WindowFromPoint(pt) }) == win.handle && win.off_at(pt) == Some(id),
            false => (unsafe { WindowFromPoint(pt) }) == button,
        };
        if !has_name(win, id) || cursor.is_some_and(|pt| pt != pointer || !below(pt)) {
            return None;
        }
        let mut area = RECT::default();
        unsafe { GetWindowRect(button, &mut area) }.ok()?;
        let tab = id
            .checked_sub(TAB)
            .filter(|_| id < TAB_END)
            .and_then(|n| self.tabs.get(self.tab_offset + usize::from(n)));
        let mut text = match tab {
            Some(tab) if tab.panes.len() > 1 => {
                let folders = tab.panes.iter().map(|pane| pane.display_path(win));
                folders.collect::<Vec<_>>().join("\n")
            }
            _ => win.value(id),
        };
        if off && let Some(reason) = self.why_off(win, id) {
            text = format!("{text}\n{reason}");
        }
        (!text.is_empty()).then_some(Target::Name(area, text))
    }

    /// Tells a screen reader why a button cannot be used now.
    pub(super) fn describe_off(&self, win: &Window) {
        use operations::{COPY, CREATE, CUT, PASTE, RECYCLE, RENAME};
        for id in [
            BACK,
            NEXT,
            UP,
            PREVIEW_PREV,
            PREVIEW_NEXT,
            CREATE,
            PASTE,
            CUT,
            COPY,
            RECYCLE,
            RENAME,
            SHARE,
        ] {
            let off = !unsafe { IsWindowEnabled(win.child(id)) }.as_bool();
            win.describe(id, off.then(|| self.why_off(win, id)).flatten());
        }
    }

    fn why_off(&self, win: &Window, id: u16) -> Option<&'static str> {
        use operations::{COPY, CREATE, CUT, PASTE, RECYCLE, RENAME};
        let pane = self.pane();
        let command = [CREATE, PASTE, CUT, COPY, RECYCLE, RENAME, SHARE].contains(&id);
        Some(match id {
            BACK => win.tr("There is no earlier place", "Попереднього місця немає"),
            NEXT => win.tr("There is no later place", "Наступного місця немає"),
            UP => win.tr("There is no folder above", "Вище папок немає"),
            PREVIEW_PREV | PREVIEW_NEXT => {
                win.tr("No more files this way", "У цей бік файлів більше немає")
            }
            _ if command && pane.is_page() => {
                win.tr("Open a folder first", "Спершу відкрийте папку")
            }
            _ if command && pane.unavailable => {
                win.tr("The folder is unavailable", "Папка недоступна")
            }
            _ if command && !pane.ready() => {
                win.tr("The folder is still opening", "Папка ще відкривається")
            }
            SHARE if !pane.selection.rows.is_empty() => {
                win.tr("Only files can be shared", "Поділитися можна лише файлами")
            }
            RENAME if pane.depth.active() && pane.grouped() => win.tr(
                "Search results are renamed one at a time",
                "Результати пошуку перейменовуються по одному",
            ),
            RENAME if !self.can_rename() => win.tr(
                "Items of the shared desktop are renamed one at a time",
                "Об’єкти спільного робочого столу перейменовуються по одному",
            ),
            CUT | COPY | RECYCLE | RENAME | SHARE => win.tr(
                "Select a file or folder first",
                "Спершу виберіть файл або папку",
            ),
            _ => return None,
        })
    }

    pub(super) fn hint_timer(&mut self, win: &Window) {
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_ok() {
            self.tick_hint(win, Instant::now(), pt);
        } else {
            self.hint.dismiss(win);
        }
    }

    fn tick_hint(&mut self, win: &Window, now: Instant, pointer: POINT) {
        let Some(pending) = self.hint.timer.as_ref() else {
            return;
        };
        // KillTimer cannot withdraw an older message already in the queue.
        if now < pending.due {
            let remaining = (pending.due - now).as_millis().max(1) as u32;
            if !win.try_timer(HINT_TIMER, remaining) {
                self.hint.dismiss(win);
            }
            return;
        }
        let (id, cursor) = (pending.id, pending.cursor);
        if self.hint.dismiss(win) {
            return;
        }
        if let Some(target) = self.hint_target(win, id, cursor, pointer)
            && let Some(layer) = show(win, &target)
        {
            self.hint.layer = Some(layer);
            self.hint.schedule(win, id, cursor, LIFETIME);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn fits_above_or_below_without_covering_the_pointer() {
        let work = RECT {
            left: -1920,
            top: -1080,
            right: 0,
            bottom: 0,
        };
        for dpi in [96, 120, 144, 168, 192] {
            for x in [-1920, -1050, -1] {
                for y in [-1080, -540, -1] {
                    let pt = POINT { x, y };
                    let r = placement(pt, work, dpi).unwrap();
                    assert!(r.left >= work.left && r.right <= work.right);
                    assert!(r.top >= work.top && r.bottom <= work.bottom);
                    assert!(r.top > y || r.bottom < y);
                    assert_eq!(r.right - r.left, pixels(315, dpi));
                    assert_eq!(r.bottom - r.top, pixels(106, dpi));
                }
            }
        }
        assert!(placement(POINT::default(), RECT::default(), 96).is_none());
    }

    fn sample(folders: bool) -> Result<(Window, Files)> {
        let root = std::env::temp_dir().join(format!(
            "new-win-f37-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir(&root)?;
        if folders {
            fs::create_dir(root.join("alpha"))?;
            fs::create_dir(root.join("beta"))?;
        } else {
            fs::write(root.join("Orbit_Hero.png"), b"Hero")?;
            fs::write(root.join("Orbit_Dial.png"), b"Dial!")?;
        }
        let mut win = Window::isolated(Surface::Files)?;
        win.resize_hidden(1000, 650)?;
        let mut f = Files::new(&mut win, root.clone(), vec![])?;
        let token = f.pane_mut().begin_read();
        f.directory(
            &win,
            token,
            Move::Refresh,
            root.clone(),
            Listing::read(&root, || false),
        );
        if folders {
            fs::remove_dir(root.join("alpha"))?;
            fs::remove_dir(root.join("beta"))?;
        } else {
            fs::remove_file(root.join("Orbit_Hero.png"))?;
            fs::remove_file(root.join("Orbit_Dial.png"))?;
        }
        fs::remove_dir(root)?;
        win.rows(LIST, f.pane().view.clone(), Some(1), true);
        f.select(&win, LIST);
        f.layout(&win);
        Ok((win, f))
    }

    #[test]
    fn reads_the_hovered_row_after_originals_are_gone() -> Result<()> {
        let (win, mut f) = sample(false)?;
        let text = description(&win, &f.pane().view, 0).unwrap();
        assert_eq!(
            text.lines().skip(1).take(3).collect::<Vec<_>>(),
            ["Orbit_Dial.png", "PNG image", "5 B"]
        );
        assert!(description(&win, &f.pane().view, 2).is_none());
        assert_eq!(f.pane().entry().unwrap().name, "Orbit_Hero.png");
        assert_eq!(win.selection(LIST), Some(1));
        f.change(&win, SPLIT);
        let active = f.tab().active;
        assert_eq!(
            description(&win, &f.tab().panes[1 - active].view, 0),
            Some(text)
        );
        assert_eq!(f.tab().active, active);
        Ok(())
    }

    #[test]
    fn a_button_without_words_and_a_tab_have_a_name() -> Result<()> {
        let (win, mut f) = sample(false)?;
        assert!(has_name(&win, REFRESH) && has_name(&win, TAB));
        assert!(!has_name(&win, ADDRESS) && !has_name(&win, FIND));
        let pt = POINT { x: 5, y: 5 };
        let over = MSG {
            hwnd: win.child(REFRESH),
            ..mouse(&win, WM_MOUSEMOVE, pt)
        };
        f.filter_pointer(&win, REFRESH, &over);
        assert_eq!(f.hint.timer.as_ref().map(|t| t.id), Some(REFRESH));
        let named = |f: &Files, id| match f.name_target(&win, id, None, pt) {
            Some(Target::Name(_, text)) => text,
            _ => String::new(),
        };
        assert!(named(&f, REFRESH).starts_with("Refresh"));
        let folder = f.pane().display_path(&win).to_string();
        assert_eq!(named(&f, TAB), folder);
        f.change(&win, SPLIT);
        assert_eq!(named(&f, TAB), format!("{folder}\n{folder}"));
        Ok(())
    }

    fn spoken(win: &Window, id: u16) -> Result<String> {
        use windows::{
            Win32::UI::Accessibility::{AccessibleObjectFromWindow, IAccessible},
            core::Interface,
        };
        let mut object: Option<IAccessible> = None;
        unsafe {
            AccessibleObjectFromWindow(
                win.child(id),
                OBJID_CLIENT.0 as u32,
                &IAccessible::IID,
                (&raw mut object).cast(),
            )?;
            let text = object.unwrap().get_accDescription(&0i32.into());
            Ok(text.map(|t| t.to_string()).unwrap_or_default())
        }
    }

    #[test]
    fn a_button_that_is_off_says_why() -> Result<()> {
        let (win, mut f) = sample(false)?;
        assert!(!win.tab_stop(BACK));
        let mut r = RECT::default();
        unsafe { GetWindowRect(win.child(BACK), &mut r)? };
        let pt = POINT {
            x: (r.left + r.right) / 2,
            y: (r.top + r.bottom) / 2,
        };
        assert_eq!(win.off_at(pt), Some(BACK));
        let over = MSG {
            hwnd: win.handle,
            pt,
            ..mouse(&win, WM_MOUSEMOVE, pt)
        };
        f.filter_pointer(&win, 0, &over);
        assert_eq!(f.hint.timer.as_ref().map(|t| t.id), Some(BACK));
        let leave = MSG {
            message: WM_MOUSELEAVE,
            ..over
        };
        f.filter_pointer(&win, 0, &leave);
        assert!(f.hint.timer.is_none());
        let Some(Target::Name(_, text)) = f.name_target(&win, BACK, None, pt) else {
            panic!("no hint");
        };
        assert!(text.ends_with("\nThere is no earlier place"), "{text}");
        // A screen reader gets the same reason until the button works again.
        assert_eq!(spoken(&win, BACK)?, "There is no earlier place");
        assert_eq!(spoken(&win, REFRESH)?, "");
        win.enable(BACK, true);
        f.describe_off(&win);
        assert_eq!(spoken(&win, BACK)?, "");
        win.enable(BACK, false);
        win.test_language(new_win::start::settings::Language::Ukrainian);
        f.describe_off(&win);
        assert_eq!(spoken(&win, BACK)?, "Попереднього місця немає");
        win.test_language(new_win::start::settings::Language::English);
        // The reason goes away when the folder is there.
        use operations::{CREATE, PASTE};
        f.pane_mut().loaded = false;
        f.layout(&win);
        assert_eq!(spoken(&win, PASTE)?, "The folder is still opening");
        f.pane_mut().loaded = true;
        f.layout(&win);
        assert_eq!(
            (spoken(&win, PASTE)?, spoken(&win, CREATE)?),
            Default::default()
        );
        // One that works has only its name.
        assert!(win.tab_stop(REFRESH));
        let Some(Target::Name(_, text)) = f.name_target(&win, REFRESH, None, pt) else {
            panic!("no hint");
        };
        assert!(!text.contains('\n'));
        Ok(())
    }

    #[test]
    fn a_name_stays_on_the_display_and_never_covers_its_button() {
        let work = RECT {
            left: 0,
            top: 0,
            right: 1000,
            bottom: 600,
        };
        for (x, y) in [(0, 0), (980, 10), (500, 570)] {
            let button = RECT {
                left: x,
                top: y,
                right: x + 30,
                bottom: y + 30,
            };
            let r = below(button, work, (200, 28), 6).unwrap();
            assert!(r.left >= 0 && r.right <= 1000 && r.top >= 0 && r.bottom <= 600);
            assert!(r.top >= button.bottom || r.bottom <= button.top);
        }
    }

    fn mouse(win: &Window, message: u32, pt: POINT) -> MSG {
        MSG {
            hwnd: win.child(LIST),
            message,
            pt,
            ..Default::default()
        }
    }

    #[test]
    fn button_bits_cancel_the_pending_hint_even_at_the_same_point() -> Result<()> {
        use windows::Win32::System::SystemServices::{MK_CONTROL, MK_SHIFT};
        let (win, mut f) = sample(false)?;
        let pt = POINT { x: 35, y: 80 };
        for button in [MK_LBUTTON, MK_MBUTTON, MK_RBUTTON, MK_XBUTTON1, MK_XBUTTON2] {
            f.filter_pointer(&win, LIST, &mouse(&win, WM_MOUSELEAVE, pt));
            let mut movement = mouse(&win, WM_MOUSEMOVE, pt);
            movement.wParam.0 = (MK_SHIFT | MK_CONTROL).0 as usize;
            f.filter_pointer(&win, LIST, &movement);
            assert!(f.hint.timer.is_some());
            movement.wParam.0 |= button.0 as usize;
            f.filter_pointer(&win, LIST, &movement);
            assert!(
                f.hint.timer.is_none(),
                "drag flag {button:?} kept the timer"
            );
            movement.pt.x += 10;
            f.filter_pointer(&win, LIST, &movement);
            assert!(
                f.hint.timer.is_none(),
                "drag flag {button:?} restarted the timer"
            );
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires a visible native list with keyboard focus"]
    fn live_keyboard_hint_does_not_follow_an_unfocused_selection() -> Result<()> {
        let (win, mut f) = sample(false)?;
        unsafe {
            let _ = ShowWindow(win.handle, SW_SHOWNOACTIVATE);
        }
        win.focus(LIST);
        assert_eq!(win.focused(), LIST);
        f.hint.key(&win, VK_DOWN);
        f.event(&win, Event::Focus(LIST))?;
        assert!(f.hint.timer.is_some());

        // Ctrl+Up leaves Hero selected but moves the keyboard focus to Dial.
        f.hint.key(&win, VK_UP);
        f.pane_mut().selection.focus = Some(0);
        f.pane().render_selection(&win, LIST, true);
        f.event(&win, Event::Selection(LIST))?;
        assert_eq!(f.pane().selection.focus, Some(0));
        assert_eq!(win.selection(LIST), Some(1));
        assert!(f.hint.timer.is_none());

        f.pane_mut().selection.focus = Some(1);
        f.pane().render_selection(&win, LIST, true);
        f.event(&win, Event::Selection(LIST))?;
        assert!(f.hint.timer.is_some());
        Ok(())
    }

    #[test]
    fn stationary_delay_resets_on_motion_and_cancels_on_input() -> Result<()> {
        let (win, mut f) = sample(false)?;
        let pt = POINT { x: 17, y: 80 };
        let movement = mouse(&win, WM_MOUSEMOVE, pt);
        let before = Instant::now();
        f.filter_pointer(&win, LIST, &movement);
        let due = f.hint.timer.as_ref().unwrap().due;
        assert!(due >= before + Duration::from_millis(500));
        f.filter_pointer(&win, LIST, &movement);
        f.tick_hint(&win, before, pt);
        assert_eq!(f.hint.timer.as_ref().unwrap().due, due);
        let next = POINT { x: 18, ..pt };
        f.filter_pointer(&win, LIST, &mouse(&win, WM_MOUSEMOVE, next));
        assert_eq!(f.hint.timer.as_ref().unwrap().cursor, Some(next));
        for message in [
            WM_MOUSELEAVE,
            WM_RBUTTONDOWN,
            WM_LBUTTONDOWN,
            WM_MBUTTONDOWN,
        ] {
            f.filter_pointer(&win, LIST, &movement);
            assert!(f.hint.timer.is_some());
            f.filter_pointer(&win, LIST, &mouse(&win, message, next));
            assert!(f.hint.timer.is_none());
        }
        for event in [
            Event::Layout,
            Event::Dismiss(win.handle),
            Event::CaptureLost,
            Event::Column(LIST, 0),
        ] {
            f.filter_pointer(&win, LIST, &movement);
            f.event(&win, event)?;
            assert!(f.hint.timer.is_none());
            f.filter_pointer(&win, LIST, &mouse(&win, WM_MOUSELEAVE, pt));
        }
        Ok(())
    }

    #[test]
    fn size_reply_during_hover_keeps_the_original_deadline() -> Result<()> {
        let (win, mut f) = sample(true)?;
        let pt = POINT { x: 24, y: 80 };
        f.filter_pointer(&win, LIST, &mouse(&win, WM_MOUSEMOVE, pt));
        let due = f.hint.timer.as_ref().unwrap().due;
        let token = Token::default();
        f.pane().begin_size();
        f.scan = Some(token.clone());
        f.jobs
            .out
            .send(Reply::Size(token, Ok(local::Size::default())))
            .unwrap();
        f.event(&win, Event::Ready)?;
        assert!(f.scan.is_none());
        assert_eq!(f.pane().view.value(1, 2), "0 B");
        assert_eq!(f.hint.timer.as_ref().map(|timer| timer.due), Some(due));
        f.jobs
            .out
            .send(Reply::Open(std::sync::Weak::new(), Ok(())))
            .unwrap();
        f.event(&win, Event::Ready)?;
        assert!(f.hint.timer.is_none());
        Ok(())
    }

    #[test]
    #[ignore = "requires a visible but inactive native list"]
    fn live_passive_hint_neither_steals_focus_nor_appears_on_background_hover() -> Result<()> {
        let (win, mut f) = sample(false)?;
        unsafe {
            let _ = ShowWindow(win.handle, SW_SHOWNOACTIVATE);
            let _ = UpdateWindow(win.handle);
        }
        let foreground = unsafe { GetForegroundWindow() };
        let focus = unsafe { GetFocus() };
        assert_ne!(foreground, win.handle);
        let mut pt = win.row_anchor(LIST, Some(0)).unwrap();
        pt.y -= win.px(5);
        assert_eq!(win.row_at(LIST, pt), Some(0));
        assert_eq!(unsafe { WindowFromPoint(pt) }, win.child(LIST));
        f.filter_pointer(&win, LIST, &mouse(&win, WM_MOUSEMOVE, pt));
        let due = f.hint.timer.as_ref().unwrap().due;
        {
            // A pressed button would suppress the hint even on the foreground window.
            let _keys = crate::test_input::Keys::plain()?;
            assert!(!buttons_down());
            f.tick_hint(&win, due, pt);
        }
        assert!(f.hint.timer.is_none() && f.hint.layer.is_none());

        // Exercise the layer itself independently of foreground activation.
        let text = description(&win, &f.pane().view, 0).unwrap();
        for message in [WM_MOUSELEAVE, WM_LBUTTONDOWN, WM_RBUTTONDOWN] {
            let target = Target::Row(pt, text.clone(), Beside::Sign(0xdfdfdf));
            let layer = show(&win, &target).expect("passive row hint");
            let handle = layer.hwnd;
            assert!(unsafe { IsWindowVisible(handle) }.as_bool());
            assert_eq!(unsafe { GetFocus() }, focus);
            assert_eq!(unsafe { GetForegroundWindow() }, foreground);
            assert_eq!(unsafe { WindowFromPoint(pt) }, win.child(LIST));
            f.hint.layer = Some(layer);
            f.hint.schedule(&win, LIST, Some(pt), LIFETIME);
            f.filter_pointer(&win, LIST, &mouse(&win, message, pt));
            assert!(f.hint.timer.is_none() && f.hint.layer.is_none());
            assert!(!unsafe { IsWindow(Some(handle)) }.as_bool());
            assert_eq!(win.selection(LIST), Some(1));
        }
        Ok(())
    }

    #[test]
    #[ignore = "shows a local Files window and passive row hint"]
    fn live_row_hint() -> Result<()> {
        let (win, mut f) = sample(false)?;
        unsafe {
            let _ = ShowWindow(win.handle, SW_SHOW);
            let _ = SetForegroundWindow(win.handle);
            let _ = UpdateWindow(win.handle);
        }
        win.focus(LIST);
        let mut pt = win.row_anchor(LIST, Some(0)).unwrap();
        pt.y -= win.px(5);
        assert_eq!(win.row_at(LIST, pt), Some(0));
        assert_eq!(
            unsafe { GetForegroundWindow() },
            win.handle,
            "the hint requires a foreground Files window on the input desktop"
        );
        assert_eq!(
            unsafe { WindowFromPoint(pt) },
            win.child(LIST),
            "the pointer must reach the test list"
        );
        let focus = unsafe { GetFocus() };
        let top = controls::first_row(win.child(LIST));
        for message in [
            WM_RBUTTONDOWN,
            WM_LBUTTONDOWN,
            WM_MOUSELEAVE,
            WM_KEYDOWN,
            WM_TIMER,
        ] {
            f.filter_pointer(&win, LIST, &mouse(&win, WM_MOUSELEAVE, pt));
            f.filter_pointer(&win, LIST, &mouse(&win, WM_MOUSEMOVE, pt));
            let due = f.hint.timer.as_ref().unwrap().due;
            f.tick_hint(&win, due, pt);
            let handle = f.hint.layer.as_ref().expect("visible hint").hwnd;
            assert!(unsafe { IsWindowVisible(handle) }.as_bool());
            assert_eq!(unsafe { GetFocus() }, focus);
            assert_eq!(unsafe { WindowFromPoint(pt) }, win.child(LIST));
            assert_eq!(win.selection(LIST), Some(1));
            let mut buf = [0; 512];
            let n = unsafe { GetWindowTextW(handle, &mut buf) } as usize;
            assert!(String::from_utf16_lossy(&buf[..n]).contains("Orbit_Dial.png"));
            match message {
                WM_KEYDOWN => assert!(f.key(&win, VK_ESCAPE, LIST)),
                WM_TIMER => f.tick_hint(&win, f.hint.timer.as_ref().unwrap().due, pt),
                _ => assert!(!f.filter_pointer(&win, LIST, &mouse(&win, message, pt))),
            }
            assert!(f.hint.layer.is_none());
            assert!(!unsafe { IsWindow(Some(handle)) }.as_bool());
        }
        f.hint.key(&win, VK_DOWN);
        f.event(&win, Event::Focus(LIST))?;
        f.tick_hint(&win, f.hint.timer.as_ref().unwrap().due, pt);
        assert!(f.hint.layer.is_some());
        assert_eq!(controls::first_row(win.child(LIST)), top);
        assert_eq!(win.selection(LIST), Some(1));
        assert!(f.key(&win, VK_ESCAPE, LIST));
        Ok(())
    }
}
