//! The Hardware page: a line for every device with the facts that people look
//! up before they buy a part, install a driver or ask for help.
use super::*;
use crate::workspace::controls::spec::{Fact, Spec};
use new_win::native::{
    adapters, clock,
    hardware::{
        self, Adapter, Card, Case, Chip, Drive, Driver, Firmware, Link, Panel, Plug, Sound, Stick,
    },
    machine::{self, Machine},
};

#[derive(Default)]
pub(in crate::workspace::manager) struct Devices {
    pub machine: Machine,
    pub chip: Chip,
    pub firmware: Firmware,
    pub cards: Vec<Card>,
    pub drives: Vec<Drive>,
    pub panels: Vec<Panel>,
    pub adapters: Vec<Adapter>,
    pub sounds: Vec<Sound>,
}

/// The facts that a line has room for in the widest window.
pub(super) const FACTS: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Part {
    Processor,
    Graphics,
    Memory,
    Disk,
    Board,
    Screen,
    /// Whether it is Wi-Fi, when it is known.
    Network(Option<bool>),
    Sound,
}

impl Part {
    fn name(self, win: &Window) -> &'static str {
        match self {
            Self::Processor => win.tr("CPU", "Процесор"),
            Self::Graphics => win.tr("GPU", "Відеокарта"),
            Self::Memory => win.tr("Memory", "Пам’ять"),
            Self::Disk => win.tr("Storage", "Накопичувач"),
            Self::Board => win.tr("Motherboard", "Системна плата"),
            Self::Screen => win.tr("Display", "Дисплей"),
            Self::Network(Some(true)) => "Wi-Fi",
            Self::Network(Some(false)) => "Ethernet",
            Self::Network(None) => win.tr("Network", "Мережа"),
            Self::Sound => win.tr("Sound", "Звук"),
        }
    }

    /// The other parts have the quiet colour of a common mark.
    fn icon(self) -> (&'static str, u32) {
        const QUIET: u32 = 0xc0c0c0;
        match self {
            Self::Processor => ("\u{eea1}", rows::CPU),
            Self::Graphics => ("\u{e950}", rows::GRAPHICS),
            Self::Memory => ("\u{eea0}", rows::MEMORY),
            Self::Disk => ("\u{eda2}", rows::TRAFFIC),
            Self::Board => ("\u{e964}", QUIET),
            Self::Screen => ("\u{e7f4}", QUIET),
            Self::Network(Some(true)) => ("\u{e701}", QUIET),
            Self::Network(_) => ("\u{e839}", QUIET),
            Self::Sound => ("\u{e767}", QUIET),
        }
    }

    /// The page that measures it. A disk and an adapter need a counter there.
    pub(super) fn page(self, counter: Option<&Counter>) -> Option<Section> {
        match self {
            Self::Processor | Self::Graphics | Self::Memory => Some(Performance),
            Self::Disk => counter.map(|_| Storage),
            Self::Network(_) => counter.map(|_| Network),
            Self::Board | Self::Screen | Self::Sound => None,
        }
    }
}

/// How the counters of Windows name a device.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Counter {
    Disk(u32),
    /// The full name of an adapter.
    Adapter(String),
}

impl Counter {
    /// The name of a disk begins with its number: "0 C: D:".
    pub(super) fn is(&self, name: &str) -> bool {
        match self {
            Self::Disk(number) => name.split(' ').next() == Some(&*number.to_string()),
            Self::Adapter(own) => adapters::counted(own, name),
        }
    }
}

pub(super) fn mark(part: Part, spec: &Rc<Spec>, counter: Option<&Counter>) -> Mark {
    Mark {
        icon: Some(part.icon()),
        link: part.page(counter).map(|_| ""),
        spec: Some(spec.clone()),
        ..Default::default()
    }
}

/// The name of a device, some facts, and the arrow.
pub(super) fn widths(width: i32) -> Vec<i32> {
    /// The least width of a fact.
    const FACT: i32 = 135;
    // High contrast writes the name of the page in place of the arrow.
    let end = if controls::high_contrast() { 134 } else { 54 };
    // A narrow window leaves place for two facts.
    let most = (width - end - 2 * FACT).max(width * 45 / 100);
    let name = (width * 3 / 10).clamp(346, 440).min(most);
    let room = width - name - end;
    let shown = (room / FACT).clamp(1, FACTS as i32);
    let mut widths = vec![0; FACTS + 2];
    widths[0] = name;
    widths[1..=shown as usize].fill(room / shown);
    widths[FACTS + 1] = width - name - room / shown * shown;
    widths
}

