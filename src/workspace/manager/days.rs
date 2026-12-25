//! The time in front of the user above the table of the history: a bar for each
//! day, or for each of the last 24 hours. A chosen bar leaves only its own time
//! in the table.
use super::{history::duration, sections::Section, *};
use crate::workspace::{
    chrome::Area,
    controls::{
        self, Button,
        sheet::{
            Sheet,
            days::{self, Bar, Days, MARGIN, Tip},
        },
    },
};
use new_win::{native::clock, taskbar::calendar::Date, usage::History};
use std::{collections::HashMap, ops::Range, time::Duration};
use windows::Win32::UI::{Controls::WM_MOUSELEAVE, WindowsAndMessaging::GetClientRect};

/// Stands where other pages have their chart.
pub(super) const DAYS: u16 = performance::FIRST;
/// The chart begins here, below the line under the title.
const TOP: i32 = 147;
/// The usual height, and from the chart to the table.
const HIGH: i32 = 243;
const GAP: i32 = 6;
/// So many programs of one bar are named.
const NAMED: usize = 3;

/// The time that one bar stands for.
struct Part {
    /// Since 1970.
    hours: Range<u64>,
    /// Missing without records.
    time: Option<Duration>,
    /// The programs with the most time.
    first: Vec<(PathBuf, Duration)>,
}

#[derive(Default)]
pub(super) struct Board {
    parts: Vec<Part>,
    /// The first hour of the chosen bar. It stays the same while time goes on.
    chosen: Option<u64>,
    /// The bar under the mouse, or reached with the keyboard.
    cursor: Option<(usize, bool)>,
    /// Windows repeats the last position of a mouse that did not move.
    mouse: Option<isize>,
}

/// The hours of every bar. Days are those of the local calendar, so one of them
/// has 23 or 25 hours when the clock changes. An hour that two days share, as
/// in a zone with a half hour, belongs to the day in which it starts.
fn split<T: PartialEq>(now: u64, period: u64, day: impl Fn(u64) -> T) -> Vec<Range<u64>> {
    if period <= 24 {
        return ((now + 1).saturating_sub(period)..now + 1)
            .map(|hour| hour..hour + 1)
            .collect();
    }
    let count = (period / 24) as usize;
    let mut parts: Vec<Range<u64>> = Vec::with_capacity(count);
    let mut last = None;
    // No day is longer than 25 hours.
    for hour in (0..=now).rev().take(count * 25) {
        let here = day(hour);
        if last.as_ref() == Some(&here) {
            if let Some(part) = parts.last_mut() {
                part.start = hour;
            }
            continue;
        }
        if parts.len() == count {
            break;
        }
        parts.push(hour..hour + 1);
        last = Some(here);
    }
    parts.reverse();
    parts
}

fn local_day(hour: u64) -> Option<Date> {
    clock::date(hour * 3600)
}

/// The distance between two lines of the scale in minutes, and how many of
/// them the longest time needs.
fn steps(longest: Duration, most: u64) -> (u64, u64) {
    const STEPS: [u64; 11] = [5, 10, 15, 30, 60, 120, 180, 240, 360, 480, 720];
    let minutes = longest.as_secs().div_ceil(60).max(1);
    let fits = STEPS
        .into_iter()
        .find(|step| minutes.div_ceil(*step) <= most);
    // Records of a changed clock can hold more than a day has.
    let step = fits.unwrap_or_else(|| minutes.div_ceil(most * 1440) * 1440);
    (step, minutes.div_ceil(step))
}

/// The height of the chart. The table keeps six rows, and in a lower window it
/// stands alone.
fn height(a: &Area) -> i32 {
    let room = a.h - 46 - TOP - GAP - 254;
    if room >= 130 && a.width >= 420 {
        room.min(HIGH)
    } else {
        0
    }
}

