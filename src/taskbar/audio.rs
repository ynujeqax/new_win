//! A row is bound to a stable endpoint and (for the mixer) a session instance.
//! The displayed order, PID and friendly names never identify write targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flow {
    Output,
    Input,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    Output(String),
    Input(String),
    Session { endpoint: String, instance: String },
}
impl Target {
    pub fn endpoint(&self) -> &str {
        match self {
            Self::Output(id) | Self::Input(id) => id,
            Self::Session { endpoint, .. } => endpoint,
        }
    }
    pub fn flow(&self) -> Flow {
        if matches!(self, Self::Input(_)) {
            Flow::Input
        } else {
            Flow::Output
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Level {
    pub percent: u8,
    pub muted: bool,
}
impl Level {
    pub fn adjust(self, delta: i16) -> u8 {
        (i32::from(self.percent) + i32::from(delta)).clamp(0, 100) as u8
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Other,
    Speakers,
    Headphones,
    Display,
    Microphone,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    /// Windows writes the adapter in brackets after the name of the socket.
    pub name: String,
    pub adapter: Option<String>,
    pub kind: Kind,
}
impl Device {
    /// The name without the adapter.
    pub fn title(&self) -> &str {
        self.adapter
            .as_deref()
            .and_then(|a| self.name.strip_suffix(')')?.strip_suffix(a))
            .and_then(|name| name.strip_suffix(" ("))
            .filter(|name| !name.is_empty())
            .unwrap_or(&self.name)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Control {
    pub target: Target,
    pub name: String,
    /// The program of a session.
    pub image: Option<std::path::PathBuf>,
    pub level: Level,
    /// A session that is open but plays nothing now.
    pub silent: bool,
}

#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct Route {
    pub active: Option<String>,
    pub devices: Vec<Device>,
    pub master: Option<Control>,
}

#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub output: Route,
    pub input: Route,
    pub sessions: Option<Vec<Control>>,
    pub peak: Option<u8>,
}

impl Snapshot {
    pub fn find(&self, target: &Target) -> Option<&Control> {
        let route = match target.flow() {
            Flow::Input => &self.input,
            Flow::Output => &self.output,
        };
        if route.active.as_deref() != Some(target.endpoint()) {
            return None;
        }
        if matches!(target, Target::Session { .. }) {
            self.sessions.as_ref()?.iter().find(|r| r.target == *target)
        } else {
            route.master.as_ref().filter(|c| c.target == *target)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Volume(u8),
    Mute(bool),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub control: Control,
    pub change: Change,
}
impl Request {
    pub fn new(control: &Control, change: Change) -> Option<Self> {
        match change {
            Change::Volume(v) if v > 100 || v == control.level.percent => None,
            Change::Mute(v) if v == control.level.muted => None,
            _ => Some(Self {
                control: control.clone(),
                change,
            }),
        }
    }
    /// Last defensive check immediately before a write. Never auto-unmute.
    pub fn apply(
        &self,
        target: &Target,
        actual: Level,
        write: impl FnOnce(Change) -> bool,
    ) -> bool {
        if *target != self.control.target
            || actual != self.control.level
            || matches!(self.change, Change::Volume(101..))
        {
            return false;
        }
        write(self.change)
    }
}

#[derive(Debug)]
pub struct Gesture {
    pub original: Control,
    pub preview: u8,
    offset: i32,
    track: i32,
    length: i32,
}
impl Gesture {
    /// Physical pixels relative to the whole 32-DIP-high hit target. The thumb
    /// overlaps the start and end by its radius.
    pub fn begin(control: &Control, x: i32, width: i32, radius: i32) -> Self {
        let length = (width - 2 * radius).max(1);
        let center = radius + (i32::from(control.level.percent) * length + 50) / 100;
        let offset = if (center - x).abs() <= radius {
            x - center
        } else {
            0
        };
        let mut g = Self {
            original: control.clone(),
            preview: 0,
            offset,
            track: radius,
            length,
        };
        g.update(x);
        g
    }
    pub fn update(&mut self, x: i32) {
        let pos = (x - self.track - self.offset).clamp(0, self.length);
        self.preview = ((100 * pos + self.length / 2) / self.length) as u8;
    }
    pub fn commit(self, current: &Snapshot) -> Option<Request> {
        let c = current.find(&self.original.target)?;
        if c.level != self.original.level {
            return None;
        }
        Request::new(c, Change::Volume(self.preview))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn make() -> Control {
        Control {
            target: Target::Session {
                endpoint: "a".into(),
                instance: "one".into(),
            },
            name: "Browser".into(),
            image: None,
            level: Level {
                percent: 64,
                muted: true,
            },
            silent: false,
        }
    }
    fn data(c: &Control) -> Snapshot {
        Snapshot {
            output: Route {
                active: Some("a".into()),
                ..Default::default()
            },
            sessions: Some(vec![c.clone()]),
            ..Default::default()
        }
    }
    #[test]
    fn the_title_leaves_out_only_the_adapter() {
        let title = |name: &str, adapter: &str| {
            let device = Device {
                name: name.into(),
                adapter: Some(adapter.into()),
                ..Default::default()
            };
            device.title().to_owned()
        };
        assert_eq!(title("Headphones (PG Rage)", "PG Rage"), "Headphones");
        assert_eq!(title("Line (2- USB (x))", "2- USB (x)"), "Line");
        assert_eq!(title("My speakers", "PG Rage"), "My speakers");
        assert_eq!(title(" (PG Rage)", "PG Rage"), " (PG Rage)");
        assert_eq!(Device::default().title(), "");
    }
    #[test]
    fn dragging_preserves_grip_and_mute_and_only_commits_on_release() {
        let c = make();
        let mut g = Gesture::begin(&c, 155, 240, 7);
        assert_eq!(g.preview, 64);
        g.update(-90);
        assert_eq!(g.preview, 0);
        g.update(999);
        assert_eq!(g.preview, 100);
        let req = g.commit(&data(&c)).unwrap();
        let mut actual = c.level;
        assert!(req.apply(&c.target, c.level, |v| {
            let Change::Volume(p) = v else { panic!() };
            actual.percent = p;
            true
        }));
        assert_eq!(
            actual,
            Level {
                percent: 100,
                muted: true
            }
        );
        assert_eq!(Gesture::begin(&c, 7, 135, 7).preview, 0);
        assert_eq!(Gesture::begin(&c, 128, 135, 7).preview, 100);
        assert_eq!(Gesture::begin(&c, 67, 135, 7).preview, 50);
    }
    #[test]
    fn endpoint_switch_new_session_or_external_change_cancels_the_write() {
        let c = make();
        let start = || Gesture::begin(&c, 0, 135, 7);
        let mut d = data(&c);
        let request = start().commit(&d).unwrap();
        d.output.active = Some("b".into());
        assert!(start().commit(&d).is_none());
        let other = Target::Session {
            endpoint: "a".into(),
            instance: "two".into(),
        };
        d = data(&c);
        d.sessions.as_mut().unwrap()[0].target = other.clone();
        assert!(start().commit(&d).is_none());
        assert!(!request.apply(&other, c.level, |_| panic!()));
        let mut other = c.clone();
        other.level.muted = false;
        assert!(start().commit(&data(&other)).is_none());
        assert!(!request.apply(&other.target, other.level, |_| panic!()));
        assert!(Request::new(&other, Change::Volume(101)).is_none());
        assert_eq!(other.level.adjust(-500), 0);
        assert_eq!(other.level.adjust(500), 100);
    }
}
