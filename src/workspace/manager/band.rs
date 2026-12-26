//! The last minute of the network or of the disks above the table of its page.
//! A smaller window shows the table alone.
use super::{
    performance::{FIRST as CHART, Resource, SECOND as FACTS},
    sections::Section,
    settings::BELOW,
    *,
};
use crate::theme::sign;
use crate::workspace::{
    chrome::Area,
    controls::{
        Button,
        sheet::{Sheet, beside::Beside},
    },
    window::Menu,
};
use std::net::IpAddr;

pub(super) fn resource(section: Section) -> Option<Resource> {
    match section {
        Section::Network => Some(Resource::Network),
        Section::Storage => Some(Resource::Disk),
        _ => None,
    }
}

/// What the page measures, if the window has room to show it.
pub(super) fn shown(section: Section, a: &Area) -> Option<Resource> {
    resource(section).filter(|_| a.width >= 700 && a.h >= 680)
}

/// With the line and the heading over the table. A low window has more lines
/// of the table for it.
fn height(a: &Area) -> i32 {
    if a.h >= 840 { 333 } else { 284 }
}

/// Where the right part of the page begins.
pub(super) fn side(a: &Area) -> i32 {
    a.x + a.width - 21 - (a.width * 33 / 100).clamp(260, 438)
}

pub(super) fn belongs(id: u16) -> bool {
    matches!(id, CHART | FACTS)
}

/// A disk by its number, an adapter by its kind. The menu has whole names.
fn short(win: &Window, resource: Resource, name: &str) -> String {
    if resource == Resource::Disk {
        let number = name.split(' ').next().unwrap_or_default();
        return format!("{} {number}", win.tr("Disk", "Диск"));
    }
    let kinds = ["Wi-Fi", "Ethernet", "Bluetooth"];
    let kind = kinds.into_iter().find(|kind| name.contains(kind));
    kind.unwrap_or(win.tr("Adapter", "Адаптер")).into()
}

impl Manager {
    /// The button for the device of the chart, where there are several.
    pub(super) fn device_label(&self, win: &Window, section: Section) -> Option<String> {
        let resource = shown(section, &win.area(640))?;
        let several = self.performance.choices(resource).len() > 1;
        let main = self.performance.main_device(resource).filter(|_| several);
        Some(short(win, resource, &main?))
    }

    pub(super) fn choose_device(&mut self, win: &Window, section: Section, button: u16) {
        let Some(resource) = resource(section) else {
            return;
        };
        let names = self.performance.choices(resource);
        let main = self.performance.main_device(resource);
        let mut menu = Menu::default();
        for (n, name) in (1..).zip(&names) {
            let label = match resource {
                // The letters of its volumes follow the number.
                Resource::Disk => format!("{} {name}", win.tr("Disk", "Диск")),
                _ => name.clone(),
            };
            menu.option(n, &label, Some(name) == main.as_ref(), true);
        }
        match menu.show(win, button) {
            Ok(choice) => {
                let name = usize::from(choice).checked_sub(1);
                if let Some(name) = name.and_then(|n| names.into_iter().nth(n)) {
                    self.performance.choose(resource, name);
                    self.show_device(win, section);
                }
            }
            Err(error) => win.error(&error.message()),
        }
    }

    fn show_device(&mut self, win: &Window, section: Section) {
        self.render_section(win, section);
        self.layout(win);
        self.render_band(win, section);
    }

    /// Returns the height that the table has to leave.
    pub(super) fn layout_band(&self, win: &Window, section: Section, a: &Area) -> i32 {
        if shown(section, a).is_none() {
            win.hide(CHART);
            win.hide(FACTS);
            return 0;
        }
        let (left, right) = (a.x + 22, a.x + a.width - 21);
        let (side, height) = (side(a), height(a));
        win.place(CHART, left - 6, 159, side - 23 - left, height - 84);
        win.place(FACTS, side, 160, right - side, height - 101);
        let line = 150 + height - 61;
        if section == Section::Storage {
            // The volumes go on below the facts, behind the same line.
            win.rule([left, line, side - 23 - left, 1]);
            let words = side + Beside::INDENT;
            win.rule([words, line, right - words - 1, 1]);
        } else {
            win.rule([left, line, right - left - 1, 1]);
            // A heading draws its words two pixels further.
            win.place(BELOW, left - 2, line + 21, right - left + 2, 32);
            let heading = win.tr("Connections and open ports", "З’єднання й відкриті порти");
            foot::draw(win, BELOW, heading.into(), Sheet::Title);
        }
        // It only repeats in words what the chart opens.
        win.enable(FACTS, false);
        height
    }

