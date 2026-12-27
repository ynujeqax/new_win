//! What the windows with controls of their own share: the frame over the
//! darkened owner, the footer, the close button, texts and check boxes.
use super::*;
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};

pub(super) const CLOSE: i32 = 107;
pub(super) const FIELD_COLOR: u32 = 0x0f0f0f;
const FIELD_EDGE: u32 = 0xffffff24;
pub(super) fn accent() -> u32 {
    theme::accented(theme::LAVENDER)
}
/// Something is wrong with what was entered.
pub(super) const FAULT: u32 = 0xff96a0;
pub(super) const GOOD: u32 = 0x6be1bd;
pub(super) const SOFT: u32 = 0xdfdfdf;
pub(super) const MUTED: u32 = 0xc0c0c0;

type Procedure = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;

pub(super) unsafe fn text_of(hwnd: HWND) -> String {
    unsafe {
        let mut data = vec![0; GetWindowTextLengthW(hwnd).max(0) as usize + 1];
        let n = GetWindowTextW(hwnd, &mut data).max(0) as usize;
        String::from_utf16_lossy(&data[..n])
    }
}

/// The end of a long path says the most.
pub(super) fn show_end(field: HWND) {
    unsafe {
        let end = GetWindowTextLengthW(field).max(0) as usize;
        SendMessageW(
            field,
            EM_SETSEL,
            Some(WPARAM(end)),
            Some(LPARAM(end as isize)),
        );
        SendMessageW(field, EM_SCROLLCARET, None, None);
    }
}

/// Where a control begins in its window. The gradient goes on behind it.
pub(super) fn top_of(hwnd: HWND) -> i32 {
    let mut at = POINT::default();
    unsafe {
        let _ = ClientToScreen(hwnd, &mut at);
        if let Ok(parent) = GetParent(hwnd) {
            let _ = ScreenToClient(parent, &mut at);
        }
    }
    at.y
}

/// The focus is shown only to those who use the keyboard.
pub(super) fn marked(hwnd: HWND) -> bool {
    unsafe {
        let state = SendMessageW(hwnd, WM_QUERYUISTATE, None, None).0 as u32;
        GetFocus() == hwnd && state & UISF_HIDEFOCUS == 0
    }
}

/// The row of a list that the keyboard is on. Windows tells that apart from
/// the row itself, and not at all for a picture of the list.
pub(super) fn current(item: &DRAWITEMSTRUCT) -> bool {
    let list = item.hwndItem;
    let row = unsafe { SendMessageW(list, LB_GETCURSEL, None, None).0 };
    marked(list) && row == item.itemID as isize
}

unsafe fn list_text(list: HWND, item: usize) -> String {
    unsafe {
        let n = SendMessageW(list, CB_GETLBTEXTLEN, Some(WPARAM(item)), None).0;
        let Ok(n) = usize::try_from(n) else {
            return String::new();
        };
        let mut text = vec![0u16; n + 1];
        let to = LPARAM(text.as_mut_ptr() as isize);
        SendMessageW(list, CB_GETLBTEXT, Some(WPARAM(item)), Some(to));
        String::from_utf16_lossy(&text[..n])
    }
}

/// The number of the chosen item.
pub(super) fn picked(list: HWND) -> usize {
    let picked = unsafe { SendMessageW(list, CB_GETCURSEL, None, None) };
    usize::try_from(picked.0).unwrap_or(0)
}

