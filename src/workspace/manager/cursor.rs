//! The point under the mouse or chosen with the arrow keys on the charts of the
//! last minute and of a longer period. On the Performance page a point can be
//! pinned, which stops the charts until it is released.
use super::{performance::FIRST, *};
use crate::workspace::controls::{
    self,
    chart::{Chart, Hint, Runs, Tip, height_at},
};
use new_win::{load::Period, native::clock};
use std::cell::{Cell, RefCell};
use windows::Win32::UI::{Controls::WM_MOUSELEAVE, WindowsAndMessaging::GetClientRect};

/// Seconds of the charts that have no period.
const MINUTE: f64 = 60.0;
/// The mouse has come to the charts or has left them.
pub(super) const STAY: usize = 0x4e57_0104;
/// The panel beside the charts waits so long: a mouse on its way across them,
/// or from one to the next, would only make it flash.
const PATIENCE: u32 = 350;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Cursor {
    id: u16,
    plot: usize,
    /// The place on the time axis from 0 to 1. The mouse stays there while the
    /// curves move, the keys and a pinned point belong to a reading.
    at: f64,
    /// Moved with the keyboard, the mouse may be anywhere.
    keys: bool,
}

/// The charts on screen and the point on them.
#[derive(Default)]
pub(super) struct Board {
    pub(super) glide: glide::Glide,
    charts: RefCell<Vec<(u16, Rc<Chart>)>>,
    /// The right end of the time axis in Unix seconds.
    end: Cell<f64>,
    period: Cell<Option<Period>>,
    cursor: Option<Cursor>,
    pinned: bool,
    /// The same point under a mouse that has stayed on the charts.
    stays: Option<Cursor>,
    /// `STAY` is on its way.
    waits: bool,
    /// Where the box with the values stood last.
    spot: Rc<Cell<usize>>,
    /// Windows repeats the last position of a mouse that did not move.
    mouse: isize,
}

/// A reading, a part of a longer period or a gap. The arrow keys go from one
/// to the next.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Stop {
    from: f64,
    to: f64,
    at: f64,
    gap: bool,
}

fn gap(from: f64, to: f64) -> Stop {
    Stop {
        from,
        to,
        at: (from + to) / 2.0,
        gap: true,
    }
}

/// Every reading of the last minute.
fn readings(runs: &Runs) -> Vec<Stop> {
    let mut stops = Vec::new();
    let mut last = 0.0;
    // The line begins a little earlier.
    let inside = |run: &Vec<(f32, f32)>| run.partition_point(|p| p.0 < 0.0);
    let runs = runs.iter().map(|run| &run[inside(run)..]);
    for run in runs.filter(|run| !run.is_empty()) {
        let at = |n: usize| f64::from(run[n].0);
        if at(0) - last > 1e-3 {
            stops.push(gap(last, at(0)));
        }
        for n in 0..run.len() {
            stops.push(Stop {
                from: (at(n) + at(n.saturating_sub(1))) / 2.0,
                to: (at(n) + at((n + 1).min(run.len() - 1))) / 2.0,
                at: at(n),
                gap: false,
            });
        }
        last = at(run.len() - 1);
    }
    if 1.0 - last > 1e-3 {
        stops.push(gap(last, 1.0));
    }
    stops
}

/// Every part of a longer period. Parts at the ends can be shorter, parts
/// without records on any chart become one gap.
fn parts(charts: &[&Runs], end: f64, period: Period) -> Vec<Stop> {
    let (step, span) = (period.step() as f64, period.span() as f64);
    let place = |seconds: f64| ((seconds - end) / span + 1.0).clamp(0.0, 1.0);
    let mut stops: Vec<Stop> = Vec::new();
    for slot in ((end - span).max(0.0) / step) as u64..=(end / step) as u64 {
        let from = place(slot as f64 * step);
        let to = place((slot + 1) as f64 * step);
        if to - from < 1e-6 {
            continue;
        }
        let at = (from + to) / 2.0;
        let some = charts.iter().any(|c| height_at(c, at as f32).is_some());
        match stops.last_mut() {
            Some(last) if !some && last.gap => *last = gap(last.from, to),
            _ => stops.push(Stop {
                from,
                to,
                at,
                gap: !some,
            }),
        }
    }
    stops
}