    pub(super) fn render_band(&self, win: &Window, section: Section) {
        let Some(resource) = shown(section, &win.area(640)) else {
            return;
        };
        let (chart, measured) = self.performance.device(win, resource);
        let beside = if resource == Resource::Network {
            self.connection(win, measured)
        } else {
            self.disk(win, measured)
        };
        let (en, uk) = resource.title();
        let title = win.tr(en, uk);
        let plots = chart.plots.iter();
        let now: Vec<_> = plots.map(|p| format!("{} {}", p.name, p.value)).collect();
        let minute = win.tr("last 60 seconds", "останні 60 секунд");
        let mut text = format!("{title}, {minute}: {}", now.join(", "));
        let board = &self.performance.board;
        board.show(vec![(CHART, chart)], self.performance.end(), None);
        if let Some((_, point)) = board.mark(win) {
            text += &format!(", {point}");
        }
        for (id, chart) in board.charts() {
            let chart = Button {
                chart: Some(chart),
                ..Default::default()
            };
            win.draw_button(id, &text, chart);
        }
        let mut text = beside.title.clone();
        if let Some((state, _)) = &beside.state {
            text += &format!(": {state}");
        }
        for (name, value) in &beside.facts {
            text += &format!(", {name} {value}");
        }
        foot::draw(win, FACTS, text, Sheet::Beside(beside));
    }

