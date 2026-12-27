//! The folders of a path one after another, and a field for typing in the
//! same place once it has the keyboard.
use super::*;
use std::path::{Path, PathBuf};
use windows::Win32::UI::{
    Input::KeyboardAndMouse::GetFocus,
    Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
};

/// From the edge of a field to its text.
pub(super) const INSET: i32 = 7;
/// Between two folders of a path, and in place of the ones that do not fit.
const STEP: i32 = 24;
const CUT: i32 = 36;
/// From the end of a name to the arrow after it.
const ARROW: i32 = 6;
/// From a name to the end of its ground. The arrow has the rest of the step.
const PAD: i32 = 4;
/// The ground is as high as the buttons in the same field.
const HIGH: i32 = 26;

struct Crumb {
    path: PathBuf,
    name: String,
    left: i32,
    right: i32,
}

/// What the mouse finds in an address. The numbers are those of the folders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    /// The folders that did not fit.
    Cut,
    Name(usize),
    /// The arrow before this folder.
    Arrow(usize),
}

thread_local! {
    /// The part under the mouse, and whether files are dragged over it.
    static LIT: Cell<Option<(isize, Part, bool)>> = const { Cell::new(None) };
}

// Keep the actual EDIT buffer, selection and accessibility value intact.
// If subclass installation fails the plain editable path still works.
pub fn path_edit(hwnd: HWND) {
    unsafe {
        let _ = SetWindowSubclass(hwnd, Some(path_proc), 1, 0);
    }
}

fn own(hwnd: HWND) -> bool {
    let mut data = 0;
    let get = windows::Win32::UI::Shell::GetWindowSubclass;
    unsafe { get(hwnd, Some(path_proc), 1, Some(&mut data)) }.as_bool()
}

unsafe extern "system" fn path_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    unsafe {
        if msg == WM_NCDESTROY {
            let _ = RemoveWindowSubclass(hwnd, Some(path_proc), id);
        }
        if matches!(msg, WM_SETFOCUS | WM_SETTEXT | WM_SIZE | WM_NCDESTROY) {
            light(hwnd, None, false);
        }
        if GetFocus() != hwnd {
            match msg {
                WM_PAINT | WM_PRINTCLIENT => {
                    let text = text(hwnd);
                    if !text.is_empty() && msg == WM_PRINTCLIENT {
                        draw_path(hwnd, HDC(w.0 as *mut _), &text);
                        return LRESULT(0);
                    }
                    if !text.is_empty() {
                        let mut ps = PAINTSTRUCT::default();
                        let dc = BeginPaint(hwnd, &mut ps);
                        draw_path(hwnd, dc, &text);
                        let _ = EndPaint(hwnd, &ps);
                        return LRESULT(0);
                    }
                }
                WM_SETCURSOR if l.0 as u16 == HTCLIENT as u16 => {
                    let mut at = POINT::default();
                    let _ = GetCursorPos(&mut at);
                    let _ = ScreenToClient(hwnd, &mut at);
                    if part_at(hwnd, at.x).is_some()
                        && let Ok(arrow) = LoadCursorW(None, IDC_ARROW)
                    {
                        SetCursor(Some(arrow));
                        return LRESULT(1);
                    }
                }
                WM_LBUTTONDOWN => {
                    if let Some(event) = press(hwnd, i32::from(l.0 as i16)) {
                        emit(event);
                        return LRESULT(0);
                    }
                }
                // The first press has already gone to another folder.
                WM_LBUTTONDBLCLK => return LRESULT(0),
                _ => {}
            }
        }
        let result = DefSubclassProc(hwnd, msg, w, l);
        if matches!(msg, WM_SETFOCUS | WM_KILLFOCUS | WM_SETTEXT | WM_SIZE) {
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
        result
    }
}

fn text(hwnd: HWND) -> String {
    super::super::window::Window::content(hwnd)
}