fn nearest(stops: &[Stop], at: f64) -> Option<usize> {
    let far = |s: &Stop| {
        let away = (s.from - at).max(at - s.to).max(0.0);
        // A single reading between two gaps can still be reached.
        away + if s.gap { 0.004 } else { 0.0 }
    };
    let near = stops.iter().enumerate();
    near.min_by(|a, b| far(a.1).total_cmp(&far(b.1)))
        .map(|(n, _)| n)
}

impl Board {
    pub(super) fn pinned(&self) -> bool {
        self.pinned && self.cursor.is_some()
    }

    pub(super) fn release(&mut self) {
        self.cursor = None;
        self.stays = None;
        self.pinned = false;
    }

    pub(super) fn under_mouse(&self) -> bool {
        !self.pinned && self.cursor.is_some_and(|c| !c.keys)
    }

    /// The moment under the mouse, while the curves are still on their way.
    fn below(&self, at: f64) -> f64 {
        at - f64::from(self.glide.now())
    }

    /// The pictures of the charts that leave the page are several megabytes.
    pub(super) fn put_away(&self, stays: impl Fn(u16) -> bool) {
        for (_, chart) in self.charts().iter().filter(|(id, _)| !stays(*id)) {
            chart.still.take();
        }
    }

    pub(super) fn show(&self, charts: Vec<(u16, Chart)>, end: f64, period: Option<Period>) {
        self.put_away(|id| charts.iter().any(|new| new.0 == id));
        let charts = charts.into_iter().map(|(id, chart)| (id, Rc::new(chart)));
        self.charts.replace(charts.collect());
        self.end.set(end);
        self.period.set(period);
    }

    pub(super) fn charts(&self) -> Vec<(u16, Rc<Chart>)> {
        self.charts.borrow().clone()
    }

    /// Charts with one curve each share the point, and so do the curves of one
    /// place. In a grid it belongs to the curve under the mouse.
    fn members(&self, id: u16, plot: usize) -> Vec<(u16, Rc<Chart>, usize)> {
        let charts = self.charts();
        let single = charts.iter().all(|(_, chart)| chart.plots.len() == 1);
        let shown = charts.into_iter().filter(|(own, _)| single || *own == id);
        let plots = shown.flat_map(|(own, chart)| {
            let all = 0..chart.plots.len();
            let some = all.filter(|n| *n == plot || chart.together());
            some.map(|n| (own, chart.clone(), n)).collect::<Vec<_>>()
        });
        plots.collect()
    }

    fn stops(&self, id: u16, plot: usize) -> Vec<Stop> {
        let members = self.members(id, plot);
        let mut curves: Vec<_> = members.iter().map(|(_, c, n)| &c.plots[*n].runs).collect();
        match self.period.get() {
            Some(period) => parts(&curves, self.end.get(), period),
            None => {
                curves.sort_by_key(|runs| runs.iter().map(Vec::len).sum::<usize>());
                curves.last().map_or_else(Vec::new, |runs| readings(runs))
            }
        }
    }

    /// The time of a stop in Unix seconds. A reading has only one moment.
    fn time(&self, stop: Stop) -> (f64, f64) {
        let period = self.period.get();
        let span = period.map_or(MINUTE, |p| p.span() as f64);
        let moment = |at: f64| (self.end.get() - span * (1.0 - at)).max(0.0);
        match period {
            None if !stop.gap => (moment(stop.at), moment(stop.at)),
            _ => (moment(stop.from), moment(stop.to)),
        }
    }

    /// The time that the panel is about: of the pinned point or of the one under
    /// the mouse, unless there are no records of it.
    pub(super) fn held(&self) -> Option<(f64, f64)> {
        let cursor = if self.pinned { self.cursor } else { self.stays }?;
        let at = match self.period.get() {
            None if !self.pinned => self.below(cursor.at),
            _ => cursor.at,
        };
        let stops = self.stops(cursor.id, cursor.plot);
        let stop = stops[nearest(&stops, at)?];
        (!stop.gap).then(|| self.time(stop))
    }

