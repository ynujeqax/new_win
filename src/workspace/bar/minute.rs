//! The card over a widget: its last minute, and the programs that take the most
//! now. It takes neither the keyboard nor the mouse from anybody. Processes are
//! read only while the pointer rests on the widget.
use super::{
    flyout::{Art, Item, Panel, Style},
    *,
};
use crate::workspace::{
    manager::{self, Look, Resource, bits, size},
    process_model::{Model, Row, percent},
};
use new_win::{native::engines, tracking::Tracking};

/// The pointer rests for so long, as over the button of a program.
pub(super) const DELAY: u32 = 320;
/// The card comes without the programs rather than later than this.
const PATIENCE: u32 = 400;
/// Between the first two moments: a share needs two of them.
const SPAN: Duration = Duration::from_millis(120);
const WIDTH: i32 = 292;
const MOST: usize = 3;
/// The first program, and from one to the next.
const FIRST_ROW: i32 = 137;
const ROW: i32 = 26;

pub(super) struct View {
    role: Role,
    /// None until the first answer.
    panel: Option<Panel>,
    /// The card of the widget before. It stays until this one is ready.
    last: Option<Panel>,
    /// A worker has it while it reads.
    model: Option<Box<Model>>,
    engines: engines::Shared,
    asked: Instant,
    read: bool,
    icons: HashMap<std::path::PathBuf, Option<Art>>,
}

pub(super) struct Answer {
    role: Role,
    model: Box<Model>,
    looks: Vec<Look>,
}

/// What one program takes, unless that is nothing.
fn part(row: &Row, role: Role) -> Option<u64> {
    let part = match role {
        Role::Memory => row.memory.map(|bytes| bytes as u64),
        Role::Gpu => row.graphics.map(u64::from),
        _ => row.cpu.map(u64::from),
    };
    part.filter(|&part| part > 0)
}

fn top(model: &Model, role: Role) -> impl Iterator<Item = (&Row, u64)> {
    let all = model.rows.iter();
    all.filter_map(move |row| Some((row, part(row, role)?)))
        .take(MOST)
}

/// Call from a worker.
fn read(mut model: Box<Model>, role: Role, engines: &engines::Shared, side: i32) -> Answer {
    let graphics = (role == Role::Gpu).then_some(&**engines);
    let first = model.count == 0;
    if first {
        model.sort = match role {
            Role::Memory => 3,
            Role::Gpu => 4,
            _ => 2,
        };
    }
    for again in [first && role != Role::Memory, false] {
        if let Ok(sample) = manager::plain(graphics) {
            model.update(sample);
        }
        if !again {
            break;
        }
        std::thread::sleep(SPAN);
    }
    let files = top(&model, role).filter_map(|(row, _)| row.image.clone());
    let new: Vec<_> = files.filter(|f| !model.names.contains_key(f)).collect();
    let looks = manager::look(&new, side);
    for (file, _, about) in &looks {
        let name = about.name.clone().or_else(|| {
            let name = file.file_name()?;
            Some(name.to_string_lossy().into_owned())
        });
        model.names.insert(file.clone(), name.unwrap_or_default());
    }
    if !looks.is_empty() {
        model.rebuild();
    }
    Answer { role, model, looks }
}

fn resource(role: Role) -> Resource {
    match role {
        Role::Memory => Resource::Memory,
        Role::Gpu => Resource::Graphics,
        Role::Traffic => Resource::Network,
        _ => Resource::Processor,
    }
}

impl View {
    fn new(role: Role) -> Self {
        Self {
            role,
            panel: None,
            last: None,
            model: Some(Box::default()),
            engines: Default::default(),
            asked: Instant::now(),
            read: false,
            icons: HashMap::new(),
        }
    }

