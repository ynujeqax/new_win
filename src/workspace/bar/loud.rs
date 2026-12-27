//! The volume for a moment above the bar, after its keys or the wheel over the
//! speaker, the volume of one program after the wheel over its button, and
//! some words about what has just happened. It takes neither the keyboard nor
//! the mouse from anybody.
use super::{
    flyout::{self, Item, Panel, Style},
    *,
};
use crate::workspace::controls;
use new_win::{
    native::audio::Audio,
    taskbar::audio::{Change, Control, Level, Request, Snapshot},
};

pub(super) const LEAVE: usize = 22;
const STAY: u32 = 1600;
const WIDTH: i32 = 292;

pub(super) struct View {
    pub panel: Panel,
}

/// The program that the wheel changes.
#[derive(Default)]
pub(super) struct Mixed {
    app: Option<AppKey>,
    turned: quick::Turned,
}

/// All sounds of a program become louder or softer. The answer is the one that
/// can be heard best.
fn turn(app: &AppKey, by: i16, uk: bool) -> Option<Control> {
    let audio = Audio::connect().ok()?;
    for one in audio.of(app, uk) {
        if let Some(request) = Request::new(&one, Change::Volume(one.level.adjust(by))) {
            audio.apply(&request);
        }
    }
    let now = audio.of(app, uk).into_iter();
    now.max_by_key(|one| (!one.silent, one.level.percent))
}

/// The number and the line below it, from this place to the right edge.
fn level(win: &Window, now: Level, from: i32) -> [Item; 2] {
    let words = match now.muted {
        true => win.tr("Muted", "Без звуку").to_owned(),
        false => win.percent(now.percent),
    };
    let shown = if now.muted { 0 } else { now.percent };
    [
        Item::label([192, 11, 84, 20], Style::Value, words),
        Item::label([from, 38, WIDTH - 16 - from, 8], Style::Bar(shown), ""),
    ]
}

fn items(win: &Window, sound: &Snapshot) -> Option<Vec<Item>> {
    let now = sound.output.master.as_ref()?;
    let mark = super::sound::speaker(now.level);
    let mut items = vec![
        Item::label([10, 12, 40, 40], Style::Glyph(20), mark),
        Item::label([56, 11, 136, 20], Style::Label, &now.name),
    ];
    items.extend(level(win, now.level, 56));
    Some(items)
}

impl Bar {
    /// Nothing while a panel is open: that one shows the volume itself, or
    /// somebody works in it. The card of a screenshot has its own place.
    pub(super) fn show_volume(&mut self, win: &Window, sound: &Snapshot) {
        if let Some(items) = items(win, sound) {
            let title = win.tr("Volume", "Гучність");
            self.notice(win, flyout::LOW, title, (WIDTH, 64), items);
        }
    }

    /// The wheel over the button of a program.
    pub(super) fn turn_program(&mut self, win: &Window, id: u16, delta: i16) {
        let Some(app) = self.group(id).map(|group| group.app.clone()) else {
            return;
        };
        if self.mixed.app.as_ref() != Some(&app) {
            // What waits is for the other program.
            let busy = self.mixed.turned.busy;
            self.mixed.turned = Default::default();
            self.mixed.turned.busy = busy;
            self.mixed.app = Some(app);
        }
        self.mixed.turned.turn(delta);
        self.send_mixed(win);
    }

    fn send_mixed(&mut self, win: &Window) {
        if let Some(app) = self.mixed.app.clone()
            && let Some(by) = self.mixed.turned.next()
            && !cfg!(test)
        {
            let uk = win.uk();
            self.jobs.submit(move || {
                let now = turn(&app, by, uk);
                Reply::Mixed(app, now)
            });
        }
    }

    /// Nothing for a program without a sound.
    pub(super) fn mixed_ready(&mut self, win: &Window, app: AppKey, now: Option<Control>) {
        self.mixed.turned.busy = false;
        self.send_mixed(win);
        let place = self.buttons.iter().position(|group| group.app == app);
        let (Some(now), Some(place)) = (now, place) else {
            return;
        };
        let id = FIRST + place as u16;
        if self.mixed.app.as_ref() != Some(&app) || !self.visible_app(id) {
            return;
        }
        let group = &self.buttons[place];
        let name = self.caption(win, group).to_owned();
        let mut head = Item::label(
            [16, 12, 172, 18],
            Style::Program(paint::Mark::App, 12),
            &name,
        );
        head.art = self.art(group);
        let mut items = vec![head];
        items.extend(level(win, now.level, 16));
        self.dismiss(win);
        self.notice(win, id, &name, (WIDTH, 60), items);
    }

    /// Over this button, where its windows would appear.
    pub(super) fn loud_over(&self, id: u16) -> bool {
        self.loud.as_ref().is_some_and(|v| v.panel.from == id)
    }

    /// A sign and some words about something that shows itself nowhere else.
    pub(super) fn say(&mut self, win: &Window, mark: &'static str, text: &str) {
        self.say_with(win, mark, text, None);
    }

    /// The same with a picture in the place of the sign.
    pub(super) fn say_with(
        &mut self,
        win: &Window,
        mark: &'static str,
        text: &str,
        art: Option<flyout::Art>,
    ) {
        let words = controls::bare_width(text, false) - 32;
        let mut sign = Item::label([10, 6, 40, 40], Style::Glyph(20), mark);
        if art.is_some() {
            sign = Item::label([11, 7, 38, 38], Style::Icon, "");
            sign.art = art;
        }
        let items = vec![sign, Item::label([56, 16, words, 20], Style::Text, text)];
        self.notice(win, flyout::LOW, text, (56 + words + 20, 52), items);
    }