pub(super) fn read() -> Devices {
    Devices {
        machine: machine::read(),
        chip: hardware::chip(),
        firmware: hardware::firmware(),
        cards: hardware::cards(),
        drives: hardware::drives(),
        panels: hardware::panels(),
        adapters: hardware::adapters(),
        sounds: hardware::sounds(),
    }
}

/// What kind of computer it is, and its name if it was sold as a whole.
pub(super) fn computer(win: &Window, firmware: &Firmware) -> String {
    let case = firmware.case.map(|case| match case {
        Case::Desktop => win.tr("Desktop computer", "Настільний комп’ютер"),
        Case::Mini => win.tr("Mini computer", "Мінікомп’ютер"),
        Case::AllInOne => win.tr("All-in-one computer", "Моноблок"),
        Case::Laptop => win.tr("Laptop", "Ноутбук"),
        Case::Tablet => win.tr("Tablet", "Планшет"),
        Case::Server => win.tr("Server", "Сервер"),
    });
    let parts = firmware.model.clone().into_iter();
    let parts = parts.chain(case.map(str::to_owned));
    parts.collect::<Vec<_>>().join("   ·   ")
}

/// Collects what is known. An unknown value leaves no place behind.
struct Sheet<'a> {
    win: &'a Window,
    facts: Vec<Fact>,
}

impl Sheet<'_> {
    fn add(&mut self, (en, uk): Caption, value: Option<String>) {
        self.facts.extend(value.map(|value| Fact {
            name: self.win.tr(en, uk),
            value,
            warns: false,
        }));
    }

    /// `best` is more than it does now, so something may be set up wrong.
    fn part_of(&mut self, name: Caption, now: Option<String>, best: Option<u32>, unit: Caption) {
        let unit = self.win.tr(unit.0, unit.1);
        let of = self.win.tr("of", "із");
        self.facts.extend(now.map(|now| Fact {
            name: self.win.tr(name.0, name.1),
            value: match best {
                Some(best) => format!("{now} {of} {best} {unit}"),
                None => format!("{now} {unit}"),
            },
            warns: best.is_some(),
        }));
    }

    fn driver(&mut self, driver: &Driver) {
        self.add(("Driver", "Драйвер"), driver.version.clone());
        let date = driver
            .date
            .map(|date| clock::full_date(date, self.win.uk()));
        self.add(("Driver date", "Дата драйвера"), date);
    }
}

fn processor(sheet: &mut Sheet, d: &Devices) -> Option<String> {
    let win = sheet.win;
    let threads = d.machine.logical_processors;
    let speed = d.chip.megahertz.map(|n| {
        // Windows measures it, so 3.8 GHz can be 3793 MHz.
        let value = (f64::from(n) / 50.0).round() / 20.0;
        let text = format!("{value} {}", win.tr("GHz", "ГГц"));
        amount(win.uk(), text)
    });
    let cache = |bytes: u64| {
        let megabytes = format!("{} {}", bytes as f64 / 1_048_576.0, win.tr("MB", "МБ"));
        (bytes > 0).then(|| amount(win.uk(), megabytes))
    };
    let [second, third] = d.chip.caches.map(cache);
    let cores = d.chip.cores.map(|n| n.to_string());
    sheet.add(("Cores", "Ядра"), cores);
    sheet.add(("Threads", "Потоки"), Some(threads.to_string()));
    sheet.add(("Base speed", "Базова частота"), speed);
    sheet.add(("L2 cache", "Кеш L2"), second);
    sheet.add(("L3 cache", "Кеш L3"), third);
    sheet.add(("Socket", "Роз’єм"), d.firmware.socket.clone());
    d.machine.processor.clone()
}

/// The text that all of them share.
fn common<T: PartialEq>(mut all: impl Iterator<Item = T>) -> Option<T> {
    let first = all.next()?;
    all.all(|next| next == first).then_some(first)
}