    /// The mouse has moved. The point goes with it, but it comes and goes only
    /// after a while.
    fn follow(&mut self, win: &Window) {
        if self.stays.is_some() && self.under_mouse() {
            self.stays = self.cursor;
        } else if self.stays.is_some() != self.under_mouse() && !self.waits {
            self.waits = true;
            win.timer(STAY, PATIENCE);
        }
    }

    /// The values of the moment, `own` is the chart with the cursor.
    fn tip(&self, win: &Window, stop: Stop, members: &[(u16, Rc<Chart>, usize)], own: u16) -> Tip {
        let period = self.period.get();
        let (from, to) = self.time(stop);
        let near = matches!(period, None | Some(Period::Hour));
        let title = clock::span(from.round() as u64, to.round() as u64, win.uk(), near);
        let mut title = title.unwrap_or_default();
        if period.is_some() && !stop.gap {
            // True for all of the values below it.
            title = format!("{title}, {}", win.tr("average", "середнє"));
        }
        let rows = members.iter().map(|(_, chart, n)| {
            let plot = &chart.plots[*n];
            let height = height_at(&plot.runs, stop.at as f32);
            let value = height.map(|y| (plot.read)(win, f64::from(y) * plot.full));
            let value = value.unwrap_or_else(|| "—".into());
            (chart.color_of(*n), plot.name.clone(), value)
        });
        Tip {
            title,
            rows: if stop.gap { Vec::new() } else { rows.collect() },
            note: stop.gap.then(|| {
                let mut gaps = members.iter().flat_map(|(_, c, n)| &c.plots[*n].gaps);
                let same = gaps.find(|g| (g.from..=g.to).contains(&(stop.at as f32)));
                same.map_or(win.tr("No records", "Записів немає"), |g| {
                    g.name
                })
            }),
            own: members.iter().position(|m| m.0 == own).unwrap_or(0),
        }
    }

    /// Puts the point on the charts. Returns the words for a screen reader and
    /// the chart that has the point.
    pub(super) fn mark(&self, win: &Window) -> Option<(u16, String)> {
        for (_, chart) in self.charts() {
            chart.hint.take();
        }
        let Some(cursor) = self.cursor else {
            self.spot.set(0);
            return None;
        };
        // Another window in front does not count as leaving the chart.
        let left = ![0, cursor.id].contains(&win.focused());
        if cursor.keys && !self.pinned && left {
            return None;
        }
        let moves = self.period.get().is_none() && self.under_mouse();
        let place = if moves {
            self.below(cursor.at)
        } else {
            cursor.at
        };
        let stops = self.stops(cursor.id, cursor.plot);
        let stop = stops[nearest(&stops, place)?];
        let members = self.members(cursor.id, cursor.plot);
        let tip = self.tip(win, stop, &members, cursor.id);
        let mut text = vec![tip.title.clone()];
        text.extend(tip.rows.iter().map(|(_, n, v)| format!("{n} {v}")));
        text.extend(tip.note.map(str::to_owned));
        // The box would hide a small chart as a whole, so the wide one shows it.
        let value = tip.rows.get(tip.own).map(|row| row.2.clone());
        let (mut tip, mut value) = (Some(tip), value.filter(|_| cursor.id != FIRST));
        let mut charts = members;
        charts.dedup_by_key(|member| member.0);
        for (id, chart, _) in &charts {
            // The mouse shows a gap where it is, the middle can be far away. A
            // moving curve goes on below the line, which stays under the mouse.
            let at = if moves || stop.gap && !cursor.keys {
                place
            } else {
                stop.at
            };
            chart.hint.replace(Some(Hint {
                plot: cursor.plot,
                at: at as f32,
                tip: tip.take_if(|_| *id == FIRST),
                value: value.take_if(|_| *id == cursor.id),
                spot: self.spot.clone(),
            }));
        }
        Some((cursor.id, text.join(", ")))
    }