/// The folders from the drive to the current one that fit in the field, and
/// whether some did not. The last one always stays. None for text that is not
/// a full path or on a phone.
fn crumbs(text: &str, width: i32, t: &Theme, dpi: u32) -> Option<(bool, Vec<Crumb>)> {
    let path = Path::new(text);
    if t.contrast || !path.is_absolute() && !STATE.with_borrow(|s| s.phone) {
        return None;
    }
    let (gap, dots) = (pixels(STEP, dpi), pixels(CUT, dpi));
    let mut room = width;
    let mut found: Vec<Crumb> = Vec::new();
    let mut cut = false;
    let folders = path
        .ancestors()
        .filter(|folder| !folder.as_os_str().is_empty());
    for (n, folder) in folders.enumerate() {
        let name = match folder.file_name() {
            Some(name) => name.to_string_lossy().into_owned(),
            None => root_name(&folder.to_string_lossy()),
        };
        let font = if n == 0 { t.caption } else { t.note };
        let size = crate::ink::measure(font, &name)?.0;
        if n > 0 && size + gap + dots > room {
            cut = true;
            break;
        }
        room -= size + gap;
        found.push(Crumb {
            path: folder.to_owned(),
            name,
            left: 0,
            right: size,
        });
    }
    found.reverse();
    let mut x = if cut { dots } else { 0 };
    for crumb in &mut found {
        (crumb.left, crumb.right) = (x, x + crumb.right);
        x = crumb.right + gap;
    }
    Some((cut, found))
}

/// "Projects (D:)", or only the letter while the name is not known.
fn root_name(root: &str) -> String {
    let short = root.trim_end_matches('\\');
    let letter = match short.as_bytes() {
        [letter, b':'] => letter.to_ascii_uppercase(),
        _ => 0,
    };
    STATE.with_borrow(|s| match s.drives.get(&letter) {
        Some(name) => format!("{name} ({short})"),
        None => short.to_owned(),
    })
}

/// The parts that answer to the mouse, from left to right without gaps. The
/// current folder is not one of them: it opens the field for typing.
fn parts(cut: bool, list: &[Crumb], arrows: bool, dpi: u32) -> Vec<(Part, i32, i32)> {
    let [pad, step, dots] = [PAD, STEP, CUT].map(|v| pixels(v, dpi));
    let mut all = Vec::new();
    if cut && arrows {
        all.push((Part::Cut, -pad, dots - step + pad));
    }
    for (n, crumb) in list.iter().enumerate() {
        if arrows && (n > 0 || cut) {
            let from = crumb.left - step + pad;
            all.push((Part::Arrow(n), from, crumb.left - pad));
        }
        if n + 1 < list.len() {
            all.push((Part::Name(n), crumb.left - pad, crumb.right + pad));
        }
    }
    all
}

/// The part of the address over or under a point, with its folder and its
/// ends in the field.
fn part_at(hwnd: HWND, x: i32) -> Option<(Part, Option<PathBuf>, i32, i32)> {
    // While it is typed in, there are no folders to see.
    if unsafe { GetFocus() } == hwnd {
        return None;
    }
    let mut r = RECT::default();
    unsafe { GetClientRect(hwnd, &mut r).ok()? };
    let text = text(hwnd);
    STATE.with_borrow(|s| {
        let inset = pixels(INSET, s.dpi);
        let (cut, mut list) = crumbs(&text, r.right - 2 * inset, s.theme.as_ref()?, s.dpi)?;
        let (part, from, to) = parts(cut, &list, !s.inside, s.dpi)
            .into_iter()
            .find(|(_, from, to)| (*from..*to).contains(&(x - inset)))?;
        let folder = match part {
            Part::Cut => None,
            Part::Name(n) | Part::Arrow(n) => Some(list.swap_remove(n).path),
        };
        Some((part, folder, from + inset, to + inset))
    })
}