impl Board {
    pub(super) fn count(&mut self, data: &History, now: u64, period: u64) {
        let parts = split(now, period, local_day).into_iter().map(|hours| {
            let mut used: Vec<_> = data
                .totals(hours.clone())
                .into_iter()
                .map(|(program, totals)| (program, totals.focus))
                .collect();
            let time = (!used.is_empty()).then(|| used.iter().map(|u| u.1).sum());
            used.retain(|u| !u.1.is_zero());
            used.sort_by_key(|u| std::cmp::Reverse(u.1));
            used.truncate(NAMED);
            Part {
                hours,
                time,
                first: used,
            }
        });
        self.parts = parts.collect();
        if self.index().is_none() {
            self.chosen = None;
        }
    }

    pub(super) fn forget(&mut self) {
        (self.chosen, self.cursor) = (None, None);
    }

    fn index(&self) -> Option<usize> {
        let start = self.chosen?;
        self.parts.iter().position(|p| p.hours.start == start)
    }

    /// What the table shows: the chosen bar or all of them.
    pub(super) fn hours(&self) -> Range<u64> {
        match (self.index(), self.parts.first(), self.parts.last()) {
            (Some(n), ..) => self.parts[n].hours.clone(),
            (None, Some(first), Some(last)) => first.hours.start..last.hours.end,
            _ => 0..0,
        }
    }

    /// Without any time in front the bars would be an empty frame.
    fn known(&self) -> bool {
        self.parts
            .iter()
            .any(|p| p.time.is_some_and(|t| !t.is_zero()))
    }

    /// The whole name of a bar.
    fn title(&self, win: &Window, part: &Part) -> String {
        let hours = &part.hours;
        let name = if self.hourly() {
            clock::span(hours.start * 3600, hours.end * 3600, win.uk(), false)
        } else {
            local_day(hours.start).map(|day| clock::long_date(day, win.uk()))
        };
        name.unwrap_or_default()
    }

    fn hourly(&self) -> bool {
        self.parts.iter().all(|p| p.hours.end - p.hours.start == 1)
    }

    /// The name below a bar. A longer period names only where a week begins.
    fn mark(&self, win: &Window, part: &Part) -> Option<String> {
        let start = part.hours.start * 3600;
        let (day, hour) = clock::day(start)?;
        if self.hourly() {
            let name = || clock::mark(start, win.uk(), false);
            return (hour % 3 == 0).then(name).flatten();
        }
        let date = clock::mark(start, win.uk(), true)?;
        if self.parts.len() <= 7 {
            return Some(format!(
                "{} {date}",
                clock::weekday(win.uk(), day.weekday())
            ));
        }
        (day.weekday() == clock::week_start()).then_some(date)
    }

    fn sheet(&self, win: &Window, names: &HashMap<PathBuf, String>, low: bool) -> Days {
        let times = || self.parts.iter().filter_map(|p| p.time);
        let sum: Duration = times().sum();
        let (step, lines) = steps(times().max().unwrap_or_default(), if low { 2 } else { 4 });
        let minutes = |n: u64| duration(win, Duration::from_secs(n * 60));
        // Whole hours read better without their minutes.
        let line = |n: u64| match n * step {
            all if all > 0 && all % 60 == 0 => format!("{} {}", all / 60, win.tr("h", "год")),
            all => minutes(all),
        };
        let scale: Vec<_> = (0..=lines).rev().map(line).collect();
        let widths = scale.iter().filter_map(|text| controls::tiny_width(text));
        let gutter = widths.max().unwrap_or(40);
        let full = (step * lines * 60) as f32;
        let bars = self.parts.iter().map(|part| Bar {
            height: part.time.map(|time| time.as_secs_f32() / full),
            value: part.time.map_or(String::new(), |time| duration(win, time)),
            mark: self.mark(win, part).unwrap_or_default(),
        });
        let chosen = self.index();
        let (title, total, note) = match chosen.map(|n| &self.parts[n]) {
            Some(part) => (
                self.title(win, part),
                duration(win, part.time.unwrap_or_default()),
                if self.hourly() {
                    win.tr("Esc shows all hours", "Esc показує всі години")
                } else {
                    win.tr("Esc shows all days", "Esc показує всі дні")
                }
                .into(),
            ),
            None => {
                // Days without records do not count, so their number is said.
                let days = times().count() as u32;
                let average = || {
                    let time = duration(win, sum / days);
                    let noun = win.noun(days.into(), ["day", "days"], ["день", "дні", "днів"]);
                    if win.uk() {
                        format!("У середньому {time} на день за {days} {noun}")
                    } else {
                        format!("On average {time} a day over {days} {noun}")
                    }
                };
                (
                    win.tr("Foreground time", "Час у фокусі").to_owned(),
                    duration(win, sum),
                    if days > 1 && !self.hourly() {
                        average()
                    } else {
                        String::new()
                    },
                )
            }
        };
        let cursor = self.cursor.filter(|(n, _)| *n < self.parts.len());
        Days {
            title,
            total,
            note,
            bars: bars.collect(),
            scale,
            gutter,
            chosen,
            // The heading already says all about the chosen bar.
            cursor: cursor.map(|(n, _)| {
                let tip = || self.tip(win, &self.parts[n], names);
                (n, (chosen != Some(n)).then(tip))
            }),
        }
    }

