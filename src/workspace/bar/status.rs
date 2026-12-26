use super::{quick::signal, *};
use new_win::{
    native::{
        camera, clock, desktops as native, input,
        quick::{self, Network},
    },
    start::timer,
    taskbar::audio::Level,
};

/// Between two questions about something that changes without a word.
const OFTEN: Duration = Duration::from_secs(4);
/// The same where Windows tells about a change, to be on the safe side.
const SELDOM: Duration = Duration::from_secs(30);

#[derive(Default)]
pub(super) struct Status {
    pub clock: String,
    pub date: String,
    pub language: String,
    pub today: Option<new_win::taskbar::calendar::Date>,
    pub locale: Option<input::Layout>,
    /// The last window outside of the bar that receives text.
    pub typing: Option<input::Focus>,
    pub switching: Option<language::Switching>,
    /// The number and the given name of the current desktop.
    pub desktop: Option<(usize, String)>,
    /// `None` until Windows answers. The one with internet comes first.
    pub networks: Option<Vec<Network>>,
    asked: Option<Instant>,
    /// `None` until Windows answers, then `None` inside without an output.
    pub sound: Option<Option<Level>>,
    /// The programs that listen to a microphone and that use a camera.
    pub listening: Vec<String>,
    pub watching: Vec<String>,
    /// When they were last asked for.
    seen: Option<Instant>,
    pub timer: Option<Timer>,
}

/// Comes with every second of a timer.
pub(super) const COUNT: usize = 17;

/// A countdown. After its end it stays until somebody clicks it.
pub(super) struct Timer {
    end: Instant,
    label: String,
    pub rang: bool,
}

impl Status {
    pub fn refresh(&mut self, win: &Window) -> bool {
        let mut changed = false;
        if let Some(reading) = clock::local(win.uk())
            && (self.clock != reading.clock
                || self.date != reading.date
                || self.today != Some(reading.today))
        {
            self.clock = reading.clock;
            self.date = reading.date;
            self.today = Some(reading.today);
            changed = true;
        }
        let paused = input::paused();
        if !paused {
            self.typing = input::Focus::current();
        }
        let layout = self.typing.and_then(input::Focus::now);
        let layout = layout.or_else(|| if paused { None } else { input::front() });
        changed | self.show_layout(layout)
    }

    /// The way to the network, and whether it does not reach the internet.
    pub fn network(&self) -> (&'static str, bool) {
        match self.networks.as_deref() {
            None => ("\u{e701}", false),
            Some([]) => ("\u{f384}", false),
            Some([n, ..]) if n.wireless => (signal(n.bars.unwrap_or(4)), !n.internet),
            Some([n, ..]) => ("\u{e839}", !n.internet),
        }
    }

    pub fn speaker(&self) -> &'static str {
        match self.sound {
            None => "\u{e767}",
            Some(None) => "\u{e74f}",
            Some(Some(level)) => sound::speaker(level),
        }
    }

    /// Between two windows there is no layout, and the last one stays.
    fn show_layout(&mut self, layout: Option<input::Layout>) -> bool {
        let next = layout.or(self.locale).unwrap_or_else(input::Layout::own);
        let changed = self.locale != Some(next);
        if changed {
            self.locale = Some(next);
            self.language = next.label();
        }
        changed
    }
}

pub(super) fn id(role: Role) -> u16 {
    match role {
        Role::Start => START,
        Role::More => MORE,
        Role::App(n) => FIRST + n as u16,
        Role::Desktops => DESKTOPS,
        Role::Cpu => CPU,
        Role::Gpu => GPU,
        Role::Icon(n) => ICONS + n as u16,
        Role::Tray => TRAY,
        Role::Timer => TIMER,
        Role::Microphone => MICROPHONE,
        Role::Camera => CAMERA,
        Role::Language => LANGUAGE,
        Role::Network => NETWORK,
        Role::Audio => AUDIO,
        Role::Clock => CLOCK,
        Role::Notifications => NOTIFICATIONS,
        Role::Edge => EDGE,
        Role::Status => STATUS,
        Role::Rest => REST,
    }
}