    fn step(&mut self, id: u16, key: VIRTUAL_KEY) -> bool {
        let known = self.cursor.filter(|c| c.id == id);
        let mut plot = known.map_or(0, |c| c.plot);
        let charts = self.charts();
        let own = charts.iter().find(|c| c.0 == id && !c.1.together());
        let count = own.map_or(0, |c| c.1.plots.len());
        let at = match key {
            VK_UP | VK_DOWN if count < 2 => return false,
            VK_UP | VK_DOWN => {
                if known.is_some() {
                    plot = if key == VK_UP {
                        plot.saturating_sub(1)
                    } else {
                        (plot + 1).min(count - 1)
                    };
                }
                known.map_or(1.0, |c| c.at)
            }
            VK_HOME => 0.0,
            VK_END => 1.0,
            _ => {
                let stops = self.stops(id, plot);
                let now = known.and_then(|c| nearest(&stops, c.at));
                let next = match now {
                    None => stops.len().saturating_sub(1),
                    Some(n) if key == VK_LEFT => n.saturating_sub(1),
                    Some(n) => (n + 1).min(stops.len().saturating_sub(1)),
                };
                stops.get(next).map_or(1.0, |s| s.at)
            }
        };
        self.release();
        self.cursor = Some(Cursor {
            id,
            plot,
            at,
            keys: true,
        });
        true
    }
}

impl Manager {
    /// Whether a click or a key can pin a point: on the other pages with a chart
    /// it opens the resource.
    fn pins(&self) -> bool {
        self.sections.shown == Some(Section::Performance)
    }

    fn board_shown(&self, id: u16) -> bool {
        let band = self.sections.shown.and_then(band::resource);
        self.pins() && performance::blocks().any(|block| block == id)
            || band.is_some() && id == performance::FIRST
    }

    /// True keeps the click from opening the resource.
    pub(super) fn chart_pointer(&mut self, win: &Window, id: u16, msg: &MSG) -> bool {
        if !self.board_shown(id) {
            return false;
        }
        let pins = self.pins();
        let board = &mut self.performance.board;
        let place = || {
            let mut r = RECT::default();
            unsafe { GetClientRect(msg.hwnd, &mut r) }.ok()?;
            let point = (
                i32::from(msg.lParam.0 as i16),
                i32::from((msg.lParam.0 >> 16) as i16),
            );
            let (plot, at) = controls::plot_at(id, (r.right, r.bottom), point)?;
            Some(Cursor {
                id,
                plot,
                at: f64::from(at),
                keys: false,
            })
        };
        match msg.message {
            WM_MOUSEMOVE if board.pinned() || board.mouse == msg.lParam.0 => return false,
            WM_MOUSEMOVE => {
                board.mouse = msg.lParam.0;
                board.cursor = place();
            }
            // The mouse can be at the next chart before it leaves the last one.
            WM_MOUSELEAVE
                if board.pinned() || board.cursor.is_none_or(|c| c.keys || c.id != id) =>
            {
                return false;
            }
            WM_MOUSELEAVE => board.cursor = None,
            // The first click has pinned a point on the curve.
            WM_LBUTTONDBLCLK if pins && self.performance.detail.is_none() && place().is_some() => {
                self.performance_action(win, id);
                return true;
            }
            WM_LBUTTONDOWN if pins => {
                let Some(mut cursor) = place() else {
                    return false;
                };
                if board.pinned() {
                    board.release();
                } else {
                    board.pinned = true;
                    if board.period.get().is_none() {
                        cursor.at = board.below(cursor.at);
                    }
                }
                board.cursor = Some(cursor);
                board.stays = board.cursor;
                win.focus(id);
                self.render_performance(win);
                self.refresh_side(win);
                return true;
            }
            _ => return false,
        }
        board.mark(win);
        for (id, _) in board.charts() {
            win.repaint(id);
        }
        if pins {
            board.follow(win);
            if self.follow_side(win) {
                self.load_icons(win);
            }
        }
        false
    }

