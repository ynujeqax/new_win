//! System destinations are a closed set. A search result can select one;
//! it cannot alter a URI, executable, working directory or argument list.
use super::{
    search::{Index, Match, Reason, alias_match},
    settings::Language,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Processes,
    Files,
    Winver,
    Display,
    AdvancedDisplay,
    NightLight,
    WirelessDisplay,
    Sound,
    AudioDevices,
    MicrophonePrivacy,
    Network,
    Devices,
    Credentials,
    /// The catalog of programs has these two already, by the names of Windows.
    SystemInformation,
    Calculator,
    Wifi,
    /// The list of Windows, which also asks for a password. Only the quick
    /// settings panel opens it.
    Networks,
    Vpn,
    Proxy,
    Location,
    Bluetooth,
    Printers,
    Mouse,
    Settings,
    Update,
    InstalledApps,
    DefaultApps,
    StartupApps,
    Storage,
    Clipboard,
    PowerOptions,
    Security,
    SignIn,
    Languages,
    DateTime,
    Personalization,
    Colors,
    Fonts,
    LockScreen,
    Multitasking,
    Notifications,
    Taskbar,
    About,
    Lock,
    Sleep,
    /// Start asks before any of these three.
    SignOut,
    ShutDown,
    Restart,
}

const COMMANDS: &[Command] = &[
    // Equal matches keep this order.
    Command::Processes,
    Command::Files,
    Command::Winver,
    Command::Settings,
    Command::Update,
    Command::Display,
    Command::AdvancedDisplay,
    Command::NightLight,
    Command::WirelessDisplay,
    Command::Devices,
    Command::Credentials,
    Command::Sound,
    Command::AudioDevices,
    Command::MicrophonePrivacy,
    Command::Network,
    Command::Wifi,
    Command::Bluetooth,
    Command::Vpn,
    Command::Proxy,
    Command::Languages,
    Command::DateTime,
    Command::Personalization,
    Command::Colors,
    Command::Fonts,
    Command::LockScreen,
    Command::Multitasking,
    Command::Notifications,
    Command::Taskbar,
    Command::InstalledApps,
    Command::DefaultApps,
    Command::StartupApps,
    Command::Storage,
    Command::Clipboard,
    Command::Printers,
    Command::Mouse,
    Command::Security,
    Command::SignIn,
    Command::Location,
    Command::About,
    Command::PowerOptions,
    Command::Lock,
    Command::Sleep,
    Command::SignOut,
    Command::ShutDown,
    Command::Restart,
];