impl Bar {
    /// Asks for the desktop after another window comes to front, and after a
    /// change that moves no focus.
    pub(super) fn name_desktop(&mut self) {
        if self.layout.find(Role::Desktops).is_none() {
            return;
        }
        let changes = native::changes();
        let pause = if changes.is_some() { SELDOM } else { OFTEN };
        let now = (unsafe { GetForegroundWindow().0 as usize }, changes);
        let same = |(when, then)| then == now && Instant::elapsed(&when) < pause;
        if !self.named.is_some_and(same) {
            self.named = Some((Instant::now(), now));
            self.jobs
                .submit(|| Reply::DesktopName(native::current().ok()));
        }
    }

    pub(super) fn name_network(&mut self) {
        let known = self.status.networks.as_deref().unwrap_or_default();
        let due = self.status.asked.is_none_or(|when| {
            let same = quick::networks_same(when) && known.iter().all(|n| !n.wireless);
            when.elapsed() >= if same { SELDOM } else { OFTEN }
        });
        if due && self.layout.find(Role::Network).is_some() {
            self.status.asked = Some(Instant::now());
            self.jobs
                .submit(|| Reply::Networks(quick::networks_again().unwrap_or_default()));
        }
    }

    pub(super) fn network_named(&mut self, win: &Window, networks: Vec<Network>) {
        if self.status.networks.as_ref() != Some(&networks) {
            self.status.networks = Some(networks);
            if let Some(slot) = self.layout.find(Role::Network) {
                self.system_button(win, &slot)
            }
        }
    }

    pub(super) fn sound_heard(&mut self, win: &Window, level: Option<Level>) {
        if self.status.sound.replace(level) != Some(level)
            && let Some(slot) = self.layout.find(Role::Audio)
        {
            self.system_button(win, &slot);
            self.renew_hint(win);
        }
    }

    pub(super) fn listeners_changed(&mut self, win: &Window, programs: Vec<String>) {
        self.status.listening = programs;
        self.reword(win, &[Role::Microphone]);
    }

    /// Windows tells when a camera is taken or given back, but not when the
    /// program that has it was ended by force.
    pub(super) fn name_viewers(&mut self) {
        let Some(watch) = &self.camera else {
            return;
        };
        let told = watch.changed();
        let due = match self.status.seen {
            None => true,
            Some(when) => !self.status.watching.is_empty() && when.elapsed() >= OFTEN,
        };
        if told || due {
            self.status.seen = Some(Instant::now());
            self.jobs.submit(|| Reply::Viewers(camera::viewers()));
        }
    }

    pub(super) fn viewers_changed(&mut self, win: &Window, programs: Vec<String>) {
        if self.status.watching != programs {
            self.status.watching = programs;
            self.reword(win, &[Role::Camera]);
        }
    }

    pub(super) fn count_down(&mut self, win: &Window, seconds: u32) {
        if (1..=timer::LONGEST).contains(&seconds) {
            self.status.timer = Some(Timer {
                end: Instant::now() + Duration::from_secs(seconds.into()),
                label: String::new(),
                rang: false,
            });
            self.renew_timer(win);
        }
    }

    pub(super) fn end_timer(&mut self, win: &Window) {
        self.status.timer = None;
        win.stop_timer(COUNT);
        self.reword(win, &[]);
    }

    /// Shows the next second, and rings after the last one.
    pub(super) fn renew_timer(&mut self, win: &Window) {
        let Some(timer) = &mut self.status.timer else {
            return;
        };
        let left = timer.end.saturating_duration_since(Instant::now());
        // The last second is over only at its end.
        let label = timer::left(left.as_millis().div_ceil(1000) as u64);
        let rings = left.is_zero() && !timer.rang;
        if left.is_zero() {
            win.stop_timer(COUNT);
        } else {
            win.timer(COUNT, left.subsec_millis() + 1);
        }
        if !rings && timer.label == label {
            return;
        }
        timer.label = label;
        timer.rang |= rings;
        if rings {
            // A bar that hides itself shows what rings.
            self.visibility.request(Instant::now());
            if !cfg!(test) {
                new_win::native::audio::ring();
            }
        }
        self.reword(win, &[Role::Timer]);
    }

    pub(super) fn desktop_named(&mut self, win: &Window, desktop: Option<(usize, String)>) {
        if self.status.desktop != desktop {
            self.status.desktop = desktop;
            self.reword(win, &[Role::Desktops]);
        }
    }