fn memory(sheet: &mut Sheet, d: &Devices) -> Option<String> {
    let win = sheet.win;
    let sticks: Vec<&Stick> = d.firmware.slots.iter().flatten().collect();
    let all = || sticks.iter().map(|stick| &stick.module);
    let installed = d.machine.installed_memory;
    sheet.add(
        ("Installed", "Встановлено"),
        installed.map(|n| capacity(win, n)),
    );
    // Different modules run at the speed of the slowest one. They could run
    // faster only if every one of them can.
    let speed = all().filter_map(|m| m.speed).min();
    let rated = sticks.iter().map(|stick| stick.rated).min().flatten();
    sheet.part_of(
        ("Speed", "Швидкість"),
        speed.map(|n| n.to_string()),
        rated.map(u32::from),
        ("MT/s", "МТ/с"),
    );
    let kind = common(all().map(|m| (m.kind, m.form))).map(|(kind, form)| {
        let words: Vec<_> = kind.into_iter().chain(form).collect();
        words.join(" ")
    });
    sheet.add(("Type", "Тип"), kind.filter(|kind| !kind.is_empty()));
    let modules = match common(all().map(|m| m.size)) {
        Some(size) => format!("{} × {}", sticks.len(), capacity(win, size)),
        None => {
            let sizes: Vec<_> = all().map(|m| capacity(win, m.size)).collect();
            sizes.join(" + ")
        }
    };
    sheet.add(
        ("Modules", "Модулі"),
        (!sticks.is_empty()).then_some(modules),
    );
    let slots = format!(
        "{} {} {}",
        sticks.len(),
        win.tr("of", "із"),
        d.firmware.slots.len()
    );
    sheet.add(
        ("Slots in use", "Зайнято гнізд"),
        (!sticks.is_empty()).then_some(slots),
    );
    let mut names: Vec<String> = Vec::new();
    for stick in sticks {
        let words = stick.module.maker.iter().chain(&stick.part);
        let name = words.cloned().collect::<Vec<_>>().join(" ");
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
    }
    (!names.is_empty()).then(|| names.join(", "))
}

fn graphics(sheet: &mut Sheet, card: &Card) -> Option<String> {
    let win = sheet.win;
    let size = |bytes| (bytes > 0).then(|| capacity(win, bytes));
    sheet.add(
        ("Dedicated memory", "Власна пам’ять"),
        size(card.gpu.memory),
    );
    sheet.add(("Shared memory", "Спільна пам’ять"), size(card.shared));
    sheet.driver(&card.driver);
    Some(card.gpu.name.clone())
}

/// "PCIe 4.0 ×4", and what the device could do if the slot gives less.
fn lanes(win: &Window, link: &Link) -> String {
    // The number of a version keeps its point in both languages.
    let text = |generation, lanes| format!("{generation}.0 ×{lanes}");
    let now = text(link.generation, link.lanes);
    match link.most {
        Some((generation, lanes)) if (generation, lanes) > (link.generation, link.lanes) => {
            let of = win.tr("of", "із");
            format!("PCIe {now} {of} {}", text(generation, lanes))
        }
        _ => format!("PCIe {now}"),
    }
}

fn storage(sheet: &mut Sheet, drive: &Drive) -> Option<String> {
    let win = sheet.win;
    let size = drive.disk.size.map(|n| capacity(win, n));
    sheet.add(("Capacity", "Обсяг"), size);
    let kind = drive.turns.map(|turns| match turns {
        true => win.tr("Hard disk", "Жорсткий диск"),
        false => "SSD",
    });
    sheet.add(("Type", "Тип"), kind.map(str::to_owned));
    let bus = drive.disk.bus.map(str::to_owned).into_iter();
    let link = drive.link.as_ref().map(|link| lanes(win, link));
    let bus = bus.chain(link).collect::<Vec<_>>().join(", ");
    sheet.add(
        ("Connection", "Під’єднання"),
        (!bus.is_empty()).then_some(bus),
    );
    sheet.add(
        ("Volumes", "Томи"),
        (!drive.letters.is_empty()).then(|| drive.letters.join(", ")),
    );
    sheet.add(("Firmware", "Мікропрограма"), drive.firmware.clone());
    drive.disk.model.clone()
}