impl Command {
    pub fn name(self, lang: Language) -> &'static str {
        let (en, uk) = match self {
            Self::Processes => ("Task Manager", "Диспетчер завдань"),
            Self::Files => ("File Explorer", "Провідник"),
            Self::Winver => ("winver", "winver"),
            Self::Display => ("Display", "Дисплей"),
            Self::AdvancedDisplay => ("Advanced display", "Додаткові параметри дисплея"),
            Self::NightLight => ("Night light", "Нічне світло"),
            Self::WirelessDisplay => (
                "Connect to a wireless display",
                "Підключення до бездротового дисплея",
            ),
            Self::Devices => ("Device Manager", "Диспетчер пристроїв"),
            Self::Credentials => ("Credential Manager", "Диспетчер облікових даних"),
            Self::SystemInformation => ("System information", "Відомості про систему"),
            Self::Calculator => ("Calculator", "Калькулятор"),
            Self::MicrophonePrivacy => ("Microphone privacy", "Конфіденційність мікрофона"),
            Self::Sound => ("Sound", "Звук"),
            Self::AudioDevices => ("Sound devices", "Звукові пристрої"),
            Self::Network => ("Network & internet", "Мережа й інтернет"),
            Self::Wifi => ("Wi-Fi", "Wi-Fi"),
            Self::Networks => ("Wi-Fi networks", "Мережі Wi-Fi"),
            Self::Vpn => ("VPN", "VPN"),
            Self::Proxy => ("Proxy", "Проксі"),
            Self::Location => ("Location", "Розташування"),
            Self::Bluetooth => ("Bluetooth", "Bluetooth"),
            Self::Printers => ("Printers & scanners", "Принтери й сканери"),
            Self::Mouse => ("Mouse", "Миша"),
            Self::Settings => ("Windows settings", "Параметри Windows"),
            Self::Update => ("Windows Update", "Оновлення Windows"),
            Self::InstalledApps => ("Installed apps", "Інстальовані програми"),
            Self::DefaultApps => ("Default apps", "Типові програми"),
            Self::StartupApps => ("Startup apps", "Автозавантаження"),
            Self::Storage => ("Storage", "Сховище"),
            Self::Clipboard => ("Clipboard", "Буфер обміну"),
            Self::PowerOptions => ("Power options", "Параметри живлення"),
            Self::Security => ("Windows Security", "Безпека Windows"),
            Self::SignIn => ("Sign-in options", "Параметри входу"),
            Self::Languages => ("Language & region", "Мова та регіон"),
            Self::DateTime => ("Date & time", "Дата й час"),
            Self::Personalization => ("Personalization", "Персоналізація"),
            Self::Colors => ("Colors", "Кольори"),
            Self::Fonts => ("Fonts", "Шрифти"),
            Self::LockScreen => ("Lock screen", "Екран блокування"),
            Self::Multitasking => ("Multitasking", "Багатозадачність"),
            Self::Notifications => ("Notifications", "Сповіщення"),
            Self::Taskbar => ("Windows taskbar", "Панель завдань Windows"),
            Self::About => ("About this PC", "Про систему"),
            Self::Lock => ("Lock", "Заблокувати"),
            Self::Sleep => ("Sleep", "Сон"),
            Self::SignOut => ("Sign out", "Вийти з облікового запису"),
            Self::ShutDown => ("Shut down", "Завершити роботу"),
            Self::Restart => ("Restart", "Перезавантажити"),
        };
        match lang {
            Language::English => en,
            Language::Ukrainian => uk,
        }
    }

    pub fn related(self) -> &'static [Self] {
        match self {
            Self::Display => &[
                Self::AdvancedDisplay,
                Self::NightLight,
                Self::WirelessDisplay,
            ],
            Self::AdvancedDisplay | Self::NightLight | Self::WirelessDisplay => &[Self::Display],
            Self::Sound => &[Self::AudioDevices],
            Self::AudioDevices => &[Self::Sound],
            Self::DateTime => &[Self::Languages],
            Self::Languages => &[Self::DateTime],
            Self::Winver => &[Self::About, Self::SystemInformation],
            _ => &[],
        }
    }

    pub fn settings_uri(self) -> Option<&'static str> {
        Some(match self {
            Self::Display => "ms-settings:display",
            Self::AdvancedDisplay => "ms-settings:display-advanced",
            Self::NightLight => "ms-settings:nightlight",
            Self::WirelessDisplay => "ms-settings-connectabledevices:devicediscovery",
            Self::Sound => "ms-settings:sound",
            Self::MicrophonePrivacy => "ms-settings:privacy-microphone",
            Self::AudioDevices => "ms-settings:sound-devices",
            Self::Network => "ms-settings:network-status",
            Self::Wifi => "ms-settings:network-wifi",
            Self::Networks => "ms-availablenetworks:",
            Self::Vpn => "ms-settings:network-vpn",
            Self::Proxy => "ms-settings:network-proxy",
            Self::Location => "ms-settings:privacy-location",
            Self::Bluetooth => "ms-settings:bluetooth",
            Self::Printers => "ms-settings:printers",
            Self::Mouse => "ms-settings:mousetouchpad",
            Self::Settings => "ms-settings:",
            Self::Update => "ms-settings:windowsupdate",
            Self::InstalledApps => "ms-settings:appsfeatures",
            Self::DefaultApps => "ms-settings:defaultapps",
            Self::StartupApps => "ms-settings:startupapps",
            Self::Storage => "ms-settings:storagesense",
            Self::Clipboard => "ms-settings:clipboard",
            Self::PowerOptions => "ms-settings:powersleep",
            Self::Security => "ms-settings:windowsdefender",
            Self::SignIn => "ms-settings:signinoptions",
            Self::Languages => "ms-settings:regionlanguage",
            Self::DateTime => "ms-settings:dateandtime",
            Self::Personalization => "ms-settings:personalization",
            Self::Colors => "ms-settings:colors",
            Self::Fonts => "ms-settings:fonts",
            Self::LockScreen => "ms-settings:lockscreen",
            Self::Multitasking => "ms-settings:multitasking",
            Self::Notifications => "ms-settings:notifications",
            Self::Taskbar => "ms-settings:taskbar",
            Self::About => "ms-settings:about",
            Self::Processes
            | Self::Files
            | Self::Winver
            | Self::Devices
            | Self::Credentials
            | Self::SystemInformation
            | Self::Calculator
            | Self::Lock
            | Self::Sleep
            | Self::SignOut
            | Self::ShutDown
            | Self::Restart => return None,
        })
    }
    fn aliases(self) -> &'static [&'static str] {
        match self {
            Self::Processes => &[
                "taskmgr",
                "task manager",
                "processes",
                "процеси",
                "диспетчер задач",
                "диспетчер",
            ],
            Self::Files => &["files", "explorer", "файли", "папки"],
            Self::Winver => &["winver.exe", "windows version", "версія windows"],
            Self::Display => &[
                "screen",
                "monitor",
                "resolution",
                "brightness",
                "яскравість",
                "екран",
                "монітор",
                "роздільна здатність",
            ],
            Self::AdvancedDisplay => &["refresh rate", "частота оновлення"],
            Self::NightLight => &["blue light", "нічний режим"],
            Self::WirelessDisplay => &["cast", "miracast", "проєкція"],
            Self::Devices => &["devmgmt", "drivers", "драйвери"],
            Self::Credentials => &["passwords", "паролі"],
            Self::MicrophonePrivacy => &["microphone permissions", "доступ до мікрофона"],
            Self::Sound => &["volume", "audio", "гучність", "аудіо"],
            Self::AudioDevices => &[
                "speakers",
                "headphones",
                "мікрофон",
                "навушники",
                "динаміки",
            ],
            Self::Networks
            | Self::SystemInformation
            | Self::Calculator
            | Self::Vpn
            | Self::Proxy
            | Self::Fonts
            | Self::LockScreen => &[],
            Self::Wifi => &["wifi", "wireless", "вайфай", "бездротова мережа"],
            Self::Location => &["gps", "геолокація"],
            Self::Bluetooth => &["блютуз"],
            Self::Printers => &["друк"],
            Self::Mouse => &["touchpad", "курсор", "сенсорна панель"],
            Self::Settings => &["settings", "options", "параметри", "налаштування"],
            Self::Update => &["updates", "check for updates", "перевірити оновлення"],
            Self::InstalledApps => &[
                "apps",
                "uninstall",
                "remove program",
                "програми",
                "видалити програму",
            ],
            Self::DefaultApps => &[
                "default browser",
                "file associations",
                "типовий браузер",
                "програми за замовчуванням",
            ],
            Self::StartupApps => &["autostart", "автозапуск"],
            Self::Storage => &["disk space", "місце на диску"],
            Self::Clipboard => &["clipboard history", "журнал буфера обміну"],
            // «Power» alone is the start of the name and of many programs.
            Self::PowerOptions => &[
                "power settings",
                "sleep settings",
                "battery",
                "живлення",
                "сон і живлення",
                "батарея",
            ],
            Self::Security => &[
                "defender",
                "antivirus",
                "firewall",
                "антивірус",
                "брандмауер",
            ],
            Self::SignIn => &["password", "pin", "windows hello", "пароль", "пін-код"],
            Self::Colors => &["dark mode", "accent color", "темна тема"],
            Self::Network => &["ethernet", "мережеві підключення"],
            Self::Languages => &["keyboard", "клавіатура", "розкладка"],
            Self::DateTime => &["clock", "time zone", "годинник", "часовий пояс"],
            Self::Personalization => {
                &["theme", "wallpaper", "background", "тема", "шпалери", "фон"]
            }
            Self::Multitasking => &["multitasking", "desktops", "робочі столи"],
            Self::Notifications => &["notifications", "сповіщення"],
            Self::Taskbar => &["taskbar", "панель завдань"],
            Self::About => &[
                "device specifications",
                "system information",
                "характеристики",
                "інформація про систему",
            ],
            Self::Lock => &["lock pc", "lock computer"],
            Self::Sleep => &["sleep mode", "режим сну"],
            Self::SignOut => &["log off", "logout", "log out", "sign off", "вийти", "вихід"],
            Self::ShutDown => &["shutdown", "power off", "turn off", "вимкнути"],
            Self::Restart => &["reboot", "перезапустити"],
        }
    }
}