    /// Whether this computer reaches the internet, and by what.
    fn connection(&self, win: &Window, measured: Vec<(&'static str, String)>) -> Beside {
        let main = self.performance.main_device(Resource::Network);
        let around = main
            .as_deref()
            .and_then(|name| self.sections.around.iter().find(|a| a.adapter.is(name)));
        let linked = main
            .as_deref()
            .is_some_and(|name| self.performance.linked(name));
        let internet = around.and_then(|a| a.internet);
        let state = match internet {
            Some(true) => Some((win.tr("Connected", "Під’єднано"), sign::GOOD)),
            Some(false) => Some((win.tr("No internet", "Немає інтернету"), sign::WARNING)),
            // Nothing is claimed before the first reading.
            None if linked || main.is_none() => None,
            None => Some((win.tr("Not connected", "Не під’єднано"), sign::WARNING)),
        };
        let mut facts = Vec::new();
        // Without a link the addresses are only what the last one has left.
        let around = around.filter(|_| linked || internet.is_some());
        if let Some(adapter) = around.map(|a| &a.adapter) {
            // The older kind is the one that people compare and type.
            let first = |all: &[IpAddr]| {
                let best = all.iter().find(|ip| ip.is_ipv4()).or(all.first());
                best.map(ToString::to_string)
            };
            let [own, gateway, dns] =
                [&adapter.addresses, &adapter.gateways, &adapter.dns].map(|all| first(all));
            // A router at home is mostly both.
            let both = gateway.is_some() && gateway == dns;
            let some = [
                (win.tr("Address", "Адреса"), own),
                if both {
                    (win.tr("Gateway and DNS", "Шлюз і DNS"), gateway)
                } else {
                    (win.tr("Gateway", "Шлюз"), gateway)
                },
                ("DNS", dns.filter(|_| !both)),
            ];
            facts.extend(some.into_iter().filter_map(|(name, at)| Some((name, at?))));
        }
        facts.extend(measured);
        if let Some(bars) = around.and_then(|a| a.bars) {
            let name = win.tr("Wi-Fi signal", "Сигнал Wi-Fi");
            facts.push((name, format!("{bars} {} 4", win.tr("of", "з"))));
        }
        if let Some(moved) = around.and_then(|a| a.adapter.moved) {
            // Windows starts to count again with the adapter, which is mostly
            // but not always the start of the computer.
            let name = win.tr("Since the adapter started", "З увімкнення адаптера");
            let [down, up] = moved.map(|n| performance::size(win, n as f64));
            let sums = format!("↓ {down}   ↑ {up}");
            let a = win.area(640);
            let room = a.x + a.width - 21 - side(&a) - Beside::AROUND;
            // Half of the numbers would be worse than none.
            if foot::name_width(win, name) + 12 + foot::name_width(win, &sums) <= room {
                facts.push((name, sums));
            }
        }
        if let Some(name) = main {
            facts.push((win.tr("Adapter", "Адаптер"), sensors::brief(name)));
        }
        Beside {
            icon: Resource::Network.icon(),
            title: win.tr("Internet", "Інтернет").into(),
            state: state.map(|(words, color)| (words.into(), color)),
            share: None,
            facts,
        }
    }

    /// How the disk is, and what it does.
    fn disk(&self, win: &Window, measured: Vec<(&'static str, String)>) -> Beside {
        let main = self.performance.main_device(Resource::Disk);
        let name = main.as_deref().map(|name| short(win, Resource::Disk, name));
        let (health, known) = self.disk_facts(win, main);
        let share = health.as_ref().map(|h| h.2);
        let title = match health {
            Some(_) => win.tr("Disk health", "Стан диска").into(),
            None => name.unwrap_or_else(|| win.tr("Disk", "Диск").into()),
        };
        Beside {
            icon: Resource::Disk.icon(),
            title,
            state: health.map(|(words, color, _)| (words, color)),
            share,
            facts: measured.into_iter().chain(known).collect(),
        }
    }

    pub(super) fn open_resource(&mut self, win: &Window, section: Section) {
        self.open_section(win, Section::Performance);
        self.show_resource(win, resource(section));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use new_win::native::performance::{Network, Reading};

    #[test]
    fn several_adapters_offer_a_choice_that_ends_with_the_adapter() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 960)?;
        m.open_section(&win, Section::Network);
        let adapter = |name: &str, received, speed| Network {
            name: name.into(),
            received: Some(received),
            sent: Some(0.0),
            bits_per_second: Some(speed),
        };
        let wifi = adapter("Some Wi-Fi 7 Card", 500.0, 1e9);
        let unused = adapter("Slot _2", 0.0, 0.0);
        // Nothing has used the cable yet.
        let wired = adapter("Some Ethernet", 0.0, 1e9);
        let read = |m: &mut Manager, networks: Vec<Network>| {
            let networks = networks.clone();
            m.performance.take(Reading {
                networks,
                ..Default::default()
            });
            m.layout(&win);
            m.device_label(&win, Section::Network)
        };
        assert_eq!(read(&mut m, vec![wifi.clone(), unused.clone()]), None);
        assert!(!win.tab_stop(sections::ACTION));
        let both = vec![wifi.clone(), wired, unused.clone()];
        assert_eq!(read(&mut m, both.clone()).as_deref(), Some("Wi-Fi"));
        assert!(win.tab_stop(sections::ACTION));
        // The slot without traffic is not offered.
        let names = m.performance.choices(Resource::Network);
        assert_eq!(names, ["Some Wi-Fi 7 Card", "Some Ethernet"]);
        m.performance.choose(Resource::Network, names[1].clone());
        assert_eq!(read(&mut m, both).as_deref(), Some("Ethernet"));
        // The chosen one is unplugged.
        read(&mut m, vec![wifi, unused]);
        let main = m.performance.main_device(Resource::Network);
        assert_eq!(main.as_deref(), Some("Some Wi-Fi 7 Card"));
        assert!(m.performance.linked("Some Wi-Fi 7 Card"));
        assert!(!m.performance.linked("Slot _2"));
        Ok(())
    }

    #[test]
    fn the_panel_claims_nothing_before_a_reading_and_shows_no_address_without_a_link() -> Result<()>
    {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        win.resize_hidden(1584, 960)?;
        m.open_section(&win, Section::Network);
        let state = |m: &Manager| m.connection(&win, Vec::new()).state.map(|s| s.0);
        assert_eq!(state(&m), None);
        let around = |internet| sections::network::Around {
            adapter: new_win::native::adapters::Adapter {
                id: String::new(),
                luid: 0,
                name: "Cable".into(),
                addresses: vec![[192, 0, 2, 7].into()],
                gateways: Vec::new(),
                dns: Vec::new(),
                moved: None,
            },
            bars: None,
            internet,
        };
        let mut read = |speed, internet| {
            let cable = Network {
                name: "Cable".into(),
                bits_per_second: Some(speed),
                ..Default::default()
            };
            m.performance.take(Reading {
                networks: vec![cable],
                ..Default::default()
            });
            m.sections.around = vec![around(internet)];
            let beside = m.connection(&win, Vec::new());
            let names: Vec<_> = beside.facts.iter().map(|f| f.0).collect();
            (beside.state.map(|s| s.0), names)
        };
        let words = |text: &str| Some(text.to_owned());
        let (state, facts) = read(0.0, None);
        assert_eq!((state, facts), (words("Not connected"), vec!["Adapter"]));
        let (state, facts) = read(1e9, Some(false));
        assert_eq!(state, words("No internet"));
        assert_eq!(facts, ["Address", "Adapter"]);
        assert_eq!(read(1e9, Some(true)).0, words("Connected"));
        assert_eq!(read(1e9, None).0, None);
        // A router at home answers for names too, and Windows counts the bytes.
        let router = vec![[192, 0, 2, 1].into()];
        let adapter = &mut m.sections.around[0].adapter;
        (adapter.gateways, adapter.dns) = (router.clone(), router);
        adapter.moved = Some([3 << 30, 512 << 20]);
        let facts = |m: &Manager| m.connection(&win, Vec::new()).facts;
        let shown = facts(&m);
        let names: Vec<_> = shown.iter().map(|f| f.0).collect();
        let total = "Since the adapter started";
        assert_eq!(names, ["Address", "Gateway and DNS", total, "Adapter"]);
        assert_eq!(shown[2].1, "↓ 3 GB   ↑ 512 MB");
        // A narrow panel leaves the line out before it cuts the numbers.
        win.resize_hidden(720, 960)?;
        assert!(facts(&m).iter().all(|f| f.0 != total));
        Ok(())
    }

    #[test]
    fn the_last_minute_stands_over_the_table_only_in_a_large_window() -> Result<()> {
        let mut win = Window::isolated(Surface::Manager)?;
        let mut m = Manager::new(&mut win)?;
        for section in [Section::Network, Section::Storage] {
            win.resize_hidden(1584, 960)?;
            m.open_section(&win, section);
            let [_, y, _, h] = win.placed(CHART).unwrap();
            let [_, top, _, _] = win.placed(section.list()).unwrap();
            assert!(y + h <= top);
            assert!(win.tab_stop(CHART) && !win.tab_stop(FACTS));
            assert!(!win.value(CHART).is_empty());
            // F6 leads to the chart and then to the table below it.
            let next = |id| view::section_target(&win, id, false);
            assert_eq!(next(sections::ACTION), CHART);
            assert!([section.list(), activity::LIST].contains(&next(CHART)));
            win.resize_hidden(900, 600)?;
            m.layout(&win);
            assert!(win.placed(CHART).is_none() && win.placed(FACTS).is_none());
            let [_, first, _, _] = win.placed(section.list()).unwrap();
            // The volumes have a heading.
            assert_eq!(
                first,
                if section == Section::Storage {
                    190
                } else {
                    150
                }
            );
            win.resize_hidden(1584, 960)?;
            m.layout(&win);
            m.event(&win, Event::Button(CHART))?;
            assert_eq!(m.sections.shown, Some(Section::Performance));
            assert!(win.tab_stop(CHART) && !win.tab_stop(FACTS));
            m.show_resource(&win, None);
            assert!(win.tab_stop(FACTS));
        }
        Ok(())
    }
}