    /// A sign or a picture, a name and a value.
    fn rows(&self, win: &Window, loads: &loads::Loads) -> Vec<(Item, String, String)> {
        let sign = |mark| Item::label([0, 0, 18, 18], Style::Glyph(15), mark);
        if self.role == Role::Traffic {
            let (down, up) = loads.traffic().unzip();
            let speed = |bytes: Option<f64>| bytes.map_or("—".into(), |b| bits(win, b * 8.0));
            return vec![
                (
                    sign("\u{e74b}"),
                    win.tr("Receives", "Приймає").into(),
                    speed(down),
                ),
                (
                    sign("\u{e74a}"),
                    win.tr("Sends", "Надсилає").into(),
                    speed(up),
                ),
            ];
        }
        let programs = self.model.iter().flat_map(|model| top(model, self.role));
        let row = |(row, part): (&Row, u64)| {
            let art = row
                .image
                .as_ref()
                .and_then(|file| self.icons.get(file)?.clone());
            let mut icon = match art {
                None => sign("\u{ecaa}"),
                Some(_) => {
                    let style = Style::Program(paint::Mark::App, 12);
                    Item::label([0, 0, 18, 18], style, "")
                }
            };
            icon.art = art;
            let value = match self.role {
                Role::Memory => size(win, part as f64),
                _ => percent(Some(part as u32), win.uk()),
            };
            (icon, row.title.clone(), value)
        };
        programs.map(row).collect()
    }

    fn items(&self, win: &Window, loads: &loads::Loads) -> (Vec<Item>, i32) {
        let (curve, highest) = loads.minute(win, self.role, Instant::now());
        let color = resource(self.role).color();
        let mut chart = Item::label([16, 38, WIDTH - 32, 56], Style::Curve(color), "");
        chart.runs = curve;
        let title = loads::name(win, self.role);
        let mut items = vec![
            Item::label([16, 12, 130, 18], Style::Label, title),
            Item::label(
                [146, 12, WIDTH - 162, 18],
                Style::Value,
                loads.now(win, self.role),
            ),
            chart,
            Item::label(
                [16, 101, 180, 18],
                Style::Hint(false),
                win.tr("Highest in a minute", "Найбільше за хвилину"),
            ),
            Item::label([196, 101, WIDTH - 212, 18], Style::Hint(true), highest),
            Item::label([16, 127, WIDTH - 32, 1], Style::Rule, ""),
        ];
        let rows = self.rows(win, loads);
        if rows.is_empty() {
            let words = match (self.read, self.role) {
                (false, _) => win.tr("Measuring…", "Вимірюю…"),
                (_, Role::Memory) => win.tr("Windows gives no value", "Windows не дає значення"),
                _ => win.tr("No program uses it now", "Зараз жодна програма не працює"),
            };
            let place = [16, FIRST_ROW, WIDTH - 32, 18];
            items.push(Item::label(place, Style::Hint(false), words));
        }
        // Always as high as with all programs, so it stands still.
        let lines = if self.role == Role::Traffic { 2 } else { MOST };
        for (n, (mut icon, name, value)) in (0..).zip(rows) {
            let y = FIRST_ROW + ROW * n;
            icon.rect = [16, y, 18, 18];
            items.extend([
                icon,
                Item::label([42, y, WIDTH - 42 - 100, 18], Style::Label, name),
                Item::label([WIDTH - 96, y, 80, 18], Style::Value, value),
            ]);
        }
        (items, FIRST_ROW + ROW * lines as i32 + 6)
    }
}

impl Bar {
    /// Called once when the pointer has rested on a widget, and once more when
    /// the programs take long. False for any other button.
    pub(super) fn show_minute(&mut self, win: &Window, id: u16) -> bool {
        let role = Role::WIDGETS
            .into_iter()
            .find(|&role| status::id(role) == id);
        let Some(role) = role.filter(|_| self.hint_text(win, id).is_some()) else {
            return false;
        };
        let known = self.minute.as_ref().is_some_and(|view| view.role == role);
        if !known {
            let last = self.minute.take().and_then(|view| view.panel.or(view.last));
            self.minute = Some(View {
                last,
                ..View::new(role)
            });
            self.read_programs(win);
        }
        if known || role == Role::Traffic {
            self.draw_minute(win);
        } else {
            win.timer(preview::SHOW, PATIENCE);
        }
        true
    }