    /// The widths of the words on the bar. Every digit counts as a zero, so
    /// that nothing moves with each minute.
    pub(super) fn words(&self, win: &Window) -> Words {
        let desktop = desktops::short(win, self.status.desktop.as_ref());
        let zeros = |text: &str| -> String {
            let zero = |c: char| if c.is_ascii_digit() { '0' } else { c };
            text.chars().map(zero).collect()
        };
        let (time, date) = (zeros(&self.status.clock), zeros(&self.status.date));
        let timer = self.status.timer.as_ref().map(|t| zeros(&t.label));
        let bell = self.known.notifies();
        crate::workspace::controls::themed(|t, dpi, _| {
            let width = |font, text: &str| {
                // Without Direct2D the words still need a place.
                let guess = 8 * text.chars().count() as i32;
                crate::ink::measure(font, text)
                    .map_or(guess, |(w, _)| (w * 96 + dpi as i32 - 1) / dpi as i32)
            };
            Words {
                desktop: width(t.small, &desktop),
                time: width(t.caption, &time),
                date: width(t.hint, &date),
                load: width(t.small, &win.percent("00")),
                timer: timer.as_ref().map_or(0, |label| width(t.small, label)),
                microphone: !self.status.listening.is_empty(),
                camera: !self.status.watching.is_empty(),
                bell,
            }
        })
    }

    /// Shows new words on these buttons, and moves the others if that is needed.
    pub(super) fn reword(&mut self, win: &Window, roles: &[Role]) {
        if self.words != self.words(win) {
            return self.layout(win);
        }
        for &role in roles {
            if let Some(slot) = self.layout.find(role) {
                self.system_button(win, &slot)
            }
        }
    }