/// Draws a closed list like the other fields. All the rest is of Windows.
unsafe extern "system" fn closed(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    look: usize,
) -> LRESULT {
    unsafe {
        match msg {
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT | WM_PRINTCLIENT => {
                // The window is destroyed before the state it was made with.
                let look = &*(look as *const Dialog);
                let mut ps = PAINTSTRUCT::default();
                let dc = if msg == WM_PAINT {
                    BeginPaint(hwnd, &mut ps)
                } else {
                    HDC(w.0 as *mut _)
                };
                let mut r = RECT::default();
                let _ = GetClientRect(hwnd, &mut r);
                buffered(dc, (r.right, r.bottom), |dc| {
                    let px = |v| look.px(v);
                    look.background(dc, top_of(hwnd), (r.right, r.bottom));
                    let t = &look.theme;
                    look.frame_of(dc, r, (GetFocus() == hwnd).then_some(accent()));
                    let text = list_text(hwnd, picked(hwnd));
                    let inner = RECT {
                        left: px(13),
                        right: r.right - px(30),
                        ..r
                    };
                    let line = DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
                    ink::text(dc, inner, &text, t.body, t.text, line);
                    let mark = RECT {
                        left: r.right - px(34),
                        right: r.right - px(4),
                        ..r
                    };
                    let font = (t.small_symbol, px(15));
                    ink::mark(dc, mark, "\u{e70d}", font, theme::rgb(MUTED), DT_CENTER);
                });
                if msg == WM_PAINT {
                    let _ = EndPaint(hwnd, &ps);
                }
                return LRESULT(0);
            }
            WM_SETFOCUS | WM_KILLFOCUS | CB_SETCURSEL | WM_KEYDOWN | WM_MOUSEWHEEL => {
                // Windows draws some of these changes at once by itself.
                let result = DefSubclassProc(hwnd, msg, w, l);
                let _ = InvalidateRect(Some(hwnd), None, false);
                return result;
            }
            _ => {}
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}

/// Windows moves the rows on screen and paints the new ones after that. Here
/// they change together, with the bar beside them.
pub(super) unsafe fn steady(list: HWND, change: impl FnOnce() -> LRESULT) -> LRESULT {
    let ask = |msg| unsafe { SendMessageW(list, msg, None, None).0 };
    let place = || (ask(LB_GETTOPINDEX), ask(LB_GETCURSEL));
    let before = place();
    unsafe {
        SendMessageW(list, WM_SETREDRAW, Some(WPARAM(0)), None);
        let result = change();
        SendMessageW(list, WM_SETREDRAW, Some(WPARAM(1)), None);
        if let Ok(parent) = GetParent(list)
            && place() != before
        {
            crate::surface::whole::refresh(parent);
        }
        result
    }
}

unsafe extern "system" fn rows(
    list: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    unsafe {
        let pass = || DefSubclassProc(list, msg, w, l);
        match msg {
            // The rows cover all of it.
            WM_ERASEBKGND => LRESULT(1),
            WM_MOUSEWHEEL | WM_KEYDOWN | WM_VSCROLL | WM_TIMER | WM_LBUTTONDOWN => {
                steady(list, pass)
            }
            WM_MOUSEMOVE if GetCapture() == list => steady(list, pass),
            WM_SETFOCUS | WM_KILLFOCUS | WM_UPDATEUISTATE => {
                let result = pass();
                let _ = InvalidateRect(Some(list), None, false);
                result
            }
            _ => pass(),
        }
    }
}

/// A hidden window until `run`. Drop it before the state it was made with.
pub(super) struct Panel {
    window: Owned,
    shade: Option<Shade>,
    owner: HWND,
    /// Without the scale of the display.
    size: (i32, i32),
    dpi: u32,
    font: HFONT,
    contrast: bool,
    corner: i32,
    halo: (Depth, COLORREF),
}

impl Drop for Panel {
    fn drop(&mut self) {
        // A repaint must not find the state after it is gone.
        unsafe { SetWindowLongPtrW(self.window.0, GWLP_USERDATA, 0) };
    }
}

impl Panel {
    /// The window procedure finds `state` in GWLP_USERDATA.
    pub(super) unsafe fn new<T>(
        owner: HWND,
        class: PCWSTR,
        procedure: Procedure,
        size: (i32, i32),
        look: &Dialog,
        state: &T,
    ) -> Result<Self> {
        unsafe {
            let (width, height) = (look.px(size.0), look.height.get());
            let mut around = RECT::default();
            GetWindowRect(owner, &mut around)?;
            // The bar is lower than any dialog. Then the display is the place.
            let covers =
                around.right - around.left >= width && around.bottom - around.top >= height;
            if !covers {
                let mut monitor = MONITORINFO {
                    cbSize: size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                let display = MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST);
                GetMonitorInfoW(display, &mut monitor).ok()?;
                around = new_win::native::tasks::above_bars(monitor.rcWork);
            }
            let instance = HINSTANCE(GetModuleHandleW(None)?.0);
            let spec = WNDCLASSW {
                hInstance: instance,
                lpszClassName: class,
                lpfnWndProc: Some(procedure),
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                ..Default::default()
            };
            if RegisterClassW(&spec) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err(Error::from_thread());
            }
            let above =
                WINDOW_EX_STYLE(GetWindowLongPtrW(owner, GWL_EXSTYLE) as u32) & WS_EX_TOPMOST;
            let shade = match covers {
                true => shade(owner, around, above).ok(),
                false => None,
            };
            let border = if look.theme.contrast {
                WS_BORDER
            } else {
                WINDOW_STYLE(0)
            };
            let window = Owned(CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_CONTROLPARENT | above,
                class,
                &HSTRING::from(look.title.as_str()),
                WS_POPUP | WS_CLIPCHILDREN | border,
                (around.left + around.right - width) / 2,
                (around.top + around.bottom - height) / 2,
                width,
                height,
                Some(owner),
                None,
                Some(instance),
                None,
            )?);
            SetWindowLongPtrW(window.0, GWLP_USERDATA, state as *const T as isize);
            Ok(Self {
                window,
                shade,
                owner,
                size,
                dpi: look.dpi,
                font: look.theme.body,
                contrast: look.theme.contrast,
                corner: look.px(look.corner),
                halo: (look.depth, look.tone.rim()),
            })
        }
    }

    pub(super) fn handle(&self) -> HWND {
        self.window.0
    }

    /// High contrast leaves the drawing of a control to Windows.
    pub(super) fn drawn(&self, style: i32) -> u32 {
        if self.contrast { 0 } else { style as u32 }
    }

    pub(super) unsafe fn child(
        &self,
        class: PCWSTR,
        text: &str,
        style: u32,
        id: i32,
        r: [i32; 4],
    ) -> Result<HWND> {
        let r = r.map(|v| pixels(v, self.dpi));
        unsafe {
            let made = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                &HSTRING::from(text),
                WS_CHILD | WS_VISIBLE | WINDOW_STYLE(style),
                r[0],
                r[1],
                r[2],
                r[3],
                Some(self.window.0),
                Some(HMENU(id as isize as *mut _)),
                None,
                None,
            )?;
            let font = WPARAM(self.font.0 as usize);
            SendMessageW(made, WM_SETFONT, Some(font), None);
            if class.as_wide() == w!("EDIT").as_wide() {
                crate::surface::field::take_whole(made);
            }
            Ok(made)
        }
    }

    /// A field with a list to choose from. The first item is chosen.
    pub(super) unsafe fn list(
        &self,
        look: &Dialog,
        id: i32,
        [x, y, w]: [i32; 3],
        items: &[&str],
    ) -> Result<HWND> {
        let style = CBS_DROPDOWNLIST as u32
            | CBS_HASSTRINGS as u32
            | self.drawn(CBS_OWNERDRAWFIXED)
            | WS_TABSTOP.0
            | WS_VSCROLL.0;
        unsafe {
            let list = self.child(w!("COMBOBOX"), "", style, id, [x, y, w, 200])?;
            for item in items {
                let item = HSTRING::from(*item);
                let item = LPARAM(item.as_ptr() as isize);
                SendMessageW(list, CB_ADDSTRING, None, Some(item));
            }
            SendMessageW(list, CB_SETCURSEL, Some(WPARAM(0)), None);
            if !self.contrast {
                // The frame of Windows adds 6 px to the closed list at any scale.
                let closed_row = LPARAM((look.px(36) - 6) as isize);
                let row = LPARAM(look.px(30) as isize);
                SendMessageW(
                    list,
                    CB_SETITEMHEIGHT,
                    Some(WPARAM(usize::MAX)),
                    Some(closed_row),
                );
                SendMessageW(list, CB_SETITEMHEIGHT, Some(WPARAM(0)), Some(row));
                let look = look as *const Dialog as usize;
                let _ = SetWindowSubclass(list, Some(closed), 1, look);
            }
            Ok(list)
        }
    }

    /// A list with rows drawn by the dialog. Its native bar lies past the part
    /// that shows, `Dialog::bar` stands for it.
    pub(super) unsafe fn rows(
        &self,
        look: &Dialog,
        id: i32,
        at: [i32; 4],
        (row, more): (i32, bool),
    ) -> Result<HWND> {
        let style = self.drawn(LBS_OWNERDRAWFIXED)
            | (LBS_HASSTRINGS | LBS_NOINTEGRALHEIGHT) as u32
            | WS_TABSTOP.0
            | WS_VSCROLL.0;
        unsafe {
            let list = self.child(w!("LISTBOX"), "", style, id, at)?;
            if self.contrast {
                return Ok(list);
            }
            let row = LPARAM(look.px(row) as isize);
            SendMessageW(list, LB_SETITEMHEIGHT, Some(WPARAM(0)), Some(row));
            let _ = SetWindowSubclass(list, Some(rows), 1, 0);
            if more {
                look.list.set(list);
                let (wide, high) = (look.px(at[2]), look.px(at[3]));
                // Windows owns the region after that.
                SetWindowRgn(list, Some(CreateRectRgn(0, 0, wide, high)), false);
                let bar = windows::Win32::UI::HiDpi::GetSystemMetricsForDpi(
                    SM_CXVSCROLL,
                    theme::dpi(list),
                );
                let flags = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOREDRAW;
                SetWindowPos(list, None, 0, 0, wide + bar, high, flags)?;
            }
            Ok(list)
        }
    }

    /// Cancel, the main button, which starts disabled, and the cross.
    pub(super) unsafe fn footer(
        &self,
        look: &Dialog,
        [cancel, main, close]: [&str; 3],
    ) -> Result<Vec<HWND>> {
        let left = look.answer_width(cancel, "");
        let right = look.answer_width(main, look.sign);
        let (width, y) = (self.size.0, self.size.1 - ANSWERS);
        let button = self.drawn(BS_OWNERDRAW) | WS_TABSTOP.0;
        let kind = w!("BUTTON");
        unsafe {
            let at = [width - SIDE - right - 9 - left, y, left, 34];
            let cancel = self.child(kind, cancel, button, IDCANCEL.0, at)?;
            let at = [width - SIDE - right, y, right, 34];
            let main = self.child(kind, main, button, IDOK.0, at)?;
            let _ = EnableWindow(main, false);
            let mut made = vec![cancel, main];
            if !self.contrast {
                made.push(self.child(kind, close, button, CLOSE, [width - 43, 18, 30, 30])?);
            }
            Ok(made)
        }
    }

    /// Show the window right above its owner and leave the focus where it is.
    pub(super) unsafe fn float(&self) {
        unsafe {
            let hwnd = self.window.0;
            let size = (pixels(self.size.0, self.dpi), pixels(self.size.1, self.dpi));
            crate::surface::halo::edged(hwnd, size, self.corner, self.halo);
            // Another program may lie over a part of the owner. The windows of
            // the owner itself are between them.
            let mut above = GetWindow(self.owner, GW_HWNDPREV);
            while let Ok(own) = above
                && GetWindow(own, GW_OWNER) == Ok(self.owner)
            {
                above = GetWindow(own, GW_HWNDPREV);
            }
            let above = above.unwrap_or(HWND_TOP);
            let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW;
            let shade = self.shade.as_ref();
            for part in shade.map(|s| s.window).into_iter().chain([self.window.0]) {
                crate::surface::halo::reveal(part, || {
                    let _ = SetWindowPos(part, Some(above), 0, 0, 0, 0, flags);
                });
            }
            if let Some(shade) = shade {
                shade.outline();
            }
        }
    }

    /// Show the window until `wait` returns. The owner gets the focus back. All
    /// that the window tells is there by now, as its first picture stays for
    /// the whole way of its coming.
    pub(super) unsafe fn run(self, first: HWND, wait: impl FnOnce(HWND)) {
        unsafe {
            let hwnd = self.window.0;
            if !self.contrast {
                let mut r = RECT::default();
                let _ = GetWindowRect(hwnd, &mut r);
                let size = (r.right - r.left, r.bottom - r.top);
                crate::surface::halo::edged(hwnd, size, self.corner, self.halo);
                hide_focus(hwnd);
            }
            let focused = GetFocus();
            let _ = EnableWindow(self.owner, false);
            let disabled = Disabled(self.owner);
            reveal(self.shade.as_ref(), hwnd, first);
            wait(hwnd);
            drop(disabled);
            drop(self);
            if !focused.is_invalid() && IsWindow(Some(focused)).as_bool() {
                let _ = SetFocus(Some(focused));
            }
        }
    }
}