    fn read_programs(&mut self, win: &Window) {
        let Some(view) = self.minute.as_mut().filter(|v| v.role != Role::Traffic) else {
            return;
        };
        if let Some(model) = view.model.take() {
            view.asked = Instant::now();
            let (role, engines, side) = (view.role, view.engines.clone(), win.px(18));
            let read = move || Reply::Minute(read(model, role, &engines, side));
            self.jobs.submit(read);
        }
    }

    /// The bar looks by itself, as a window can come over it without a word.
    pub(super) fn poll_minute(&mut self, win: &Window) {
        let Some(view) = &self.minute else { return };
        let here = |role| preview::over(win.child(status::id(role)));
        if self.hint_text(win, status::id(view.role)).is_none()
            || !Role::WIDGETS.into_iter().any(here)
        {
            self.minute = None;
            return;
        }
        let pause = Duration::from_secs(Tracking::default().refresh);
        // The timer of the bar is not exact.
        if view.asked.elapsed() + Duration::from_millis(200) >= pause {
            self.read_programs(win);
        }
    }

    pub(super) fn minute_ready(&mut self, win: &Window, answer: Answer) {
        // The pointer has gone to another one in the meantime.
        let Some(view) = self.minute.as_mut().filter(|v| v.role == answer.role) else {
            return;
        };
        for (file, icon, _) in answer.looks {
            let art = icon.and_then(|icon| crate::surface::Surface::from_icon(&icon));
            view.icons.insert(file, art.map(|art| Art(Rc::new(art))));
        }
        (view.model, view.read) = (Some(answer.model), true);
        self.draw_minute(win);
    }

    /// The card is on the screen, not only on its way.
    pub(super) fn minute_shown(&self) -> bool {
        self.minute
            .as_ref()
            .is_some_and(|view| view.panel.is_some())
    }

    /// A card is on the screen, perhaps still the one of the widget before.
    pub(super) fn minute_stands(&self) -> bool {
        self.minute
            .as_ref()
            .is_some_and(|view| view.panel.is_some() || view.last.is_some())
    }