fn board(sheet: &mut Sheet, d: &Devices) -> Option<String> {
    let win = sheet.win;
    sheet.add(("BIOS", "BIOS"), d.machine.firmware.clone());
    let date = d.firmware.date.map(|date| clock::full_date(date, win.uk()));
    sheet.add(("BIOS date", "Дата BIOS"), date);
    let limit = d.firmware.limit.map(|n| capacity(win, n));
    sheet.add(("Maximum memory", "Найбільше пам’яті"), limit);
    d.machine.board.clone()
}

/// "10-bit".
fn bits(win: &Window, n: u32) -> String {
    let noun = win.noun(n.into(), ["bit"; 2], ["біт", "біти", "біт"]);
    let space = win.tr("-", " ");
    format!("{n}{space}{noun}")
}

fn display(sheet: &mut Sheet, panel: &Panel) -> Option<String> {
    let win = sheet.win;
    let screen = &panel.screen;
    sheet.add(
        ("Resolution", "Роздільність"),
        Some(format!("{} × {}", screen.width, screen.height)),
    );
    sheet.part_of(
        ("Refresh rate", "Частота оновлення"),
        Some(format!("{:.0}", screen.hertz)),
        panel.fastest,
        ("Hz", "Гц"),
    );
    let inches = panel.inches.map(|n| format!("{n:.1}″"));
    sheet.add(
        ("Size", "Діагональ"),
        inches.map(|text| amount(win.uk(), text)),
    );
    let plug = panel.plug.map(|plug| match plug {
        Plug::BuiltIn => win.tr("Built in", "Внутрішнє"),
        Plug::DisplayPort => "DisplayPort",
        Plug::Hdmi => "HDMI",
        Plug::Dvi => "DVI",
        Plug::Vga => "VGA",
        Plug::Wireless => win.tr("Wireless", "Бездротове"),
        Plug::Usb => "USB",
    });
    sheet.add(("Connection", "Під’єднання"), plug.map(str::to_owned));
    sheet.add(("Scale", "Масштаб"), panel.scale.map(|n| format!("{n}%")));
    let color = panel.bits.map(|n| {
        let hdr = match panel.hdr {
            Some(true) => win.tr(", HDR on", ", HDR увімкнено"),
            Some(false) => win.tr(", HDR off", ", HDR вимкнено"),
            None => "",
        };
        format!("{}{hdr}", bits(win, n))
    });
    sheet.add(("Color", "Колір"), color);
    screen.name.clone()
}

fn network(sheet: &mut Sheet, adapter: &Adapter) -> Option<String> {
    let win = sheet.win;
    match adapter.state.map(|state| state.speed) {
        Some(Some(speed)) => {
            let speed = performance::bits(win, speed as f64);
            sheet.add(("Link speed", "Швидкість каналу"), Some(speed));
        }
        Some(None) => {
            let state = win.tr("Not connected", "Не під’єднано").into();
            sheet.add(("Connection", "З’єднання"), Some(state));
        }
        None => {}
    }
    let device = &adapter.device;
    sheet.driver(&device.driver);
    let bus = device.link.as_ref().map(|link| lanes(win, link));
    let bus = bus.or_else(|| (device.bus == "USB").then(|| device.bus.clone()));
    sheet.add(("Bus", "Шина"), bus);
    Some(device.name.clone())
}

fn sound(sheet: &mut Sheet, sound: &Sound) -> Option<String> {
    let win = sheet.win;
    let output = sound.output.clone().map(|name| match sound.usual {
        true => format!("{name}{}", win.tr(", default", ", основний")),
        false => name,
    });
    sheet.add(("Output", "Вихід"), output);
    let format = sound.format.map(|f| {
        let channels = match f.channels {
            1 => win.tr("mono", "моно").into(),
            2 => win.tr("stereo", "стерео").into(),
            n => {
                let forms = ["канал", "канали", "каналів"];
                format!("{n} {}", win.noun(n.into(), ["channels"; 2], forms))
            }
        };
        let speed = f64::from(f.hertz) / 1000.0;
        let speed = amount(win.uk(), format!("{speed} {}", win.tr("kHz", "кГц")));
        format!("{speed}, {}, {channels}", bits(win, f.bits.into()))
    });
    sheet.add(("Format", "Формат"), format);
    sheet.driver(&sound.driver);
    Some(sound.name.clone())
}