/// The widest dialog.
const WIDEST: i32 = 674;

/// Larger text may not push the buttons of a dialog off the display.
fn fitting(dpi: u32, display: u32, room: (i32, i32), height: i32) -> u32 {
    let most = |room: i32, size: i32| (room.max(0) * 96 / size) as u32;
    dpi.min(most(room.0, WIDEST))
        .min(most(room.1, height))
        .max(display)
}

unsafe fn work_area(hwnd: HWND) -> Option<RECT> {
    let mut monitor = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        let display = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(display, &mut monitor)
            .as_bool()
            .then(|| new_win::native::tasks::above_bars(monitor.rcWork))
    }
}

impl Dialog {
    /// `height` is without the scale of the display, `growth` is how much more
    /// the dialog may take while it is open.
    pub(super) fn titled(owner: HWND, title: &str, mark: Mark, height: i32, growth: i32) -> Self {
        let dpi = unsafe { work_area(owner) }.map_or(theme::dpi(owner), |work| {
            let room = (work.right - work.left, work.bottom - work.top);
            let display = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(owner) }.max(96);
            fitting(theme::dpi(owner), display, room, height + growth)
        });
        Self {
            tone: CALM,
            theme: theme::Theme::new(dpi),
            dpi,
            height: Cell::new(pixels(height, dpi)),
            title: title.to_owned(),
            note: String::new(),
            body: String::new(),
            mark,
            corner: theme::corner::DIALOG,
            depth: Depth::Dialog,
            main: Face::Main,
            sign: "",
            other: Face::Plain,
            content: 0,
            visible: 0,
            offset: Cell::new(0),
            list: Cell::default(),
            hot: Cell::default(),
            tip: tip::Tip::default(),
            focus: Cell::default(),
            answer: Cell::new(None),
        }
    }

    /// Changes the height and moves these controls with the lower edge. What was
    /// pressed stays below the mouse, so the upper edge keeps its place.
    pub(super) unsafe fn grow(&self, hwnd: HWND, by: i32, below: &[i32]) {
        unsafe {
            for &id in below {
                let row = GetDlgItem(Some(hwnd), id).unwrap_or_default();
                let mut at = RECT::default();
                let _ = GetWindowRect(row, &mut at);
                let mut at = POINT {
                    x: at.left,
                    y: at.top + by,
                };
                let _ = ScreenToClient(hwnd, &mut at);
                let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOREDRAW;
                let _ = SetWindowPos(row, None, at.x, at.y, 0, 0, flags);
            }
            let height = self.height.get() + by;
            self.height.set(height);
            let mut r = RECT::default();
            let _ = GetWindowRect(hwnd, &mut r);
            let width = r.right - r.left;
            let mut top = r.top;
            if let Some(work) = work_area(hwnd) {
                top = top.min(work.bottom - height).max(work.top);
            }
            if self.theme.contrast || !IsWindowVisible(hwnd).as_bool() {
                let _ = SetWindowPos(hwnd, None, r.left, top, width, height, SWP_NOZORDER);
                let all = RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_UPDATENOW;
                let _ = RedrawWindow(Some(hwnd), None, None, all);
                return;
            }
            (r.top, r.bottom) = (top, top + height);
            let shape = crate::surface::halo::Shape::all((width, height), self.px(self.corner));
            crate::surface::whole::resize(hwnd, r, &[shape]);
        }
    }

    /// One row of an open list. The closed part is drawn as a whole elsewhere.
    pub(super) unsafe fn list_row(&self, item: &DRAWITEMSTRUCT) {
        if item.itemState.0 & ODS_COMBOBOXEDIT.0 != 0 {
            return;
        }
        let r = item.rcItem;
        let area = RECT {
            left: 0,
            top: 0,
            right: r.right - r.left,
            bottom: r.bottom - r.top,
        };
        let mut old = POINT::default();
        let _ = unsafe { OffsetWindowOrgEx(item.hDC, -r.left, -r.top, Some(&mut old)) };
        buffered(item.hDC, (area.right, area.bottom), |dc| {
            ink::rounded(dc, area, 0, theme::rgb(FIELD_COLOR));
            if item.itemState.0 & ODS_SELECTED.0 != 0 {
                let row = RECT {
                    left: self.px(3),
                    top: self.px(1),
                    right: area.right - self.px(3),
                    bottom: area.bottom - self.px(1),
                };
                let place = theme::rgba(theme::accented_part(theme::shade::PLACE));
                ink::rounded(dc, row, self.px(theme::corner::CELL), place);
            }
            let text = unsafe { list_text(item.hwndItem, item.itemID as usize) };
            let inner = RECT {
                left: self.px(12),
                ..area
            };
            let t = &self.theme;
            let line = DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
            ink::text(dc, inner, &text, t.body, t.text, line);
        });
        let _ = unsafe { SetWindowOrgEx(item.hDC, old.x, old.y, None) };
    }

    /// The thin bar at the right edge, beside `shown` of `count` rows.
    pub(super) fn bar(&self, dc: HDC, w: i32, (top, high): (i32, i32), rows: [i32; 3]) {
        let [first, shown, count] = rows;
        if count <= shown {
            return;
        }
        let bar = RECT {
            left: w - self.px(10),
            top: top + high * first / count,
            right: w - self.px(7),
            bottom: top + high * (first + shown) / count,
        };
        ink::rounded(dc, bar, self.px(3), theme::rgba(theme::shade::THUMB));
    }

    /// The same for a list made with more rows than it shows.
    pub(super) fn list_bar(&self, dc: HDC, w: i32) {
        if let Some((_, r, rows)) = self.long_list() {
            self.bar(dc, w, (r.top, r.bottom - r.top), rows);
        }
    }

    /// Its place in the dialog, the first row, how many it shows and has.
    fn long_list(&self) -> Option<(HWND, RECT, [i32; 3])> {
        let list = self.list.get();
        let ask = |msg| unsafe { SendMessageW(list, msg, None, None).0 as i32 };
        let mut r = RECT::default();
        unsafe {
            if list.is_invalid() || GetWindowLongW(list, GWL_STYLE) & WS_VISIBLE.0 as i32 == 0 {
                return None;
            }
            GetClientRect(list, &mut r).ok()?;
        }
        let shown = r.bottom / ask(LB_GETITEMHEIGHT).max(1);
        let top = top_of(list);
        (r.top, r.bottom) = (top, top + r.bottom);
        Some((list, r, [ask(LB_GETTOPINDEX), shown, ask(LB_GETCOUNT)]))
    }

    /// The bar beside a list goes after the mouse that holds it.
    unsafe fn drag(&self, hwnd: HWND, msg: &MSG) -> bool {
        let Some((list, r, [_, shown, count])) = self.long_list() else {
            return false;
        };
        let (x, y) = (
            msg.lParam.0 as i16 as i32,
            (msg.lParam.0 >> 16) as i16 as i32,
        );
        let mut all = RECT::default();
        unsafe {
            let _ = GetClientRect(hwnd, &mut all);
            let held = GetCapture() == hwnd;
            let near = x >= all.right - self.px(14) && (r.top..r.bottom).contains(&y);
            match msg.message {
                WM_LBUTTONDOWN if near => {
                    SetCapture(hwnd);
                }
                WM_MOUSEMOVE if held => {}
                WM_LBUTTONUP if held => {
                    let _ = ReleaseCapture();
                    return true;
                }
                _ => return false,
            }
            // The middle of the bar comes under the mouse.
            let first = (y - r.top) * count / (r.bottom - r.top).max(1) - shown / 2;
            let first = WPARAM(first.clamp(0, (count - shown).max(0)) as usize);
            steady(list, || {
                SendMessageW(list, LB_SETTOPINDEX, Some(first), None)
            });
        }
        true
    }

    /// Wait for the answer. `key` tells whether it has used up a key.
    pub(super) unsafe fn listen(&self, hwnd: HWND, buttons: &[HWND], key: impl Fn(&MSG) -> bool) {
        let mut msg = MSG::default();
        while self.answer.get().is_none() {
            unsafe {
                match GetMessageW(&mut msg, None, 0, 0).0 {
                    0 => {
                        PostQuitMessage(msg.wParam.0 as i32);
                        break;
                    }
                    -1 => break,
                    _ => {}
                }
                let ours = msg.hwnd == hwnd || IsChild(hwnd, msg.hwnd).as_bool();
                self.show_focus(hwnd, &msg);
                if ours && self.tipped(hwnd, &msg) {
                    continue;
                }
                if ours && msg.message == WM_KEYDOWN && key(&msg) {
                    continue;
                }
                if msg.hwnd == hwnd && self.drag(hwnd, &msg) {
                    continue;
                }
                if ours && matches!(msg.message, WM_MOUSEMOVE | WM_MOUSELEAVE) {
                    self.hover(hwnd, buttons, &msg);
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
                let focus = GetFocus();
                if IsChild(hwnd, focus).as_bool() {
                    self.focus.set(focus);
                }
            }
        }
        unsafe { self.untip(hwnd) };
    }

    /// One line of an owner-drawn text.
    pub(super) unsafe fn line(
        &self,
        dc: HDC,
        item: &DRAWITEMSTRUCT,
        font: HFONT,
        color: u32,
        align: DRAW_TEXT_FORMAT,
    ) {
        let area = item.rcItem;
        self.background(dc, top_of(item.hwndItem), (area.right, area.bottom));
        let text = unsafe { text_of(item.hwndItem) };
        let line = DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
        ink::text(dc, area, &text, font, theme::rgb(color), line | align);
    }

    /// The frame of a text field. The field itself is a control inside. The
    /// ring has the colour of the focus or of a fault.
    pub(super) fn field(&self, dc: HDC, [x, y, w]: [i32; 3], ring: Option<u32>) {
        let field = RECT {
            left: self.px(x),
            top: self.px(y),
            right: self.px(x + w),
            bottom: self.px(y + 36),
        };
        self.frame_of(dc, field, ring);
    }

    fn frame_of(&self, dc: HDC, field: RECT, ring: Option<u32>) {
        let corner = self.px(theme::corner::BUTTON);
        let fill = theme::rgb(FIELD_COLOR);
        match ring {
            None => ink::framed(dc, field, corner, fill, theme::rgba(FIELD_EDGE)),
            // One and a half pixels wide.
            Some(color) => {
                ink::rounded(dc, field, corner, fill);
                let wide = self.px(3);
                let half = theme::rgba(color << 8 | 0x80);
                ink::ring(dc, field, corner, (wide + 1) / 2, half);
                ink::ring(dc, field, corner, wide / 2, theme::rgb(color));
            }
        }
    }

    /// A button inside a field shows only a mark.
    pub(super) fn inset(&self, dc: HDC, item: &DRAWITEMSTRUCT, mark: &str) {
        ink::rounded(dc, item.rcItem, 0, theme::rgb(FIELD_COLOR));
        self.mark(dc, item, (mark, 15));
    }

    /// The name of the button is for screen readers, people see the mark.
    pub(super) fn close(&self, dc: HDC, item: &DRAWITEMSTRUCT) {
        let area = item.rcItem;
        self.background(dc, top_of(item.hwndItem), (area.right, area.bottom));
        self.mark(dc, item, ("\u{e8bb}", 16));
    }

    fn mark(&self, dc: HDC, item: &DRAWITEMSTRUCT, (mark, side): (&str, i32)) {
        let (area, corner) = (item.rcItem, self.px(theme::corner::ROW));
        let hot = self.hot.get() == item.hwndItem;
        let over = match item.itemState.0 & ODS_SELECTED.0 != 0 {
            true => theme::shade::PRESSED,
            false => theme::shade::HOVER,
        };
        if hot || over == theme::shade::PRESSED {
            ink::rounded(dc, area, corner, theme::rgba(over));
        }
        if focused(item) {
            ink::ring(dc, area, corner, self.px(2), theme::rgb(accent()));
        }
        let font = (self.theme.symbol, self.px(side));
        ink::mark(dc, area, mark, font, theme::rgb(MUTED), DT_CENTER);
    }
    /// A switch with its right edge and its middle at the point.
    pub(super) fn toggle(&self, dc: HDC, (right, middle): (i32, i32), on: bool, off: bool) {
        let px = |v| self.px(v);
        let track = RECT {
            left: right - px(32),
            top: middle - px(9),
            right,
            bottom: middle + px(9),
        };
        let (fill, border, knob) = match (off, on) {
            (true, _) => (0xffffff07, 0xffffff0c, 0x898989),
            (_, true) => (accent() << 8 | 0xff, accent() << 8 | 0xff, 0x222222),
            _ => (0xffffff15, 0xffffff45, 0xaeaeae),
        };
        ink::framed(dc, track, px(18), theme::rgba(fill), theme::rgba(border));
        let left = if on {
            track.right - px(15)
        } else {
            track.left + px(3)
        };
        let dot = RECT {
            left,
            top: track.top + px(3),
            right: left + px(12),
            bottom: track.bottom - px(3),
        };
        ink::rounded(dc, dot, px(12), theme::rgb(knob));
    }

    /// A real check box keeps its role and state for screen readers.
    pub(super) unsafe fn check(&self, draw: &NMCUSTOMDRAW, strong: bool) {
        let hwnd = draw.hdr.hwndFrom;
        let (w, h) = (draw.rc.right, draw.rc.bottom);
        let state = unsafe { SendMessageW(hwnd, BM_GETCHECK, None, None) };
        let label = unsafe { text_of(hwnd) };
        let (px, t) = (|v| self.px(v), &self.theme);
        buffered(draw.hdc, (w, h), |dc| {
            self.background(dc, top_of(hwnd), (w, h));
            let size = px(14);
            let square = RECT {
                left: px(2),
                top: (h - size) / 2,
                right: px(2) + size,
                bottom: (h - size) / 2 + size,
            };
            let mark = match state.0 {
                0 => None,
                1 => Some("\u{e73e}"),
                _ => Some("\u{e738}"),
            };
            if let Some(mark) = mark {
                ink::rounded(dc, square, px(8), theme::rgb(accent()));
                let font = (t.small_symbol, px(12));
                ink::mark(dc, square, mark, font, theme::rgb(0x222222), DT_CENTER);
            } else {
                ink::ring(dc, square, px(8), px(1), theme::rgba(0xffffff60));
            }
            let text = RECT {
                left: px(28),
                top: 0,
                right: w,
                bottom: h,
            };
            let (font, color) = match strong {
                true => (t.strong, t.text),
                false => (t.body, theme::rgb(SOFT)),
            };
            let line = DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
            ink::text(dc, text, &label, font, color, line);
            if marked(hwnd) {
                let wide = ink::measure(font, &label).map_or(0, |(w, _)| w);
                let ring = RECT {
                    left: 0,
                    right: (text.left + wide + px(8)).min(w),
                    ..text
                };
                ink::ring(dc, ring, px(10), px(2), theme::rgb(accent()));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn larger_text_keeps_the_buttons_of_a_dialog_on_the_display() {
        let large = |room, height| fitting(216, 96, room, height);
        assert_eq!(large((2560, 1440), 437), 216);
        let dpi = large((1920, 800), 437);
        assert!((144..216).contains(&dpi));
        assert!(pixels(437, dpi) <= 800);
        assert!(pixels(WIDEST, large((1024, 2000), 300)) <= 1024);
        // The scale of the display itself is never reduced.
        assert_eq!(fitting(144, 144, (800, 600), 500), 144);
    }
}