    pub(super) fn system_button(&self, win: &Window, slot: &Slot) {
        if let Role::Icon(n) = slot.role {
            return self.icon_button(win, id(slot.role), n);
        }
        let tr = |en, uk| win.tr(en, uk);
        let desktop = desktops::short(win, self.status.desktop.as_ref());
        let networks = self.status.networks.as_deref();
        let network = networks.and_then(|n| n.first());
        let state = match (networks, network) {
            (None, _) => String::new(),
            (_, Some(n)) if n.internet => format!(" · {}", n.name),
            (_, Some(n)) => {
                let reason = tr("no internet", "немає інтернету");
                format!(" · {} · {reason}", n.name)
            }
            (_, None) => format!(" · {}", tr("Not connected", "Не під’єднано")),
        };
        let load = self.loads.text(win, slot.role);
        let (label, name) = match slot.role {
            Role::Cpu | Role::Gpu => (load.0.as_str(), load.1.as_str()),
            Role::Start => ("", tr("Start", "Пуск")),
            Role::Desktops => (
                desktop.as_str(),
                tr("Desktops · Win+Tab", "Робочі столи · Win+Tab"),
            ),
            Role::More => ("…", tr("More apps and windows", "Інші програми й вікна")),
            Role::Tray => (
                "\u{e70e}",
                if self.icons_ready() {
                    tr("Hidden icons", "Приховані значки")
                } else {
                    tr(
                        "System tray and taskbar settings",
                        "Системний трей та параметри панелі",
                    )
                },
            ),
            Role::Timer => (
                self.status.timer.as_ref().map_or("", |t| t.label.as_str()),
                tr("Timer", "Таймер"),
            ),
            Role::Microphone => ("\u{e720}", tr("Microphone in use", "Мікрофон слухає")),
            Role::Camera => ("\u{e714}", tr("Camera in use", "Камера працює")),
            Role::Language => (
                self.status.language.as_str(),
                tr("Input language · Win+Space", "Мова введення · Win+Пробіл"),
            ),
            Role::Network => (
                self.status.network().0,
                tr("Quick settings", "Швидкі налаштування"),
            ),
            Role::Audio => (self.status.speaker(), tr("Sound", "Звук")),
            Role::Clock => (
                self.status.clock.as_str(),
                tr("Date and time", "Дата й час"),
            ),
            Role::Notifications => (
                "\u{ea8f}",
                tr(
                    "Notification settings · Win+N for notifications",
                    "Параметри сповіщень · Win+N для перегляду",
                ),
            ),
            Role::Edge => (
                "",
                tr("Show desktop · Win+D", "Показати робочий стіл · Win+D"),
            ),
            Role::Status | Role::Rest => (
                "\u{e713}",
                tr("Taskbar and system controls", "Панель і системні дії"),
            ),
            Role::App(_) | Role::Icon(_) => return,
        };
        let mut extra = paint::Item::new(slot.role);
        extra.insert = slot.role == Role::Tray && self.lands_last();
        let rang = self.status.timer.as_ref().is_some_and(|t| t.rang);
        extra.alert = slot.role == Role::Network && self.status.network().1
            || slot.role == Role::Timer && rang;
        let name = match slot.role {
            Role::Clock => {
                if self.layout.dated {
                    extra.detail = self.status.date.clone();
                }
                format!("{} · {} {}", name, self.status.clock, self.status.date)
            }
            Role::Language => format!("{name} · {label}"),
            Role::Timer if rang => format!("{name} · {}", tr("Time is up", "Час вийшов")),
            Role::Timer => format!("{name} · {} {label}", tr("left", "залишилося")),
            Role::Microphone => format!("{name} · {}", self.status.listening.join(", ")),
            Role::Camera => format!("{name} · {}", self.status.watching.join(", ")),
            Role::Desktops if self.status.desktop.is_some() => format!("{name} · {label}"),
            Role::Network => format!("{name}{state}"),
            Role::Audio => match self.status.sound {
                None => name.to_string(),
                Some(None) => format!("{name} · {}", tr("No output", "Немає виходу")),
                Some(Some(Level { muted: true, .. })) => {
                    format!("{name} · {}", tr("Muted", "Вимкнено"))
                }
                Some(Some(level)) => format!("{name} · {}", win.percent(level.percent)),
            },
            _ => name.to_string(),
        };
        let hidden_active = matches!(slot.role, Role::More | Role::Rest)
            && self
                .buttons
                .iter()
                .skip(self.layout.visible)
                .any(|g| g.windows.iter().any(|t| t.active));
        win.draw_button(
            id(slot.role),
            &name,
            Button {
                label: label.into(),
                active: hidden_active
                    || slot.role == Role::Start && keys::start().is_some()
                    // The settings belong to the whole bar, not to a button.
                    || !matches!(self.overlay, Some(Overlay::Settings(_)))
                        && self.panel().is_some_and(|p| p.from == id(slot.role))
                    || slot.role == Role::Tray && self.lands_hidden(),
                bar: Some(extra),
                ..Default::default()
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_marks_follow_the_signal_the_cable_and_the_loudness() {
        let net = |wireless, bars, internet| Network {
            name: String::new(),
            wireless,
            internet,
            open: false,
            bars,
            adapter: None,
        };
        let mut status = Status::default();
        let mut seen = |networks: Vec<Network>| {
            status.networks = Some(networks);
            status.network()
        };
        assert_eq!(seen(vec![]), ("\u{f384}", false));
        assert_eq!(seen(vec![net(false, None, true)]), ("\u{e839}", false));
        assert_eq!(seen(vec![net(false, None, false)]), ("\u{e839}", true));
        let marks = [0, 1, 2, 4].map(|n| seen(vec![net(true, Some(n), true)]).0);
        assert_eq!(marks, ["\u{e871}", "\u{e872}", "\u{e873}", "\u{e701}"]);
        assert!(seen(vec![net(true, Some(4), false), net(false, None, false)]).1);

        let mut heard = |percent, muted| {
            status.sound = Some(Some(Level { percent, muted }));
            status.speaker()
        };
        let marks = [0, 1, 49, 50, 100].map(|n| heard(n, false));
        assert_eq!(marks[0], "\u{e992}");
        assert_eq!(marks[1..3], ["\u{e993}"; 2]);
        assert_eq!(marks[3..], ["\u{e767}"; 2]);
        assert_eq!(heard(70, true), "\u{e74f}");
    }

    #[test]
    fn the_language_stays_while_no_window_is_in_front() {
        let mut status = Status::default();
        assert!(status.show_layout(None));
        assert_eq!(status.language, input::Layout::own().label());
        let layout = input::Layout::sample(0x0422_0422);
        assert!(status.show_layout(Some(layout)));
        assert!(!status.show_layout(None));
        assert_eq!(status.language, "УКР");
    }
}