    fn notice(&mut self, win: &Window, from: u16, title: &str, size: (i32, i32), items: Vec<Item>) {
        if self.busy() || self.turn.is_some() {
            return;
        }
        if !self.loud_over(from) {
            self.loud = None;
            let Ok(mut panel) = Panel::new(win, from, title) else {
                return;
            };
            panel.passive = true;
            self.dismiss(win);
            self.loud = Some(View { panel });
        }
        let Some(view) = &mut self.loud else {
            return;
        };
        let _ = unsafe { SetWindowTextW(view.panel.hwnd, &HSTRING::from(title)) };
        if view.panel.update(win, size, items, 0, false).is_err() {
            self.loud = None;
            return;
        }
        win.timer(LEAVE, STAY);
    }

    pub(super) fn volume_leaves(&mut self, win: &Window) {
        win.stop_timer(LEAVE);
        self.loud = None;
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use new_win::taskbar::audio::Target as Sound;

    /// Silence opens a session of this program. Nobody hears it.
    #[test]
    #[ignore = "needs an output of sound"]
    fn live_the_wheel_changes_only_the_sound_of_its_program() -> Result<()> {
        use windows::Win32::{
            Media::Audio::{
                AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, IAudioClient,
                IAudioRenderClient, IMMDeviceEnumerator, MMDeviceEnumerator, eMultimedia, eRender,
            },
            System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree},
        };
        let audio = Audio::connect()?;
        let own = std::env::current_exe().unwrap();
        let others = || {
            let all = audio.snapshot(false, true, false).sessions;
            let all = all.unwrap_or_default().into_iter();
            let all = all.filter(|one| one.image.as_ref() != Some(&own));
            all.map(|one| (one.name, one.level)).collect::<Vec<_>>()
        };
        let before = others();
        unsafe {
            let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let output = all.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
            let client: IAudioClient = output.Activate(CLSCTX_ALL, None)?;
            let format = client.GetMixFormat()?;
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 10_000_000, 0, format, None)?;
            CoTaskMemFree(Some(format.cast()));
            let (frames, sound) = (client.GetBufferSize()?, client.GetService());
            let sound: IAudioRenderClient = sound?;
            sound.GetBuffer(frames)?;
            sound.ReleaseBuffer(frames, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)?;
            client.Start()?;
            let app = AppKey::Image(own.clone());
            let turn = |by| turn(&app, by, false).map(|now| now.level.percent);
            let first = turn(0).expect("the session of this program");
            assert_eq!(turn(-30), Some(first - 30));
            assert_eq!(turn(30), Some(first));
            client.Stop()?;
        }
        assert_eq!(others(), before);
        let nobody = AppKey::Image(r"C:\nobody.exe".into());
        assert!(turn(&nobody, -30, false).is_none());
        Ok(())
    }

    #[test]
    fn a_program_shows_its_volume_over_its_button() -> Result<()> {
        let mut win = Window::isolated(Surface::Bar)?;
        let mut bar = Bar::build(&mut win, None, Writers::new())?;
        win.resize_hidden(1920, 48)?;
        let task = |id: u16, name: &str| Task {
            target: Target::capture(win.child(id)).unwrap(),
            app: AppKey::Image(format!(r"C:\{name}.exe").into()),
            title: name.into(),
            active: false,
        };
        let tasks = vec![task(CLOCK, "a"), task(AUDIO, "b")];
        bar.inventory.update(tasks.clone());
        bar.layout(&win);
        let place = |n: usize| bar.buttons.iter().position(|g| g.app == tasks[n].app);
        let [first, second] = [0, 1].map(|n| FIRST + place(n).unwrap() as u16);
        let control = |percent| {
            let sound = speakers(percent, false);
            Some(Control {
                name: "b".into(),
                ..sound.output.master.unwrap()
            })
        };
        bar.turn_program(&win, second, 120);
        assert!(bar.mixed.turned.busy && bar.loud.is_none());
        bar.mixed_ready(&win, tasks[1].app.clone(), control(40));
        assert!(bar.loud_over(second) && !bar.mixed.turned.busy);
        // The windows wait until it is gone.
        bar.hovered = second;
        bar.event(&win, Event::Timer(preview::SHOW))?;
        assert!(bar.popup.is_none());
        // A late answer for another program shows nothing.
        bar.turn_program(&win, first, 120);
        bar.volume_leaves(&win);
        bar.mixed_ready(&win, tasks[1].app.clone(), control(42));
        assert!(bar.loud.is_none());
        // One without a sound has nothing to show.
        bar.mixed_ready(&win, tasks[0].app.clone(), None);
        assert!(bar.loud.is_none());
        // The speaker takes the place of a program.
        bar.mixed_ready(&win, tasks[0].app.clone(), control(10));
        assert!(bar.loud_over(first));
        bar.show_volume(&win, &speakers(50, false));
        assert!(bar.loud_over(flyout::LOW));
        Ok(())
    }

    pub fn speakers(percent: u8, muted: bool) -> Snapshot {
        let mut sound = Snapshot::default();
        sound.output.master = Some(Control {
            target: Sound::Output("speakers".into()),
            name: "Динаміки (Realtek)".into(),
            image: None,
            level: Level { percent, muted },
            silent: false,
        });
        sound
    }
}