fn press(hwnd: HWND, x: i32) -> Option<Event> {
    let (part, folder, from, to) = part_at(hwnd, x)?;
    if let Part::Name(_) = part {
        return folder.map(Event::Crumb);
    }
    let mut at = ground(hwnd, from, to);
    let corners: &mut [POINT; 2] = unsafe { &mut *(&raw mut at).cast() };
    unsafe { MapWindowPoints(Some(hwnd), None, corners) };
    Some(Event::Beside(folder, at))
}

/// The place of a part in the coordinates of the field. It is higher than the
/// field itself, so the frame around draws its ends.
fn ground(hwnd: HWND, left: i32, right: i32) -> RECT {
    let mut r = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut r) };
    let high = pixels(HIGH, STATE.with_borrow(|s| s.dpi));
    let top = (r.bottom - high) / 2;
    RECT {
        left,
        top,
        right,
        bottom: top + high,
    }
}

/// The lit part of an address, for the field and for the frame around it.
pub(in crate::workspace) fn lit(hwnd: HWND) -> Option<(RECT, u32)> {
    let (_, part, drop) = LIT.get().filter(|lit| lit.0 == hwnd.0 as isize)?;
    let mut r = RECT::default();
    unsafe { GetClientRect(hwnd, &mut r).ok()? };
    let text = text(hwnd);
    let (from, to) = STATE.with_borrow(|s| {
        let inset = pixels(INSET, s.dpi);
        let (cut, list) = crumbs(&text, r.right - 2 * inset, s.theme.as_ref()?, s.dpi)?;
        let all = parts(cut, &list, !s.inside, s.dpi);
        let (_, from, to) = all.into_iter().find(|found| found.0 == part)?;
        Some((from + inset, to + inset))
    })?;
    use crate::theme::shade;
    let fill = if drop { shade::PLACE } else { shade::HOVER };
    Some((ground(hwnd, from, to), fill))
}

fn light(hwnd: HWND, part: Option<Part>, drop: bool) {
    let next = part.map(|part| (hwnd.0 as isize, part, drop));
    let last = LIT.get();
    if last == next || part.is_none() && last.is_some_and(|lit| lit.0 != hwnd.0 as isize) {
        return;
    }
    let old = lit(hwnd);
    LIT.set(next);
    for (mut r, _) in [old, lit(hwnd)].into_iter().flatten() {
        unsafe {
            let _ = InvalidateRect(Some(hwnd), Some(&r), false);
            if let Ok(frame) = GetParent(hwnd) {
                let corners: &mut [POINT; 2] = &mut *(&raw mut r).cast();
                MapWindowPoints(Some(hwnd), Some(frame), corners);
                let _ = InvalidateRect(Some(frame), Some(&r), false);
            }
        }
    }
}

/// The mouse is at this place of a field, or of no field.
pub fn follow(at: Option<(HWND, i32)>) {
    let field = at.filter(|(hwnd, _)| own(*hwnd) && unsafe { GetFocus() } != *hwnd);
    match field {
        Some((hwnd, x)) => light(hwnd, part_at(hwnd, x).map(|found| found.0), false),
        None => dark(),
    }
}

/// The folder in the address below files that are dragged over it.
pub fn folder_at(hwnd: HWND, x: i32) -> Option<PathBuf> {
    match part_at(hwnd, x)? {
        (Part::Name(_), folder, ..) => folder,
        _ => None,
    }
}

/// Marks the folder that takes the dragged files.
pub fn mark(at: Option<(HWND, i32)>) {
    match at.and_then(|(hwnd, x)| Some((hwnd, part_at(hwnd, x)?.0))) {
        Some((hwnd, part)) => light(hwnd, Some(part), true),
        None => dark(),
    }
}

fn dark() {
    if let Some((hwnd, ..)) = LIT.get() {
        light(HWND(hwnd as *mut _), None, false);
    }
}