    /// The mouse has been on the charts for a while, or away from them.
    pub(super) fn chart_stay(&mut self, win: &Window) {
        win.stop_timer(STAY);
        let board = &mut self.performance.board;
        board.waits = false;
        board.stays = board.cursor.filter(|_| board.under_mouse());
        if self.follow_side(win) {
            self.load_icons(win);
        }
    }

    pub(super) fn chart_key(&mut self, win: &Window, key: VIRTUAL_KEY, id: u16) -> bool {
        let board = &mut self.performance.board;
        match key {
            // The point of the keys is out of sight while another control has the
            // focus, so Esc belongs to that one.
            VK_ESCAPE if board.pinned() || board.cursor.is_some_and(|c| c.keys && c.id == id) => {
                board.release()
            }
            _ if !self.board_shown(id) => return false,
            VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_HOME | VK_END => {
                if !self.performance.board.step(id, key) {
                    return false;
                }
            }
            VK_SPACE if self.pins() => {
                let board = &mut self.performance.board;
                if board.pinned() {
                    board.pinned = false;
                } else {
                    if board.cursor.is_none_or(|c| c.id != id) {
                        board.step(id, VK_END);
                    }
                    board.pinned = true;
                }
                if let Some(cursor) = &mut board.cursor {
                    cursor.keys = true;
                }
            }
            _ => return false,
        }
        match self.sections.shown {
            Some(section) if !self.pins() => self.render_band(win, section),
            _ => {
                self.render_performance(win);
                self.refresh_side(win);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{
        performance::{FIRST, SECOND},
        *,
    };
    use new_win::{
        load::METRICS,
        native::performance::{Disk, Network as Adapter, Reading},
    };
    use sections::Section;

    #[test]
    fn stops_are_readings_parts_and_whole_gaps() {
        let live = vec![
            vec![(0.5, 0.1), (0.6, 0.2)],
            vec![(0.8, 0.3)],
            vec![(1.0, 0.4)],
        ];
        let stops = readings(&live);
        let kinds: Vec<_> = stops.iter().map(|s| s.gap).collect();
        assert_eq!(kinds, [true, false, false, true, false, true, false]);
        // The single reading can be reached, the gap beside it as well.
        assert_eq!(nearest(&stops, 0.802), Some(4));
        assert_eq!(nearest(&stops, 0.7), Some(3));
        assert_eq!(nearest(&stops, 0.52), Some(1));
        assert_eq!(nearest(&[], 0.5), None);

        // An hour with records from its 15th to its 30th minute.
        let share = |minute: f32| minute / 60.0;
        let long = vec![vec![(share(15.0), 0.5), (share(30.0), 0.5)]];
        let stops = parts(&[&long, &Vec::new()], 7200.0, Period::Hour);
        assert_eq!(stops.len(), 1 + 60 + 1);
        assert!(stops[0].gap && !stops[1].gap && stops[61].gap);
        assert!((stops[61].from - 0.5).abs() < 1e-6 && stops[61].to == 1.0);
        // The last part has just begun.
        let stops = parts(&[&vec![vec![(0.0, 1.0), (1.0, 1.0)]]], 7205.0, Period::Hour);
        let last = stops[stops.len() - 1];
        assert!((last.to - last.from - 5.0 / 3600.0).abs() < 1e-9);
    }

    #[test]
    fn arrows_name_a_part_and_a_pinned_point_stops_the_charts() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 960)?;
        m.open_section(&win, Section::Performance);
        m.show_period(&win, Some(Period::Hour));
        let now = timeline::now();
        for (ago, load) in [(1000.0, 20.0), (985.0, 40.0)] {
            let values = [Some(load), None, Some(80.0), None, None];
            assert_eq!(values.len(), METRICS);
            m.timeline.record(now - ago + 15.0, 15.0, values);
        }
        m.render_performance(&win);
        win.focus(FIRST);
        let none = Modifiers::default();
        let press = |m: &mut Manager, key| {
            assert!(m.key_with_modifiers(&win, key, FIRST, none));
            win.value(FIRST)
        };
        assert!(press(&mut m, VK_END).ends_with("No records"));
        let shown = press(&mut m, VK_LEFT);
        assert!(
            shown.contains(", average, CPU 40%, Memory —, GPU 80%"),
            "{shown}"
        );
        press(&mut m, VK_SPACE);
        assert!(m.performance.board.pinned());
        assert!(win.value(DETAIL).starts_with("The point is pinned"));
        m.timeline.record(now, 10.0, [Some(90.0); METRICS]);
        m.render_performance(&win);
        assert_eq!(win.value(FIRST), shown);
        // Esc releases the point first and does not leave the page of a resource.
        press(&mut m, VK_ESCAPE);
        assert!(!win.value(FIRST).contains("40%, Memory"));
        assert_ne!(win.value(FIRST), shown);
        press(&mut m, VK_SPACE);
        m.event(&win, Event::Button(FIRST))?;
        assert!(!m.performance.board.pinned());
        Ok(())
    }

    #[test]
    fn the_chart_above_a_table_names_both_values_and_a_click_opens_the_resource() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 960)?;
        let none = Modifiers::default();
        for (x, section, resource, names) in [
            (
                400,
                Section::Network,
                Resource::Network,
                ["Receive", "Send"],
            ),
            (410, Section::Storage, Resource::Disk, ["Read", "Write"]),
        ] {
            m.open_section(&win, section);
            for n in [1.0, 2.0] {
                m.performance.take(Reading {
                    networks: vec![Adapter {
                        name: "Wi-Fi".into(),
                        received: Some(n * 1e6),
                        sent: Some(125e3),
                        ..Default::default()
                    }],
                    disks: vec![Disk {
                        name: "0 C:".into(),
                        read: Some(n * 1e6),
                        write: Some(125e3),
                        ..Default::default()
                    }],
                    ..Default::default()
                });
            }
            m.render_band(&win, section);
            let quiet = win.value(FIRST);
            assert!(m.key_with_modifiers(&win, VK_END, FIRST, none));
            let shown = win.value(FIRST);
            let point = shown.strip_prefix(&quiet).unwrap();
            assert!(names.iter().all(|n| point.contains(n)), "{point}");
            // Both curves have one place, so there is nothing above or below.
            assert!(!m.performance.board.step(FIRST, VK_UP));
            assert!(m.key_with_modifiers(&win, VK_ESCAPE, FIRST, none));
            assert_eq!(win.value(FIRST), quiet);

            let message = |message, x: i32, y: i32| MSG {
                hwnd: win.child(FIRST),
                message,
                lParam: LPARAM(((win.px(y) << 16) | win.px(x)) as isize),
                ..Default::default()
            };
            assert!(!m.filter_pointer(&win, FIRST, &message(WM_MOUSEMOVE, x, 120)));
            assert!(m.performance.board.under_mouse());
            let (_, chart) = m.performance.board.charts().remove(0);
            let hint = chart.hint.borrow();
            let rows = &hint.as_ref().unwrap().tip.as_ref().unwrap().rows;
            // A place without readings has no values.
            assert!(rows.is_empty() || rows[0].0 != rows[1].0);
            assert!(!m.filter_pointer(&win, FIRST, &message(WM_LBUTTONDOWN, x, 120)));
            assert!(!m.performance.board.pinned());
            m.event(&win, Event::Button(FIRST))?;
            assert_eq!(m.performance.detail, Some(resource));
            assert!(m.performance.board.cursor.is_none());
        }
        Ok(())
    }

    #[test]
    fn charts_that_leave_the_page_give_their_pictures_back() -> Result<()> {
        use crate::workspace::controls::send;
        use windows::Win32::UI::WindowsAndMessaging::{PRF_CLIENT, WM_PRINT};
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 960)?;
        m.open_section(&win, Section::Performance);
        // On its way a chart keeps a picture of itself.
        let draw = |m: &Manager| {
            m.performance.board.glide.late().set(0.01);
            let charts = m.performance.board.charts();
            for (id, chart) in &charts {
                let [_, _, w, h] = win.placed(*id).unwrap();
                let picture = crate::surface::Surface::new(w, h).unwrap();
                let dc = picture.destination().0 as usize;
                send(win.child(*id), WM_PRINT, dc, PRF_CLIENT as isize);
                assert!(chart.still.borrow().is_some(), "{id}");
            }
            charts
        };
        let gone =
            |charts: &[(u16, Rc<Chart>)]| charts.iter().all(|c| c.1.still.borrow().is_none());
        let all = draw(&m);
        m.show_resource(&win, Some(Resource::Memory));
        assert!(all.len() > 2 && gone(&all[1..]));
        let one = draw(&m);
        m.switch(&win, false);
        assert!(gone(&one));
        Ok(())
    }

    #[test]
    fn a_click_on_the_curve_pins_and_a_click_on_the_name_opens() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 960)?;
        m.open_section(&win, Section::Performance);
        let message = |message, x: i32, y: i32| MSG {
            hwnd: win.child(SECOND),
            message,
            lParam: LPARAM(((win.px(y) << 16) | win.px(x)) as isize),
            ..Default::default()
        };
        assert!(!m.filter_pointer(&win, SECOND, &message(WM_LBUTTONDOWN, 100, 15)));
        assert!(!m.filter_pointer(&win, SECOND, &message(WM_MOUSEMOVE, 150, 200)));
        assert!(m.performance.board.cursor.is_some());
        // The last chart is left after the mouse has come to this one.
        assert!(!m.filter_pointer(&win, FIRST, &message(WM_MOUSELEAVE, 0, 0)));
        assert!(m.performance.board.cursor.is_some());
        assert!(!m.filter_pointer(&win, SECOND, &message(WM_MOUSELEAVE, 0, 0)));
        assert!(m.performance.board.cursor.is_none());
        for pinned in [true, false] {
            assert!(m.filter_pointer(&win, SECOND, &message(WM_LBUTTONDOWN, 150, 200)));
            assert_eq!(m.performance.board.pinned(), pinned);
            m.filter_pointer(&win, SECOND, &message(WM_MOUSELEAVE, 0, 0));
            assert_eq!(m.performance.board.pinned(), pinned);
        }
        Ok(())
    }

    #[test]
    fn a_small_chart_keeps_its_value_below_and_the_wide_one_shows_all() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 960)?;
        m.open_section(&win, Section::Performance);
        m.show_period(&win, Some(Period::Hour));
        let now = timeline::now();
        let values = [Some(20.0), None, Some(80.0), None, None];
        assert_eq!(values.len(), METRICS);
        m.timeline.record(now, 15.0, values);
        m.render_performance(&win);
        // The box of all charts, the value on the chart itself.
        let shown = |m: &Manager| -> Vec<_> {
            let charts = m.performance.board.charts();
            let hint = |(id, chart): &(u16, Rc<Chart>)| {
                let hint = chart.hint.borrow();
                let hint = hint.as_ref().unwrap();
                (*id, hint.tip.as_ref().map(|t| t.own), hint.value.clone())
            };
            charts.iter().map(hint).collect()
        };
        let gpu = SECOND + 1;
        for id in [FIRST, gpu] {
            win.focus(id);
            assert!(m.key_with_modifiers(&win, VK_END, id, Modifiers::default()));
            assert!(m.key_with_modifiers(&win, VK_LEFT, id, Modifiers::default()));
            let own = usize::from(id == gpu) * 2;
            for (n, tip, value) in shown(&m) {
                assert_eq!(tip, (n == FIRST).then_some(own), "{id} {n}");
                let below = (n == id && n != FIRST).then(|| "80%".to_owned());
                assert_eq!(value, below, "{id} {n}");
            }
            // The words belong to the chart that has the focus.
            assert!(win.value(id).contains("CPU 20%"), "{}", win.value(id));
        }
        Ok(())
    }
}