    fn tip(&self, win: &Window, part: &Part, names: &HashMap<PathBuf, String>) -> Tip {
        let rows = part.first.iter();
        Tip {
            title: self.title(win, part),
            total: part.time.map_or_else(
                || win.tr("No records", "Записів немає").into(),
                |time| duration(win, time),
            ),
            rows: rows
                .map(|(program, time)| (name(names, program), duration(win, *time)))
                .collect(),
        }
    }

    fn step(&mut self, key: VIRTUAL_KEY) {
        let last = self.parts.len().saturating_sub(1);
        let now = self.cursor.map(|c| c.0).or(self.index());
        let next = match (key, now) {
            (VK_HOME, _) => 0,
            (VK_END, _) | (_, None) => last,
            (VK_LEFT, Some(n)) => n.saturating_sub(1),
            (_, Some(n)) => (n + 1).min(last),
        };
        self.cursor = Some((next, true));
    }
}

/// What a program calls itself, or its file until that is read.
pub(super) fn name(names: &HashMap<PathBuf, String>, program: &Path) -> String {
    let file = program.file_name().unwrap_or(program.as_os_str());
    let name = names.get(program).cloned();
    name.unwrap_or_else(|| file.to_string_lossy().into_owned())
}

impl Manager {
    /// Returns the height that the table has to leave.
    pub(super) fn layout_days(&self, win: &Window, a: &Area) -> i32 {
        let height = height(a);
        if height == 0 || !self.history.days.known() {
            // Keyboard focus must not stay on a chart that goes away.
            if win.focused() == DAYS {
                win.focus(Section::History.list());
            }
            win.hide(DAYS);
            return 0;
        }
        let (left, right) = (a.x + 22, a.x + a.width - 21);
        win.place(DAYS, left - MARGIN, TOP, right - left + 2 * MARGIN, height);
        self.render_days(win);
        TOP + height + GAP - 148
    }

    /// The chart comes with the first record and goes with the last.
    pub(super) fn show_days(&self, win: &Window) {
        let shown = height(&win.area(640)) > 0 && self.history.days.known();
        if shown == win.placed(DAYS).is_some() {
            self.render_days(win);
        } else {
            self.layout(win);
        }
    }

    fn render_days(&self, win: &Window) {
        let board = &self.history.days;
        if win.placed(DAYS).is_none() {
            return;
        }
        let low = height(&win.area(640)) < days::LOW;
        let sheet = board.sheet(win, &self.model.names, low);
        // The keyboard hears the bar that it has reached, the rest has all bars.
        let spoken = board.cursor.filter(|(_, keys)| *keys);
        let text = match (&sheet.cursor, spoken) {
            (Some((_, Some(tip))), Some(_)) => {
                let mut text = vec![tip.title.clone(), tip.total.clone()];
                text.extend(tip.rows.iter().map(|(name, time)| format!("{name} {time}")));
                text.join(", ")
            }
            _ => {
                let mut text = vec![format!("{} {}", sheet.title, sheet.total)];
                text.extend((!sheet.note.is_empty()).then(|| sheet.note.clone()));
                let bars = board.parts.iter().zip(&sheet.bars);
                let bars = bars.filter(|(part, _)| part.time.is_some());
                text.extend(bars.map(|(part, bar)| {
                    let start = part.hours.start * 3600;
                    let name = clock::mark(start, win.uk(), !board.hourly());
                    format!("{} {}", name.unwrap_or_default(), bar.value)
                }));
                text.join(", ")
            }
        };
        let button = Button {
            sheet: Some(Rc::new(Sheet::Days(sheet))),
            ..Default::default()
        };
        win.draw_button(DAYS, &text, button);
    }