fn draw_path(hwnd: HWND, dc: HDC, text: &str) {
    let mut r = RECT::default();
    if dc.is_invalid() || unsafe { GetClientRect(hwnd, &mut r) }.is_err() {
        return;
    }
    let ground = lit(hwnd);
    themed(|theme, dpi, _| unsafe {
        let state = SaveDC(dc);
        if state == 0 {
            return;
        }
        crate::ink::together(dc, r, || {
            crate::ink::rounded(dc, r, 0, theme.field);
            if let Some((area, fill)) = ground {
                shine(dc, area, fill, dpi);
            }
            r.left += pixels(INSET, dpi);
            r.right -= pixels(INSET, dpi);
            trail(dc, r, text, theme, dpi);
        });
        let _ = RestoreDC(dc, state);
    });
}

/// The ground of the lit part.
pub(in crate::workspace) fn shine(dc: HDC, area: RECT, fill: u32, dpi: u32) {
    let round = pixels(crate::theme::corner::ROW, dpi);
    crate::ink::rounded(dc, area, round, crate::theme::rgba(fill));
}

/// The folders of a path with arrows between them.
pub(in crate::workspace) fn trail(dc: HDC, r: RECT, text: &str, theme: &Theme, dpi: u32) {
    let line = DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX;
    let Some((cut, list)) = crumbs(text, r.right - r.left, theme, dpi) else {
        let align = line | DT_PATH_ELLIPSIS;
        // The name of a page stands like the last folder of a path.
        return crate::ink::text(dc, r, text, theme.caption, theme.text, align);
    };
    let arrow = |left| {
        let left = left + pixels(ARROW, dpi);
        let area = RECT { left, ..r };
        let look = (theme.small_symbol, pixels(12, dpi));
        crate::ink::mark(dc, area, "\u{e76c}", look, theme.faint, DT_LEFT);
    };
    if cut {
        crate::ink::text(dc, r, "…", theme.note, theme.soft, line);
        arrow(r.left + pixels(CUT - STEP, dpi));
    }
    let last = list.len() - 1;
    for (n, crumb) in list.iter().enumerate() {
        let area = RECT {
            left: r.left + crumb.left,
            right: (r.left + crumb.right).min(r.right),
            ..r
        };
        let (font, color) = if n == last {
            (theme.caption, theme.text)
        } else {
            (theme.note, theme.soft)
        };
        crate::ink::text(dc, area, &crumb.name, font, color, line);
        if n != last {
            arrow(area.right);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_parts_of_an_address_lie_side_by_side() {
        for dpi in [96, 120, 144] {
            let px = |v| pixels(v, dpi);
            let list = |from: i32| {
                let mut x = from;
                let crumb = |width: i32| {
                    let (left, right) = (x, x + px(width));
                    x = right + px(STEP);
                    let (path, name) = (PathBuf::new(), String::new());
                    Crumb {
                        path,
                        name,
                        left,
                        right,
                    }
                };
                [40, 70, 55].map(crumb)
            };
            let kinds = |parts: &[(Part, i32, i32)]| -> Vec<Part> {
                assert!(parts.windows(2).all(|two| two[0].2 == two[1].1));
                assert!(parts.iter().all(|part| part.2 - part.1 >= px(14)));
                parts.iter().map(|part| part.0).collect()
            };
            use Part::{Arrow, Cut, Name};
            // The current folder is no part, but the arrow before it is.
            let all = parts(false, &list(0), true, dpi);
            assert_eq!(kinds(&all), [Name(0), Arrow(1), Name(1), Arrow(2)]);
            let all = parts(true, &list(px(CUT)), true, dpi);
            assert_eq!(
                kinds(&all),
                [Cut, Arrow(0), Name(0), Arrow(1), Name(1), Arrow(2)]
            );
            // Nobody can ask Windows for the folders in an archive.
            let all = parts(true, &list(px(CUT)), false, dpi);
            assert_eq!(all.len(), 2);
        }
    }
}