/// A number stays on the line of its unit.
fn whole(value: &str) -> String {
    let mut before = ' ';
    let mut letters = value.chars().peekable();
    let mut out = String::with_capacity(value.len());
    while let Some(c) = letters.next() {
        let unit = letters.peek().is_some_and(|next| next.is_alphabetic());
        out.push(match c {
            ' ' if before.is_ascii_digit() && unit => '\u{a0}',
            c => c,
        });
        before = c;
    }
    out
}

pub(super) fn lines(win: &Window, d: &Devices) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut add = |part: Part,
                   counter: Option<Counter>,
                   about: &dyn Fn(&mut Sheet) -> Option<String>| {
        let mut sheet = Sheet {
            win,
            facts: Vec::new(),
        };
        let kind = part.name(win);
        let name = about(&mut sheet).map(tidy);
        let facts = sheet.facts;
        let mut cells = vec![Cell::Text(match &name {
            Some(name) => format!("{kind}: {name}"),
            None => kind.into(),
        })];
        let text = |fact: &Fact| {
            // Only high contrast shows the words of a cell, in several lines.
            let value = match controls::high_contrast() {
                true => whole(&fact.value),
                false => fact.value.clone(),
            };
            Cell::Text(format!("{}: {value}", fact.name))
        };
        cells.extend(facts.iter().map(text));
        cells.resize(FACTS + 1, Cell::Text(String::new()));
        let page = part.page(counter.as_ref()).map(|page| page.title());
        let page = page.map_or("", |(en, uk)| win.tr(en, uk));
        cells.push(Cell::Text(page.into()));
        lines.push(Line {
            key: format!("{}\n{kind}", lines.len()),
            cells,
            subject: Subject::Part(
                part,
                Rc::new(Spec {
                    kind,
                    // The kind alone is all that is known about it.
                    name: name.unwrap_or_else(|| win.tr("Unknown model", "Невідома модель").into()),
                    facts,
                }),
                counter,
            ),
        });
    };
    add(Part::Processor, None, &|sheet| processor(sheet, d));
    for card in &d.cards {
        add(Part::Graphics, None, &|sheet| graphics(sheet, card));
    }
    add(Part::Memory, None, &|sheet| memory(sheet, d));
    for drive in &d.drives {
        let counter = Counter::Disk(drive.disk.number);
        add(Part::Disk, Some(counter), &|sheet| storage(sheet, drive));
    }
    add(Part::Board, None, &|sheet| board(sheet, d));
    for panel in &d.panels {
        add(Part::Screen, None, &|sheet| display(sheet, panel));
    }
    for adapter in &d.adapters {
        let wireless = adapter.state.and_then(|state| state.wireless);
        // Without a link there is nothing to measure.
        let linked = adapter.state.is_some_and(|state| state.speed.is_some());
        let counter = linked.then(|| Counter::Adapter(adapter.device.name.clone()));
        let about = |sheet: &mut Sheet| network(sheet, adapter);
        add(Part::Network(wireless), counter, &about);
    }
    for device in &d.sounds {
        add(Part::Sound, None, &|sheet| sound(sheet, device));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use new_win::native::hardware::{Installed, Module, Screen, State};

    fn stick(size: u64, speed: u16, rated: Option<u16>) -> Option<Stick> {
        Some(Stick {
            module: Module {
                maker: Some("Kingston".into()),
                kind: Some("DDR5"),
                form: Some("DIMM"),
                size: size << 30,
                speed: Some(speed),
            },
            part: None,
            rated,
        })
    }

    #[test]
    fn unknown_facts_leave_no_place_and_a_slower_part_is_named() -> Result<()> {
        let win = Window::isolated(Surface::Manager)?;
        let mut d = Devices::default();
        d.machine.logical_processors = 16;
        d.firmware.slots = vec![
            stick(16, 4800, Some(6000)),
            None,
            stick(8, 4800, Some(6400)),
        ];
        d.panels = vec![Panel {
            screen: Screen {
                name: None,
                width: 2560,
                height: 1440,
                hertz: 59.94,
            },
            inches: None,
            plug: Some(Plug::Hdmi),
            scale: None,
            bits: None,
            hdr: None,
            fastest: Some(240),
        }];
        let lines = lines(&win, &d);
        let facts = |n: usize| {
            let Subject::Part(_, spec, _) = &lines[n].subject else {
                panic!("line {n}")
            };
            let fact = |f: &Fact| (f.name, f.value.clone(), f.warns);
            spec.facts.iter().map(fact).collect::<Vec<_>>()
        };
        let known = |name, value: &str, warns| (name, value.to_owned(), warns);
        assert_eq!(facts(0), [known("Threads", "16", false)]);
        assert_eq!(
            facts(1),
            [
                known("Speed", "4800 of 6000 MT/s", true),
                known("Type", "DDR5 DIMM", false),
                known("Modules", "16 GB + 8 GB", false),
                known("Slots in use", "2 of 3", false),
            ]
        );
        assert_eq!(facts(2), []);
        assert_eq!(
            facts(3),
            [
                known("Resolution", "2560 × 1440", false),
                known("Refresh rate", "60 of 240 Hz", true),
                known("Connection", "HDMI", false),
            ]
        );
        assert_eq!(lines[3].cells[0], Cell::Text("Display".into()));
        // One module is at its limit, so all of them are.
        d.firmware.slots.push(stick(8, 4800, None));
        let mut slower = super::lines(&win, &d);
        assert_eq!(slower[1].cells[1], Cell::Text("Speed: 4800 MT/s".into()));
        // People type another space than the one that keeps a unit in its line.
        slower[1].cells[1] = Cell::Text("Обсяг: 32\u{a0}ГБ".into());
        assert!(slower[1].found(Hardware, "32 гб", &Model::default()));
        for line in &lines {
            assert_eq!(line.cells.len(), Hardware.columns().0.len());
            assert!(line.cells.iter().all(|cell| cell.shown() != "—"));
        }
        Ok(())
    }

    #[test]
    fn a_line_leads_to_its_own_counter() {
        let own = Counter::Disk(1);
        assert_eq!(
            ["1 E:", "1", "10 F:", "0 C: D:"].map(|n| own.is(n)),
            [true, true, false, false]
        );
        let own = Counter::Adapter("Intel(R) Ethernet #2".into());
        assert!(own.is("Intel[R] Ethernet _2") && !own.is("Intel[R] Ethernet"));
        assert_eq!(whole("60 of 240 Hz, 2 × 16 GB"), {
            "60\u{a0}of 240\u{a0}Hz, 2 × 16\u{a0}GB"
        });
    }

    #[test]
    fn a_copy_has_every_fact_and_a_narrow_window_the_first_ones() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        let adapter = Adapter {
            device: Installed {
                name: "Intel(R) Ethernet".into(),
                bus: "PCI".into(),
                link: Some(Link {
                    generation: 2,
                    lanes: 1,
                    most: Some((3, 1)),
                }),
                driver: Driver {
                    version: Some("2.1.5.7".into()),
                    date: None,
                },
            },
            state: Some(State {
                wireless: Some(false),
                speed: Some(2_500_000_000),
            }),
        };
        let mut idle = adapter.clone();
        idle.state = idle.state.map(|state| State {
            speed: None,
            ..state
        });
        let d = Devices {
            adapters: vec![idle, adapter],
            ..Default::default()
        };
        m.open_section(&win, Hardware);
        m.section_read(&win, Hardware, Ok(Data::Hardware(Box::new(d))));
        let text = m.section_text(Hardware);
        let line = "Ethernet: Intel Ethernet  ·  Link speed: 2.5 Gbps  ·  \
                    Driver: 2.1.5.7  ·  Bus: PCIe 2.0 ×1 of 3.0 ×1";
        assert_eq!(text.lines().last(), Some(line));
        // The page that measures it. Nothing does without a link.
        let lines = &m.sections.pages[Hardware as usize].lines;
        let pages = lines.iter().rev().take(2).map(|l| l.cells.last());
        let pages: Vec<_> = pages.map(|cell| cell.unwrap().shown()).collect();
        assert_eq!(pages, ["Network", ""]);
        for (width, shown) in [(590, 2), (676, 2), (1010, 4), (1610, FACTS)] {
            let widths = widths(width);
            assert_eq!(widths.iter().sum::<i32>(), width);
            let facts = &widths[1..=FACTS];
            assert_eq!(facts.iter().filter(|w| **w > 0).count(), shown, "{width}");
            // Every value has room for a date and the version of a driver.
            assert!(facts.iter().all(|w| *w == 0 || *w >= 130), "{widths:?}");
        }
        Ok(())
    }
}