    /// Leaves only the bar at the cursor in the table, or brings all back.
    pub(super) fn choose_day(&mut self, win: &Window) {
        let board = &mut self.history.days;
        // The mouse takes its cursor away, and the chosen bar stays.
        let at = board.cursor.map(|c| c.0).or(board.index());
        let Some(part) = at.and_then(|n| board.parts.get(n)) else {
            return;
        };
        let start = part.hours.start;
        board.chosen = match board.chosen {
            Some(old) if old == start => None,
            // An empty day has nothing for the table.
            old if part.time.is_none() => old,
            _ => Some(start),
        };
        self.show_history(win);
    }

    /// Brings the whole period back.
    pub(super) fn release_day(&mut self, win: &Window) {
        self.history.days.forget();
        self.show_history(win);
    }

    /// True keeps the click from the button itself.
    pub(super) fn days_pointer(&mut self, win: &Window, id: u16, msg: &MSG) -> bool {
        if id != DAYS || self.sections.shown != Some(Section::History) {
            return false;
        }
        let place = || {
            let mut r = RECT::default();
            unsafe { GetClientRect(msg.hwnd, &mut r) }.ok()?;
            let logical = |v: i32| v * 96 / win.dpi().max(1) as i32;
            let x = logical(i32::from(msg.lParam.0 as i16));
            controls::day_at(id, x, logical(r.right))
        };
        let board = &mut self.history.days;
        let keys = board.cursor.is_some_and(|c| c.1);
        let cursor = match msg.message {
            WM_MOUSEMOVE => {
                let old = board.mouse.replace(msg.lParam.0);
                // The first message says only where the mouse has been.
                if old == Some(msg.lParam.0) || old.is_none() && keys {
                    return false;
                }
                place()
            }
            WM_MOUSELEAVE if keys => return false,
            WM_MOUSELEAVE => None,
            WM_LBUTTONDOWN => {
                board.cursor = place().map(|n| (n, false));
                win.focus(DAYS);
                self.choose_day(win);
                return true;
            }
            _ => return false,
        };
        board.cursor = cursor.map(|n| (n, false));
        self.render_days(win);
        false
    }

