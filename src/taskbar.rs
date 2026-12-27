//! Taskbar preferences are independent from the Start menu's tile dimensions.
pub mod audio;
pub mod calendar;
pub mod layout;
pub mod tray;

use crate::start::cities;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Grouping {
    #[default]
    Always,
    WhenFull,
    Never,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Middle {
    #[default]
    None,
    NewWindow,
    Close,
}

/// When the bar goes away by itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Hide {
    #[default]
    Never,
    /// Only while a window needs its place.
    Covered,
    Always,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    pub height: u8,
    pub icon: u8,
    pub grouping: Grouping,
    pub middle: Middle,
    pub desktops: bool,
    pub edge: bool,
    pub hide: Hide,
    /// The widgets: load of the processor and of the graphics card, memory in
    /// use and speed of the network. Off until chosen.
    pub cpu: bool,
    pub gpu: bool,
    pub memory: bool,
    pub network: bool,
    /// The keys of the Windows shell open new_win.
    pub keys: bool,
    /// Folders that other programs open lead to Files.
    pub folders: bool,
    /// Win + S opens the search of Start. It needs `keys`.
    pub search: bool,
    /// Win + V opens the list of what was copied. It needs `keys`.
    pub copies: bool,
    /// A new picture of the screen appears above the bar for a moment.
    pub shots: bool,
    /// Alt + Tab shows the windows of new_win.
    pub switcher: bool,
    /// The bar of each display has the buttons of the windows on it.
    pub displays: bool,
    /// Their time stands below the calendar. The first ones come first.
    pub cities: [Option<cities::Place>; cities::MOST],
}

impl Default for Options {
    fn default() -> Self {
        Self {
            height: 48,
            icon: 24,
            grouping: Grouping::Always,
            middle: Middle::None,
            desktops: true,
            edge: true,
            hide: Hide::Never,
            cpu: false,
            gpu: false,
            memory: false,
            network: false,
            keys: Self::KEYS,
            folders: true,
            search: true,
            copies: true,
            shots: true,
            switcher: true,
            displays: false,
            cities: [None; cities::MOST],
        }
    }
}

impl Options {
    /// A test build leaves the keys of the user alone until it is asked.
    pub const KEYS: bool = !cfg!(feature = "test-profile");
    pub const HEIGHTS: [u8; 4] = [40, 48, 56, 64];
    pub const ICONS: [u8; 4] = [20, 24, 28, 32];

    /// Without a place of its own the bar lies above the windows.
    pub fn hides(self) -> bool {
        self.hide != Hide::Never
    }

    /// The short names of the widgets that are on.
    pub fn widgets(self, uk: bool) -> Vec<&'static str> {
        let name = |en, own| if uk { own } else { en };
        [
            (self.cpu, "CPU"),
            (self.gpu, "GPU"),
            (self.memory, name("memory", "пам’ять")),
            (self.network, name("network", "мережа")),
        ]
        .into_iter()
        .filter_map(|(on, name)| on.then_some(name))
        .collect()
    }

    pub fn valid(self) -> bool {
        Self::HEIGHTS.contains(&self.height)
            && Self::ICONS.contains(&self.icon)
            && self.height >= self.icon + 16
    }

    pub fn pitch(self) -> i32 {
        (i32::from(self.icon) + 20).max(44)
    }
}