    pub(super) fn draw_minute(&mut self, win: &Window) {
        let Some(view) = &mut self.minute else { return };
        let (items, height) = view.items(win, &self.loads);
        if view.panel.is_none() {
            let (id, title) = (status::id(view.role), loads::name(win, view.role));
            view.panel = match view.last.take() {
                Some(mut panel) => panel.follow(id, title).ok().map(|()| panel),
                None => Panel::new(win, id, title).ok(),
            };
        }
        let shown = view.panel.as_mut().is_some_and(|panel| {
            panel.passive = true;
            panel.update(win, (WIDTH, height), items, 0, false).is_ok()
        });
        if !shown {
            self.minute = None;
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::workspace::process_model::Sample;
    use new_win::native::processes::Process;

    /// A program with this share of the processor and so many megabytes.
    type Program = (&'static str, u64, usize);

    pub fn answer(role: Role, programs: &[Program]) -> Answer {
        let sample = |now: u64| {
            let process = |(n, &(name, share, memory)): (usize, &Program)| Process {
                pid: 100 + n as u32,
                name: name.into(),
                threads: 1,
                started: Some(1),
                cpu_ticks: Some(now * share),
                working_set: Some(memory << 20),
                handles: None,
                bytes: None,
                efficient: false,
                image: Some(format!(r"C:\new_win-test\{name}.exe").into()),
            };
            let system = new_win::native::processes::System {
                total_ticks: Some(now * 1000),
                idle_ticks: Some(0),
                ..Default::default()
            };
            Sample {
                rows: programs.iter().enumerate().map(process).collect(),
                system,
                graphics: Default::default(),
                at: Instant::now(),
            }
        };
        let mut model: Box<Model> = Box::default();
        model.sort = if role == Role::Memory { 3 } else { 2 };
        model.update(sample(1));
        model.update(sample(2));
        let looks = Vec::new();
        Answer { role, model, looks }
    }

    impl Bar {
        pub fn minute_kept(&self, keep: impl FnOnce(&Panel)) {
            keep(self.minute.as_ref().unwrap().panel.as_ref().unwrap());
        }
    }

    fn words(bar: &Bar, win: &Window) -> Vec<String> {
        let (items, _) = bar.minute.as_ref().unwrap().items(win, &bar.loads);
        let words = items
            .into_iter()
            .map(|item| item.label.replace('\u{a0}', " "));
        words.filter(|text| text.chars().count() > 1).collect()
    }

    #[test]
    fn the_card_names_the_programs_that_take_the_most() -> Result<()> {
        let mut win = Window::isolated(Surface::Bar)?;
        win.resize_hidden(1920, 48)?;
        let mut bar = Bar::build(&mut win, None, Writers::new())?;
        let on = new_win::taskbar::Options {
            cpu: true,
            memory: true,
            network: true,
            ..Default::default()
        };
        win.test_bar_options(on);
        bar.layout(&win);
        let id = status::id;
        assert!(!bar.show_minute(&win, CLOCK) && bar.minute.is_none());

        assert!(bar.show_minute(&win, id(Role::Cpu)));
        assert!(!bar.minute_shown(), "it waits for the programs");
        // They take long, so it comes without them.
        assert!(bar.show_minute(&win, id(Role::Cpu)) && bar.minute_shown());
        assert!(words(&bar, &win).contains(&"Measuring…".into()));
        let programs = [
            ("One", 0, 900),
            ("Two", 20, 1),
            ("Three", 300, 2),
            ("Four", 50, 3),
        ];
        bar.minute_ready(&win, answer(Role::Cpu, &programs));
        let told = words(&bar, &win);
        let rows = ["Three", "30.0%", "Four", "5.0%", "Two", "2.0%"];
        assert_eq!(told[2..], rows, "{told:?}");

        // The next widget, and the answer for the first one comes late. Until
        // then the card stays as it is, and then the same one goes over.
        let card = |bar: &Bar| Some(bar.minute.as_ref()?.panel.as_ref()?.hwnd);
        let first = card(&bar);
        assert!(first.is_some() && bar.show_minute(&win, id(Role::Memory)));
        bar.minute_ready(&win, answer(Role::Cpu, &programs));
        assert!(!bar.minute_shown() && bar.minute_stands());
        bar.minute_ready(&win, answer(Role::Memory, &programs));
        assert_eq!(card(&bar), first);
        let told = words(&bar, &win);
        let rows = ["One", "900 MB", "Four", "3 MB", "Three", "2 MB"];
        assert_eq!(told[2..], rows, "{told:?}");

        assert!(bar.show_minute(&win, id(Role::Traffic)) && bar.minute_shown());
        assert!(words(&bar, &win).contains(&"Receives".into()));
        // The pointer is not there at all.
        bar.poll_minute(&win);
        assert!(bar.minute.is_none());
        // Nothing comes over an open panel.
        bar.click(&win, CLOCK)?;
        assert!(!bar.show_minute(&win, id(Role::Cpu)));
        Ok(())
    }

    #[test]
    #[ignore = "reads the processes of this computer"]
    fn the_programs_of_this_computer_come_at_once_and_cheaply() {
        let engines = engines::Shared::default();
        for role in [Role::Cpu, Role::Memory, Role::Gpu] {
            let mut model = Some(Box::default());
            for _ in 0..4 {
                let started = Instant::now();
                let found = read(model.take().unwrap(), role, &engines, 18);
                let took = started.elapsed();
                let icons = found.looks.iter().filter(|look| look.1.is_some());
                println!("{took:?}, {} new icons", icons.count());
                for (row, part) in top(&found.model, role) {
                    println!("    {} {part}", row.title);
                }
                // Nothing has to work on a computer that rests.
                assert!(role != Role::Memory || top(&found.model, role).count() == MOST);
                model = Some(found.model);
                std::thread::sleep(Duration::from_millis(700));
            }
        }
    }
}