    pub(super) fn days_key(&mut self, win: &Window, key: VIRTUAL_KEY, id: u16) -> bool {
        if id != DAYS || !matches!(key, VK_LEFT | VK_RIGHT | VK_HOME | VK_END) {
            return false;
        }
        self.history.days.step(key);
        self.render_days(win);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use new_win::usage;
    use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;

    #[test]
    fn days_follow_the_calendar_also_when_the_clock_changes() {
        // Two hours ahead of the common time, and three from hour 100 on.
        let day = |hour: u64| (hour + if hour < 100 { 2 } else { 3 }) / 24;
        let parts = split(130, 3 * 24, day);
        // The day in the middle has an hour less, today has only begun.
        assert_eq!(parts, [70..94, 94..117, 117..131]);
        let back = |hour: u64| (hour + if hour < 100 { 3 } else { 2 }) / 24;
        assert_eq!(split(130, 3 * 24, back), [69..93, 93..118, 118..131]);
        assert_eq!(split(130, 24, day).len(), 24);
        assert_eq!(split(130, 24, day)[23], 130..131);
        // The records cannot be older than time itself.
        assert_eq!(split(30, 7 * 24, day), [0..22, 22..31]);
    }

    #[test]
    fn the_scale_has_round_steps_and_few_lines() {
        let minutes = |n: u64| Duration::from_secs(n * 60);
        assert_eq!(steps(Duration::ZERO, 4), (5, 1));
        assert_eq!(steps(minutes(20), 4), (5, 4));
        assert_eq!(steps(minutes(21), 4), (10, 3));
        assert_eq!(steps(minutes(60), 4), (15, 4));
        assert_eq!(steps(minutes(8 * 60 + 1), 4), (180, 3));
        assert_eq!(steps(minutes(24 * 60), 4), (360, 4));
        assert_eq!(steps(minutes(24 * 60), 2), (720, 2));
        assert_eq!(steps(minutes(178 * 60), 4), (2880, 4));
    }

    #[test]
    fn a_chart_that_goes_away_leaves_the_focus_to_the_table() {
        let work = || {
            let mut win = Window::isolated(Surface::Manager).unwrap();
            let mut m = Manager::new(&mut win).unwrap();
            win.resize_hidden(1584, 960).unwrap();
            win.unhide();
            m.open_section(&win, Section::History);
            m.history.test_record(usage::hour(), 60);
            m.show_history(&win);
            win.focus(DAYS);
            assert_eq!(win.focused(), DAYS);
            win.resize_hidden(900, 480).unwrap();
            m.layout(&win);
            assert!(win.placed(DAYS).is_none());
            assert_eq!(win.focused(), Section::History.list());
        };
        std::thread::spawn(move || crate::message::tests::unseen(work))
            .join()
            .unwrap();
    }

    #[test]
    fn a_chosen_day_stays_alone_in_the_table_until_it_is_released() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 960)?;
        let list = Section::History.list();
        m.open_section(&win, Section::History);
        // Without records there is nothing to draw.
        assert!(win.placed(DAYS).is_none());
        m.history.test_record(usage::hour(), 0);
        m.show_history(&win);
        assert_eq!(m.history_rows().unwrap().len(), 1);
        assert!(win.placed(DAYS).is_none(), "no time in front");
        for ago in [0, 2 * 24] {
            m.history.test_record(usage::hour() - ago, 60);
        }
        m.show_history(&win);
        let [_, y, _, h] = win.placed(DAYS).unwrap();
        assert!(y + h <= win.placed(list).unwrap()[1] && win.tab_stop(DAYS));
        assert!(
            win.value(DAYS)
                .starts_with("Foreground time 2 min, On average 1 min a day over 2 days")
        );
        let focus = |m: &mut Manager| m.history_rows().unwrap()[0].1.focus.as_secs();
        let key = |m: &mut Manager, key| {
            m.key_with_modifiers(&win, key, DAYS, Modifiers::default());
        };
        assert_eq!(focus(&mut m), 120);

        // Yesterday is empty and cannot be chosen.
        win.focus(DAYS);
        key(&mut m, VK_END);
        key(&mut m, VK_LEFT);
        assert!(win.value(DAYS).ends_with("No records"));
        m.event(&win, Event::Button(DAYS))?;
        assert_eq!(focus(&mut m), 120);
        key(&mut m, VK_LEFT);
        assert!(win.value(DAYS).ends_with("1 min, demo.exe 1 min"));
        m.event(&win, Event::Button(DAYS))?;
        assert_eq!(focus(&mut m), 60);
        assert!(win.value(DAYS).contains("Esc shows all days"));
        // A new record of today does not get into the chosen day.
        m.history.test_record(usage::hour(), 60);
        m.show_history(&win);
        assert_eq!(focus(&mut m), 60);
        // The same bar again, or Esc. The mouse may have gone meanwhile.
        m.history.days.cursor = None;
        m.event(&win, Event::Button(DAYS))?;
        assert_eq!(focus(&mut m), 180);
        key(&mut m, VK_END);
        key(&mut m, VK_LEFT);
        key(&mut m, VK_LEFT);
        m.event(&win, Event::Button(DAYS))?;
        assert_eq!(focus(&mut m), 60);
        m.key_with_modifiers(&win, VK_ESCAPE, list, Modifiers::default());
        assert_eq!(focus(&mut m), 180);

        // A low window shows the table alone.
        win.resize_hidden(900, 480)?;
        m.layout(&win);
        assert!(win.placed(DAYS).is_none());
        assert_eq!(win.placed(list).unwrap()[1], 148);
        Ok(())
    }
}