impl Command {
    /// The command that Start can find under the name of its variant, which is
    /// also in the saved pins.
    pub(super) fn known(name: &str) -> Option<Self> {
        let related = COMMANDS.iter().flat_map(|cmd| cmd.related());
        let mut all = COMMANDS.iter().chain(related).copied();
        all.find(|cmd| format!("{cmd:?}") == name)
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Hit {
    App(Match),
    /// A pinned folder, counted among the pinned folders only.
    Folder(Match),
    #[cfg(windows)]
    Name(Match),
    #[cfg(windows)]
    Window(Match),
    Command(Command, Reason, u8),
    Site,
    Timer,
}

impl Hit {
    pub fn rank(self) -> (Reason, u8) {
        match self {
            Self::App(m) | Self::Folder(m) => (m.reason, m.score),
            #[cfg(windows)]
            Self::Name(m) | Self::Window(m) => (m.reason, m.score),
            Self::Command(_, reason, score) => (reason, score),
            Self::Site | Self::Timer => (Reason::Literal, 0),
        }
    }
    pub(super) fn priority(self) -> u8 {
        match self {
            Self::App(_) => 0,
            #[cfg(windows)]
            Self::Name(_) => 2,
            Self::Folder(_) => 2,
            Self::Command(Command::Winver, ..) => 3,
            Self::Command(..) => 1,
            #[cfg(windows)]
            Self::Window(_) => 4,
            Self::Site | Self::Timer => 5,
        }
    }
}

/// Windows has these two pages among its programs. One of them is enough.
fn listed(cmd: Command, index: &Index, hits: &[Hit]) -> bool {
    let id = match cmd {
        Command::Settings => "windows.immersivecontrolpanel_",
        Command::Security => "Microsoft.SecHealthUI_",
        _ => return false,
    };
    hits.iter().any(|hit| {
        let Hit::App(m) = hit else { return false };
        index.get(m.index).is_some_and(|app| app.id.starts_with(id))
    })
}

pub(super) fn results(index: &Index, text: &str) -> Vec<Hit> {
    let mut results: Vec<_> = index.search(text).into_iter().map(Hit::App).collect();
    if text.trim().is_empty() {
        return results;
    }
    for &cmd in COMMANDS {
        let names = [cmd.name(Language::English), cmd.name(Language::Ukrainian)];
        let aliases = names.iter().chain(cmd.aliases()).copied();
        if let Some((reason, score)) = alias_match(text, aliases) {
            // No abbreviation or fuzzy execution of known commands.
            let known = match cmd {
                // These act at once or close programs, so only the whole name counts.
                Command::Winver | Command::Lock | Command::Sleep | Command::SignOut => {
                    (reason, score) == (Reason::Literal, 0)
                }
                Command::ShutDown | Command::Restart => reason != Reason::Typo,
                _ => !listed(cmd, index, &results),
            };
            if known {
                results.push(Hit::Command(cmd, reason, score));
            }
        }
    }
    // Our own tool stands before the one of Windows with the same name.
    let own = [Command::Processes, Command::Files]
        .map(|c| [Language::English, Language::Ukrainian].map(|lang| c.name(lang)));
    for hit in &mut results {
        if let Hit::App(m) = hit
            && let Some(app) = index.get(m.index)
            && own.as_flattened().contains(&app.name.as_str())
        {
            m.score = m.score.saturating_add(1);
        }
    }
    results.sort_by_key(|hit| (hit.rank(), hit.priority()));
    if let Some(&Hit::Command(best, reason, _)) = results.first() {
        // They stay together, where the closest of them would stand.
        let rank = |hit: &Hit| match hit {
            Hit::Command(cmd, ..) if best.related().contains(cmd) => Some(hit.rank()),
            _ => None,
        };
        let (_, score) = (results.iter().filter_map(rank).min())
            .filter(|found| found.0 == reason)
            .unwrap_or((reason, u8::MAX));
        results.retain(|hit| rank(hit).is_none());
        let related = best.related().iter();
        results.extend(related.map(|&cmd| Hit::Command(cmd, reason, score.max(1))));
        results.sort_by_key(|hit| (hit.rank(), hit.priority()));
    }
    results
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::start::App;
    #[test]
    fn local_targets_cover_both_languages_without_translating_input_into_flags() {
        let idx = Index::default();
        for (query, expected) in [
            ("display", Command::Display),
            ("Дисплей", Command::Display),
            ("dyspetcher", Command::Processes),
            ("диспетчер", Command::Processes),
            ("files", Command::Files),
            ("Провідник", Command::Files),
            ("WINVER", Command::Winver),
            ("гучність", Command::Sound),
            ("часовий пояс", Command::DateTime),
            ("вимкнути", Command::ShutDown),
            ("Restart", Command::Restart),
            ("lock", Command::Lock),
            ("заблокувати", Command::Lock),
            ("sleep", Command::Sleep),
            ("сон", Command::Sleep),
            ("log off", Command::SignOut),
            ("вийти", Command::SignOut),
            ("settings", Command::Settings),
            ("параметри", Command::Settings),
            ("парам", Command::Settings),
            ("updates", Command::Update),
            ("оновлення", Command::Update),
            ("uninstall", Command::InstalledApps),
            ("програми", Command::InstalledApps),
            ("default browser", Command::DefaultApps),
            ("типові", Command::DefaultApps),
            ("startup", Command::StartupApps),
            ("автозавантаження", Command::StartupApps),
            ("storage", Command::Storage),
            ("сховище", Command::Storage),
            ("clipboard", Command::Clipboard),
            ("буфер", Command::Clipboard),
            ("power", Command::PowerOptions),
            ("батарея", Command::PowerOptions),
            ("antivirus", Command::Security),
            ("безпека", Command::Security),
            ("password", Command::SignIn),
            ("пароль", Command::SignIn),
            ("wifi", Command::Wifi),
            ("вайфай", Command::Wifi),
            ("bluetooth", Command::Bluetooth),
            ("блютуз", Command::Bluetooth),
            ("vpn", Command::Vpn),
            ("proxy", Command::Proxy),
            ("проксі", Command::Proxy),
            ("gps", Command::Location),
            ("геолокація", Command::Location),
            ("printer", Command::Printers),
            ("друк", Command::Printers),
            ("mouse", Command::Mouse),
            ("миша", Command::Mouse),
            ("colors", Command::Colors),
            ("кольори", Command::Colors),
            ("fonts", Command::Fonts),
            ("шрифт", Command::Fonts),
            ("lock screen", Command::LockScreen),
            ("екран блок", Command::LockScreen),
        ] {
            assert!(
                matches!(results(&idx,query).first(),Some(Hit::Command(cmd,reason,_)) if *cmd==expected && *reason!=Reason::Typo),
                "{query}"
            );
        }
        for query in [
            "winve",
            "winvr",
            "winver --foo",
            "winver&notepad",
            r"C:\winver.exe",
            "ms-settings:display",
            "cmd /c dir",
            "power shell",
        ] {
            assert!(
                !results(&idx, query)
                    .iter()
                    .any(|hit| matches!(hit, Hit::Command(..))),
                "{query}"
            );
        }
        assert!(
            results(&idx, "display")
                .iter()
                .any(|hit| matches!(hit, Hit::Command(Command::AdvancedDisplay, ..)))
        );
    }
    #[test]
    fn a_match_brings_its_related_pages_and_our_tool_precedes_the_one_of_windows() {
        let app = |id: &str, name: &str| App {
            id: id.into(),
            name: name.into(),
        };
        let index = Index::new(vec![app("theirs", "Task Manager")]);
        let commands = |text: &str| -> Vec<_> {
            let found = results(&index, text).into_iter();
            found
                .map(|hit| match hit {
                    Hit::Command(cmd, ..) => Some(cmd),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(
            commands("winver"),
            [Command::Winver, Command::About, Command::SystemInformation].map(Some)
        );
        assert_eq!(
            commands("диспетчер"),
            [Command::Processes, Command::Devices, Command::Credentials].map(Some)
        );
        let display = commands("display");
        assert_eq!(display[0], Some(Command::Display));
        let related = Command::Display.related().iter();
        assert!(display[1..].iter().flatten().eq(related));
        let found = results(&index, "task manager");
        assert!(matches!(found[0], Hit::Command(Command::Processes, ..)));
        assert!(matches!(found[1], Hit::App(_)));
        assert_ne!(found[0].rank(), found[1].rank());
    }
    #[test]
    fn a_misspelt_page_is_only_guessed_and_power_is_never_guessed() {
        let found = results(&Index::default(), "blutooth");
        let guess = Hit::Command(Command::Bluetooth, Reason::Typo, 1);
        assert_eq!(format!("{found:?}"), format!("{:?}", [guess]));
        for text in ["restrat", "shutdwon", "перезавантажати", "winvr"] {
            assert!(results(&Index::default(), text).is_empty(), "{text}");
        }
        // Neither a part, nor another layout, nor other letters are enough here.
        for text in [
            "loc",
            "slee",
            "sign o",
            "заблок",
            "вий",
            "дщсл",
            "ыдуз",
            "son",
            "slep",
        ] {
            let power = [Command::Lock, Command::Sleep, Command::SignOut];
            let found = results(&Index::default(), text);
            let mut found = found.iter();
            assert!(
                !found.any(|hit| matches!(hit, Hit::Command(c, ..) if power.contains(c))),
                "{text}"
            );
        }
    }
    #[test]
    fn a_page_that_windows_lists_as_a_program_stands_there_once() {
        let app = |id: &str, name: &str| App {
            id: id.into(),
            name: name.into(),
        };
        let index = Index::new(vec![
            app("windows.immersivecontrolpanel_test!app", "Settings"),
            app("Microsoft.SecHealthUI_test!app", "Windows Security"),
        ]);
        for text in ["settings", "windows security"] {
            let found = results(&index, text);
            assert!(matches!(found[0], Hit::App(_)), "{text}");
            let again = [Command::Settings, Command::Security];
            assert!(
                !(found.iter()).any(|hit| matches!(hit, Hit::Command(c, ..) if again.contains(c))),
                "{text}"
            );
        }
        // The other language finds only the page.
        let found = results(&index, "параметри");
        assert!(matches!(found[0], Hit::Command(Command::Settings, ..)));
    }
    #[test]
    fn real_literal_app_precedes_alias_with_same_name() {
        let index = Index::new(vec![App {
            id: "real".into(),
            name: "Display".into(),
        }]);
        let matches = results(&index, "display");
        assert!(matches!(matches[0], Hit::App(_)));
        assert_eq!(matches[0].rank(), matches[1].rank());
    }
}
