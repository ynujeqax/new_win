//! The made-up computer of the designs. A test build with `NEW_WIN_TEST_SCENE`
//! shows it instead of this one, so a picture of the window can be compared
//! with the design and holds nothing private.
use super::{
    performance::Resource,
    sections::{
        network::Around,
        volumes::{Folder, More},
    },
    *,
};
use new_win::{
    load,
    native::{
        about::{self, About},
        absence::{Absence, Kind::Off},
        adapters::Adapter,
        connections::{self, Connection},
        details::{Detail, Transfer},
        engines::Load,
        file_use::{self, FileUser, Report},
        handles::{self, Handle, Handles, Kind as HandleKind},
        hardware::{Disk, Gpu, Module, Screen, Volume},
        machine::Machine,
        modules::Module as Loaded,
        performance::{self as readings, Reading, Recent},
        process_control::Priority,
        processes::{Process, System},
        sensors::{Device, Kind, Limit, Limits, Sensor},
        services::{self, Service, Start, State},
        sessions,
        signature::{self, Signature, Trust},
        startup::{Entry, Source},
        storage::Health,
        tasks,
    },
    usage,
};
use std::{net::SocketAddr, sync::OnceLock};
use windows::Win32::Storage::FileSystem::FILE_ID_INFO;

const GB: f64 = 1_073_741_824.0;
const MB: f64 = 1_048_576.0;
/// Threads of the processor times 100 ns.
const TICKS: f64 = 16.0 * 1e7;
const BLENDER: &str = r"C:\Program Files\Blender Foundation\Blender 5.0";
const DEMO: &str = r"C:\Demo";
const STARTED: u64 = 134_422_362_600_000_000;

pub(super) fn on() -> bool {
    cfg!(feature = "test-profile") && std::env::var_os("NEW_WIN_TEST_SCENE").is_some()
}

struct App {
    name: &'static str,
    file: &'static str,
    company: &'static str,
    pid: u32,
    count: u32,
    cpu: f64,
    /// Megabytes.
    memory: f64,
    gpu: f64,
    /// Megabytes in a second.
    disk: [f64; 2],
    engine: &'static str,
    efficient: bool,
    threads: u32,
    handles: u32,
}

/// Name, file, company, PID, processes, CPU, memory, GPU, read, written,
/// engine, efficient, threads, handles.
type Line = (
    &'static str,
    &'static str,
    &'static str,
    (u32, u32),
    [f64; 5],
    (&'static str, bool),
    [u32; 2],
);

#[rustfmt::skip]
const APPS: [Line; 21] = [
    ("Blender", "blender.exe", "Blender Foundation", (8240, 4), [18.4, 4368.0, 63.0, 10.6, 32.0], ("3D", false), [133, 824]),
    ("Helium", "helium.exe", "imput", (16832, 12), [3.1, 1732.0, 1.2, 0.3, 0.1], ("3D", true), [57, 1382]),
    ("Visual Studio Code", "Code.exe", "Microsoft Corporation", (12544, 8), [2.6, 1226.0, 0.4, 0.0, 0.1], ("3D", false), [43, 1431]),
    ("Figma", "Figma.exe", "Figma, Inc.", (6516, 6), [1.8, 984.0, 4.4, 0.1, 0.1], ("3D", false), [36, 1270]),
    ("Discord", "Discord.exe", "Discord Inc.", (7348, 5), [1.1, 412.0, 0.8, 0.0, 0.0], ("VideoDecode", true), [20, 677]),
    ("Photos", "Photos.exe", "Microsoft Corporation", (10948, 1), [0.8, 284.0, 0.6, 1.7, 0.4], ("3D", false), [16, 376]),
    ("Warp", "Warp.exe", "Warp", (15604, 4), [0.6, 418.0, 1.6, 0.0, 0.1], ("3D", false), [20, 841]),
    ("Spotify", "Spotify.exe", "Spotify AB", (9688, 6), [0.5, 342.0, 0.2, 0.1, 0.2], ("VideoDecode", false), [18, 366]),
    ("Files", "Files.exe", "new_win", (4788, 2), [0.4, 124.0, 0.1, 0.4, 0.1], ("3D", false), [12, 435]),
    ("System", "System", "", (4, 1), [0.3, 26.0, 0.0, 1.5, 0.8], ("", false), [193, 1826]),
    ("Task Manager", "TaskManager.exe", "new_win", (12540, 1), [0.2, 65.0, 0.2, 0.0, 0.0], ("3D", false), [10, 296]),
    ("Steam", "steam.exe", "Valve Corporation", (13892, 7), [0.1, 305.0, 0.0, 0.1, 0.0], ("", true), [17, 713]),
    ("GitHub Desktop", "GitHubDesktop.exe", "GitHub, Inc.", (1632, 3), [0.1, 312.0, 0.0, 0.0, 0.0], ("", false), [17, 640]),
    ("Notion", "Notion.exe", "Notion Labs, Inc", (16800, 4), [0.1, 268.0, 0.1, 0.1, 0.0], ("3D", false), [16, 864]),
    ("Telegram", "Telegram.exe", "Telegram FZ-LLC", (17916, 1), [0.1, 184.0, 0.0, 0.0, 0.0], ("", false), [13, 305]),
    ("Windows Explorer", "explorer.exe", "Microsoft Corporation", (3704, 1), [0.1, 108.0, 0.0, 0.0, 0.0], ("", false), [11, 1024]),
    ("Audio Device Graph", "audiodg.exe", "Microsoft Corporation", (9448, 1), [0.0, 22.0, 0.0, 0.0, 0.0], ("", false), [9, 185]),
    ("NVIDIA Container", "nvcontainer.exe", "NVIDIA Corporation", (10240, 3), [0.0, 98.0, 0.0, 0.1, 0.0], ("", false), [11, 460]),
    ("Windows Terminal", "WindowsTerminal.exe", "Microsoft Corporation", (11408, 1), [0.0, 83.0, 0.0, 0.0, 0.0], ("", false), [10, 264]),
    ("Settings", "SystemSettings.exe", "Microsoft Corporation", (18160, 1), [0.0, 68.0, 0.0, 0.0, 0.0], ("", false), [10, 398]),
    ("Service Host", "svchost.exe", "Microsoft Corporation", (1008, 82), [0.0, 620.0, 1.0, 0.0, 0.0], ("3D", false), [8, 210]),
];

fn apps() -> impl Iterator<Item = App> {
    let app = |(
        name,
        file,
        company,
        (pid, count),
        load,
        (engine, efficient),
        [threads, handles],
    ): Line| App {
        name,
        file,
        company,
        pid,
        count,
        cpu: load[0],
        memory: load[1],
        gpu: load[2],
        disk: [load[3], load[4]],
        engine,
        efficient,
        threads,
        handles,
    };
    APPS.into_iter().map(app)
}

fn path(file: &str) -> PathBuf {
    if file == "blender.exe" {
        return PathBuf::from(BLENDER).join(file);
    }
    PathBuf::from(DEMO).join(file)
}

pub(super) fn describe(program: &Path) -> version::Description {
    let app = apps().find(|a| path(a.file) == program);
    version::Description {
        name: app.as_ref().map(|a| a.name.into()),
        company: app.map(|a| a.company.into()),
    }
}

/// Seconds since the first look, so that every share stays the same.
fn seconds(at: Instant) -> f64 {
    static START: OnceLock<Instant> = OnceLock::new();
    at.duration_since(*START.get_or_init(|| at)).as_secs_f64()
}

/// The first process of a program carries most of its load.
fn members(app: &App, seconds: f64) -> Vec<Process> {
    (0..app.count)
        .map(|n| {
            let rest = app.count - 1;
            let part = |all: f64| match (n, rest) {
                (0, 0) => all,
                (0, _) => all * 0.8,
                _ => all * 0.2 / f64::from(rest),
            };
            Process {
                pid: app.pid + n * 4,
                name: app.file.into(),
                threads: app.threads,
                started: Some(STARTED + u64::from(app.pid + n)),
                cpu_ticks: Some((part(app.cpu) / 100.0 * TICKS * seconds) as u64),
                working_set: Some((part(app.memory) * MB) as usize),
                handles: Some(app.handles),
                bytes: Some(app.disk.map(|speed| (part(speed) * MB * seconds) as u64)),
                efficient: app.efficient,
                image: (app.pid > 4).then(|| path(app.file)),
            }
        })
        .collect()
}

/// How many of the programs above have a window.
const OPEN: usize = 9;

fn system(seconds: f64) -> System {
    System {
        total_ticks: Some((TICKS * seconds) as u64),
        idle_ticks: Some((TICKS * seconds * 0.68) as u64),
        memory: Some(((32.0 * GB) as u64, (17.8 * GB) as u64)),
        // The first ones have windows, and one of those does not answer.
        windows: (apps().take(OPEN))
            .map(|a| (a.pid, a.name == "Photos"))
            .collect(),
        ..Default::default()
    }
}

pub(super) fn processes() -> Sample {
    let at = Instant::now();
    let seconds = seconds(at);
    let graphics = apps().filter(|a| !a.engine.is_empty()).map(|a| {
        let name = format!(
            "pid_{}_luid_0x0_0x1_phys_0_eng_0_engtype_{}",
            a.pid, a.engine
        );
        (name, a.gpu)
    });
    Sample {
        rows: apps().flat_map(|a| members(&a, seconds)).collect(),
        graphics: Load::from_counters(graphics),
        system: system(seconds),
        at,
    }
}

fn details() -> sections::Data {
    let sample = processes();
    let detail = |process: Process| {
        let own = !matches!(
            &*process.name,
            "System" | "audiodg.exe" | "nvcontainer.exe" | "svchost.exe"
        );
        Detail {
            // As without administrator rights.
            user: match &*process.name {
                "System" => None,
                _ if own => Some("Local user".into()),
                _ => Some("LocalSystem".into()),
            },
            priority: Some(Priority::Normal),
            architecture: Some("x64"),
            services: match &*process.name {
                "svchost.exe" => vec!["DCOM Server Process Launcher".into(), "Power".into()],
                _ => Vec::new(),
            },
            parent: None,
            process,
        }
    };
    let rows = sample.rows.into_iter().map(detail).collect();
    sections::Data::Details(rows, sample.system, sample.at)
}

pub(super) fn transfers() -> (Vec<Transfer>, Instant) {
    let sample = processes();
    let transfer = |p: Process| Transfer {
        pid: p.pid,
        started: p.started,
        name: p.name,
        image: p.image,
        cpu_ticks: p.cpu_ticks,
        bytes: p.bytes,
        paused: false,
        session: None,
    };
    (sample.rows.into_iter().map(transfer).collect(), sample.at)
}

fn startup() -> sections::Data {
    let entries = [
        ("Discord", "Update.exe --processStart Discord.exe", true),
        ("Steam", "steam.exe -silent", true),
        ("Spotify", "Spotify.exe --autostart", false),
        ("Figma", "Figma.exe", false),
        ("Telegram", "Telegram.exe -autostart", true),
        ("NVIDIA", "nvcontainer.exe", true),
        ("GitHub Desktop", "GitHubDesktop.exe", false),
        ("Warp", "Warp.exe", false),
        ("Signal", "Signal.exe", false),
        ("Windows Security", "SecurityHealthSystray.exe", true),
    ];
    let entry = |(name, command, enabled): (&str, &str, bool)| Entry {
        source: Source::UserRun,
        name: name.into(),
        title: None,
        command: command.into(),
        program: Some(path(match name {
            "Discord" => "Discord.exe",
            _ => command.split(' ').next().unwrap_or(command),
        })),
        enabled,
        more: false,
    };
    sections::Data::Startup(entries.map(entry).into(), 0)
}

fn services() -> sections::Data {
    // The processes are those of the list above.
    #[rustfmt::skip]
    let services = [
        ("Audiosrv", "Windows Audio", 1012, "Manages audio for Windows-based programs."),
        ("AudioEndpointBuilder", "Windows Audio Endpoint Builder", 1016, "Manages audio devices for the Windows Audio service."),
        ("BFE", "Base Filtering Engine", 1020, "Manages firewall and IPsec policies and filters network packets."),
        ("BITS", "Background Intelligent Transfer Service", 1024, "Transfers files in the background using idle network bandwidth."),
        ("CryptSvc", "Cryptographic Services", 1028, "Confirms the signatures of Windows files and manages root certificates."),
        ("DcomLaunch", "DCOM Server Process Launcher", 1008, "Launches COM and DCOM servers in response to activation requests."),
        ("Dhcp", "DHCP Client", 1032, "Registers and updates IP addresses and DNS records for this computer."),
        ("Dnscache", "DNS Client", 1036, "Caches Domain Name System names and registers the name of this computer."),
        ("EventLog", "Windows Event Log", 1040, "Manages events and event logs."),
        ("FontCache", "Windows Font Cache Service", 1044, "Improves the performance of programs by caching commonly used font data."),
        ("NlaSvc", "Network Location Awareness", 1048, "Collects and stores configuration information for the network."),
        ("Power", "Power", 1052, "Manages power policy and the delivery of its notifications."),
        ("Schedule", "Task Scheduler", 1056, "Runs automated tasks of this computer at their scheduled times."),
        ("Themes", "Themes", 1060, "Provides user experience theme management."),
        ("WlanSvc", "WLAN AutoConfig", 1064, "Discovers wireless networks and connects this computer to them."),
        ("WSearch", "Windows Search", 1068, "Provides content indexing and search results for files and e-mail."),
        ("Spooler", "Print Spooler", 0, "Spools print jobs and handles the interaction with the printer."),
        ("WbioSrvc", "Windows Biometric Service", 0, "Gives programs access to biometric data without access to the hardware."),
        ("Bonjour Service", "Bonjour Service", 0, ""),
        ("cbdhsvc_a0061", "Clipboard User Service_a0061", 1072, "This user service is used for Clipboard scenarios"),
        ("NVDisplay.ContainerLocalSystem", "NVIDIA Display Container LS", 10240, "Container service for NVIDIA root features"),
        ("RtkAudioUniversalService", "Realtek Audio Universal Service", 10244, "Realtek Audio Universal Service"),
        ("Steam Client Service", "Steam Client Service", 0, "Monitors and updates Steam content."),
    ];
    let program = |name: &str| match name {
        "Bonjour Service" => path("mDNSResponder.exe"),
        "NVDisplay.ContainerLocalSystem" => path("nvcontainer.exe"),
        "RtkAudioUniversalService" => path("RtkAudUService64.exe"),
        "Steam Client Service" => path("steamservice.exe"),
        "Spooler" => PathBuf::from(r"C:\Windows\System32\spoolsv.exe"),
        _ => PathBuf::from(r"C:\Windows\System32\svchost.exe"),
    };
    let service = |(n, (name, title, pid, words)): (usize, (&str, &str, u32, &str))| Service {
        name: name.into(),
        title: title.into(),
        state: if pid > 0 {
            State::Running
        } else {
            State::Stopped
        },
        pid: (pid > 0).then_some(pid),
        can_stop: pid > 0,
        start: Some(if matches!(name, "BITS" | "WbioSrvc") {
            Start::Manual
        } else {
            Start::Automatic
        }),
        account: match n % 2 {
            _ if name.starts_with("cbdhsvc") => None,
            0 => Some(r"NT AUTHORITY\LocalService".into()),
            _ => Some("LocalSystem".into()),
        },
        personal: name.starts_with("cbdhsvc"),
        about: services::About {
            description: (!words.is_empty()).then(|| words.into()),
            program: Some(program(name)),
        },
    };
    sections::Data::Services(services.into_iter().enumerate().map(service).collect())
}

fn connections() -> sections::Data {
    let mut found = Vec::new();
    for (pid, count) in [
        (16832, 14),
        (9688, 4),
        (7348, 5),
        (6516, 4),
        (17916, 3),
        (12544, 2),
    ] {
        let app = apps().find(|a| a.pid == pid);
        for n in 0..count {
            let port = 56112 + found.len() as u16;
            let connection = Connection {
                pid,
                local: SocketAddr::from(([192, 0, 2, 7], port)),
                remote: Some(SocketAddr::from(([203, 0, 113, 18 + n], 443))),
                state: Some(connections::State::Established),
            };
            found.push((connection, app.as_ref().map(|a| a.file.into())));
        }
    }
    // Those that wait for a call: of Windows, and of a program for itself.
    let any = |port| SocketAddr::from(([0, 0, 0, 0], port));
    let own = SocketAddr::from(([127, 0, 0, 1], 8080));
    let tcp = Some(connections::State::Listening);
    for (pid, file, local, state) in [
        (4, "System", any(445), tcp),
        (1284, "svchost.exe", any(135), tcp),
        (1284, "svchost.exe", any(5353), None),
        (7348, "", own, tcp),
    ] {
        let app = apps().find(|a| a.pid == pid);
        let connection = Connection {
            pid,
            local,
            remote: None,
            state,
        };
        found.push((connection, Some(app.map_or(file, |a| a.file).into())));
    }
    // What two programs have left behind.
    for n in 0..2 {
        let connection = Connection {
            pid: 0,
            local: SocketAddr::from(([192, 0, 2, 7], 56200 + n)),
            remote: Some(SocketAddr::from(([203, 0, 113, 40 + n as u8], 443))),
            state: Some(connections::State::Closing),
        };
        found.push((connection, None));
    }
    let around = Around {
        adapter: Adapter {
            id: String::new(),
            luid: 0,
            name: "Wi-Fi".into(),
            addresses: vec![[192, 0, 2, 7].into()],
            gateways: vec![[192, 0, 2, 1].into()],
            dns: vec![[192, 0, 2, 1].into()],
            moved: Some([4_509_715_660, 639_631_360]),
        },
        bars: Some(4),
        internet: Some(true),
    };
    sections::Data::Network(found, vec![around])
}

/// With a second disk that is almost full and does not know its wear.
fn storage() -> sections::Data {
    let mut disks = disks();
    disks.push(Disk {
        number: 1,
        model: Some("WD Blue SA510".into()),
        size: Some((931.0 * GB) as u64),
        bus: Some("SATA"),
        celsius: None,
    });
    let mut volumes = volumes();
    volumes.push(Volume {
        letter: "E:".into(),
        label: "Backup".into(),
        file_system: "NTFS".into(),
        total: (931.0 * GB) as u64,
        free: (46.0 * GB) as u64,
        disk: Some(1),
    });
    let health = Health {
        left: 99,
        failing: false,
        written: (39_424.0 * GB) as u64,
        hours: 2075,
    };
    let more = More {
        health: vec![(0, health)],
        bins: vec![("C:".into(), (3.2 * GB) as u64)],
    };
    sections::Data::Storage(disks, volumes, more)
}

pub(super) fn folders() -> Vec<Folder> {
    let folder = |(icon, en, uk, path, size): (_, _, _, &str, f64)| Folder {
        icon,
        name: (en, uk),
        path: path.into(),
        bytes: (size * GB) as u64,
        partial: false,
    };
    let found = [
        (
            "\u{e896}",
            "Downloads",
            "Завантаження",
            r"C:\Users\user\Downloads",
            48.6,
        ),
        ("\u{e714}", "Videos", "Відео", r"C:\Users\user\Videos", 31.2),
        (
            "\u{e8b9}",
            "Pictures",
            "Зображення",
            r"C:\Users\user\Pictures",
            12.4,
        ),
        (
            "\u{e8a5}",
            "Documents",
            "Документи",
            r"C:\Users\user\Documents",
            6.8,
        ),
        (
            "\u{e823}",
            "Temporary files",
            "Тимчасові файли",
            r"C:\Users\user\Temp",
            2.3,
        ),
    ];
    found.map(folder).into()
}

pub(super) fn machine() -> Machine {
    Machine {
        windows: Some("Windows 11 IoT Enterprise LTSC".into()),
        version: Some("24H2 (26100.10253)".into()),
        processor: Some("AMD Ryzen 7 9700X".into()),
        logical_processors: 16,
        board: Some("ASUS ROG Strix B850-I Gaming WiFi".into()),
        firmware: Some("AMD B850".into()),
        installed_memory: Some((32.0 * GB) as u64),
        uptime: Duration::from_secs(27_000),
        architecture: Some("x64".into()),
        folder: Some(r"C:\Windows".into()),
        installed: Some(system::now() as u64 - 97 * 86_400),
        fast_startup: Some(true),
        power_plan: Some("Balanced".into()),
    }
}

fn disks() -> Vec<Disk> {
    vec![Disk {
        number: 0,
        model: Some("Samsung 990 PRO".into()),
        size: Some((2048.0 * GB) as u64),
        bus: Some("NVMe"),
        celsius: Some(43),
    }]
}

fn volumes() -> Vec<Volume> {
    let volume = |(letter, label, total, free): (&str, &str, f64, f64)| Volume {
        letter: letter.into(),
        label: label.into(),
        file_system: "NTFS".into(),
        total: (total * GB) as u64,
        free: (free * GB) as u64,
        disk: Some(0),
    };
    let volumes = [
        ("C:", "Windows", 512.0, 214.0),
        ("D:", "Projects", 1536.0, 640.0),
    ];
    volumes.map(volume).into()
}

pub(super) fn graphics() -> Vec<Gpu> {
    vec![Gpu {
        luid: (0, 1),
        name: "ASUS Prime GeForce RTX 5070 OC".into(),
        memory: (12.0 * GB) as u64,
    }]
}

pub(super) fn modules() -> Vec<Option<Module>> {
    let module = Module {
        maker: Some("Kingston".into()),
        kind: Some("DDR5"),
        form: Some("DIMM"),
        size: (16.0 * GB) as u64,
        speed: Some(6000),
    };
    vec![Some(module.clone()), Some(module)]
}

fn screens() -> Vec<Screen> {
    vec![Screen {
        name: Some("WOLED".into()),
        width: 2560,
        height: 1440,
        hertz: 240.0,
    }]
}

/// The display runs slower than it could, so the picture has a warning.
fn devices() -> sections::Devices {
    use new_win::{
        native::hardware::{
            Adapter, Card, Case, Chip, Drive, Driver, Firmware, Format, Installed, Link, Panel,
            Plug, Sound, State, Stick,
        },
        taskbar::calendar::Date,
    };
    let driver = |version: &str, (year, month, day)| Driver {
        version: Some(version.into()),
        date: Date::new(year, month, day),
    };
    let stick = |module| Stick {
        module,
        part: Some("KF560C30-16".into()),
        rated: None,
    };
    let adapter = |name: &str, wireless, speed, driver| Adapter {
        device: Installed {
            name: name.into(),
            bus: "PCI".into(),
            link: Some(Link {
                generation: 3,
                lanes: 1,
                most: Some((3, 1)),
            }),
            driver,
        },
        state: Some(State {
            wireless: Some(wireless),
            speed,
        }),
    };
    let sound = |name: &str, output: &str, usual, driver| Sound {
        name: name.into(),
        output: Some(output.into()),
        usual,
        format: Some(Format {
            hertz: 48_000,
            bits: 24,
            channels: 2,
        }),
        driver,
    };
    sections::Devices {
        machine: Machine {
            firmware: Some("1805".into()),
            ..machine()
        },
        chip: Chip {
            cores: Some(8),
            caches: [8 << 20, 32 << 20],
            megahertz: Some(3793),
        },
        firmware: Firmware {
            case: Some(Case::Desktop),
            model: None,
            date: Date::new(2026, 9, 18),
            socket: Some("AM5".into()),
            limit: Some(256 << 30),
            slots: modules().into_iter().map(|m| m.map(stick)).collect(),
        },
        cards: graphics()
            .into_iter()
            .map(|gpu| Card {
                gpu,
                shared: 16 << 30,
                driver: driver("32.0.16.1062", (2026, 11, 20)),
            })
            .collect(),
        drives: disks()
            .into_iter()
            .map(|disk| Drive {
                disk,
                firmware: Some("4B2QJXD7".into()),
                turns: Some(false),
                link: Some(Link {
                    generation: 4,
                    lanes: 4,
                    most: Some((4, 4)),
                }),
                letters: vec!["C:".into(), "D:".into()],
            })
            .collect(),
        panels: screens()
            .into_iter()
            .map(|screen| Panel {
                screen: Screen {
                    hertz: 60.0,
                    ..screen
                },
                inches: Some(26.5),
                plug: Some(Plug::DisplayPort),
                scale: Some(100),
                bits: Some(10),
                hdr: Some(true),
                fastest: Some(240),
            })
            .collect(),
        adapters: vec![
            adapter(
                "MediaTek Wi-Fi 7 MT7925",
                true,
                Some(1_201_000_000),
                driver("5.7.0.6054", (2026, 6, 11)),
            ),
            adapter(
                "Intel(R) Ethernet Controller I226-V",
                false,
                None,
                driver("2.1.5.7", (2025, 9, 3)),
            ),
        ],
        sounds: vec![sound(
            "Realtek USB Audio",
            "Speakers",
            true,
            driver("6.4.0.2426", (2025, 11, 6)),
        )],
    }
}

fn overview() -> system::Overview {
    use new_win::native::{
        absence::Kind::Asleep,
        clock,
        failures::{Failure, Kind},
        installed::Program,
        protection::{Accounts, Health, Protection},
        updates::Updates,
    };
    let now = system::now();
    let today = clock::date(now as u64).and_then(clock::midnight);
    let today = today.map_or(now, |at| at as f64);
    // Hours after the midnight of the day so many days ago.
    let at = |days: f64, hour: f64| today - days * 86_400.0 + hour * 3600.0;
    let absence = |kind, from, to| Absence { kind, from, to };
    let mut absences: Vec<_> = (0..14)
        .map(|n| {
            let (n, late) = (f64::from(n), f64::from(n * 5 % 3) * 0.7);
            absence(Off, at(n + 1.0, 23.1 + late), at(n, 8.2 + late))
        })
        .collect();
    absences.extend([
        absence(Asleep, at(1.0, 12.4), at(1.0, 13.6)),
        absence(Asleep, at(3.0, 14.0), at(3.0, 17.2)),
        absence(Asleep, at(6.0, 11.5), at(6.0, 12.1)),
    ]);
    let failure = |kind, at, until| Failure { kind, at, until };
    let program = |name: &str, days| {
        let on = clock::date((now - f64::from(days) * 86_400.0) as u64);
        on.map(|on| Program {
            name: name.into(),
            on,
        })
    };
    let programs = [
        ("Blender 5.1", 1),
        ("Git", 1),
        ("Helium", 3),
        ("Visual Studio Code", 4),
        ("7-Zip 26.01 (x64)", 6),
        ("Steam", 9),
        ("Spotify", 9),
        ("Discord", 12),
        ("Figma", 15),
        ("Telegram Desktop", 15),
        ("Notion", 21),
        ("GitHub Desktop", 26),
    ];
    system::Overview {
        machine: machine(),
        protection: Protection {
            antivirus: Some(Health::Good),
            firewall: Some(Health::Good),
            accounts: Some(Accounts::Asks),
            secure_boot: Some(true),
            chip: Some(2),
            memory: Some(false),
            updates: Updates {
                last: Some((now - 13.0 * 86_400.0) as u64),
                restart: false,
            },
        },
        absences,
        check: None,
        failures: Some(vec![
            failure(Kind::Crash("Figma.exe".into()), at(9.0, 15.3), None),
            failure(Kind::Crash("Figma.exe".into()), at(5.0, 18.8), None),
            failure(Kind::BlueScreen(0x3b), at(4.0, 13.7), Some(at(4.0, 14.1))),
            failure(Kind::Hang("blender.exe".into()), at(2.0, 20.4), None),
        ]),
        programs: programs
            .iter()
            .filter_map(|&(n, d)| program(n, d))
            .collect(),
        records: (now - 60.0 * 86_400.0, now),
    }
}

/// A calm curve around the value that the page shows as the last one.
fn wave(value: f64, back: f64, seed: f64) -> f64 {
    let at = back * 0.35;
    let shape = (at + seed).sin() * 0.5 + (at * 2.3 + seed * 2.0).sin() * 0.3;
    let end = seed.sin() * 0.5 + (seed * 2.0).sin() * 0.3;
    (value * (1.0 + (shape - end) * 0.35)).max(0.0)
}

#[rustfmt::skip]
const CPU: [f64; 61] = [
    11.0, 15.0, 20.0, 14.0, 21.0, 13.0, 3.0, 7.0, 42.0, 40.0, 35.0, 58.0, 41.0, 41.0, 57.0, 52.0,
    38.0, 55.0, 58.0, 21.0, 36.0, 34.0, 18.0, 33.0, 48.0, 36.0, 21.0, 25.0, 14.0, 24.0, 44.0, 40.0,
    19.0, 27.0, 18.0, 16.0, 28.0, 82.0, 60.0, 61.0, 64.0, 57.0, 69.0, 78.0, 68.0, 74.0, 77.0, 75.0,
    76.0, 91.0, 85.0, 88.0, 81.0, 35.0, 31.0, 35.0, 33.0, 37.0, 32.0, 20.0, 32.0,
];
#[rustfmt::skip]
const GPU: [f64; 61] = [
    3.0, 11.0, 12.0, 3.0, 14.0, 4.0, 3.0, 5.0, 25.0, 18.0, 20.0, 40.0, 16.0, 27.0, 37.0, 28.0,
    20.0, 37.0, 35.0, 12.0, 22.0, 15.0, 3.0, 21.0, 28.0, 13.0, 12.0, 12.0, 38.0, 54.0, 66.0, 57.0,
    50.0, 55.0, 39.0, 48.0, 54.0, 48.0, 40.0, 41.0, 38.0, 27.0, 45.0, 46.0, 81.0, 86.0, 83.0, 76.0,
    83.0, 87.0, 87.0, 93.0, 83.0, 69.0, 77.0, 78.0, 71.0, 81.0, 73.0, 59.0, 73.0,
];

/// The last minute as the design draws it, a wave before that.
fn drawn(points: &[f64; 61], back: f64, seed: f64) -> f64 {
    let point = points.iter().rev().nth(back as usize);
    point
        .copied()
        .unwrap_or_else(|| wave(points[60], back, seed).min(100.0))
}

fn reading(back: f64) -> Reading {
    const CORES: [f64; 16] = [
        52.0, 22.0, 44.0, 32.0, 17.0, 14.0, 65.0, 27.0, 21.0, 37.0, 60.0, 31.0, 22.0, 32.0, 17.0,
        19.0,
    ];
    let cores = CORES.iter().enumerate();
    let gpu = drawn(&GPU, back, 2.0);
    Reading {
        cpu: Some(drawn(&CPU, back, 1.0)),
        cores: cores.map(|(n, v)| Some(wave(*v, back, n as f64))).collect(),
        megahertz: Some(4830.0),
        memory: Some(readings::Memory {
            total: (32.0 * GB) as u64,
            available: ((32.0 - wave(14.2, back * 0.2, 0.5)) * GB) as u64,
            committed: (21.6 * GB) as u64,
            commit_limit: (47.9 * GB) as u64,
            cached: (8.6 * GB) as u64,
            paged_pool: (710.0 * MB) as u64,
            nonpaged_pool: (418.0 * MB) as u64,
            free: Some((9.7 * GB) as u64),
        }),
        // The quiet second ones are there for the choice.
        disks: vec![
            readings::Disk {
                name: "0 C: D:".into(),
                active: Some(wave(13.0, back, 3.0)),
                read: Some(wave(15.2 * MB, back, 4.0)),
                write: Some(wave(34.6 * MB, back, 5.0)),
                seconds_per_transfer: Some(0.0007),
            },
            readings::Disk {
                name: "1 E:".into(),
                active: Some(0.0),
                read: Some(0.0),
                write: Some(0.0),
                seconds_per_transfer: None,
            },
        ],
        networks: vec![
            readings::Network {
                name: "Wi-Fi".into(),
                received: Some(wave(1.1e6, back, 1.5)),
                sent: Some(wave(75_000.0, back, 2.5)),
                bits_per_second: Some(1.2e9),
            },
            readings::Network {
                name: "Ethernet".into(),
                received: Some(1.0),
                sent: Some(0.0),
                bits_per_second: Some(1e9),
            },
        ],
        gpus: vec![readings::Gpu {
            luid: "0x0_0x1".into(),
            name: Some("NVIDIA GeForce RTX 5070".into()),
            load: Some(gpu),
            engines: [
                ("3D", gpu),
                ("Copy", 12.0),
                ("VideoDecode", 4.0),
                ("Compute_0", 31.0),
            ]
            .map(|(name, load)| (name.into(), wave(load, back, load)))
            .into(),
            dedicated: Some(8.4 * GB),
        }],
    }
}

/// The shares of CPU, memory and graphics and the traffic of the last seconds.
pub(super) fn trends(seconds: usize) -> Vec<[f32; 4]> {
    let at = |back: usize| {
        let r = reading(back as f64);
        let memory = r
            .memory
            .map_or(0.0, |m| 1.0 - m.available as f64 / m.total as f64);
        let traffic = wave(48.9 * MB, back as f64, 5.0);
        let share = |v: Option<f64>| v.unwrap_or(0.0) / 100.0;
        [share(r.cpu), memory, share(r.graphics()), traffic].map(|v| v as f32)
    };
    (1..=seconds).rev().map(at).collect()
}

/// The last minute, one reading a second.
pub(super) fn minute(end: Instant) -> Recent {
    let mut recent = Recent::default();
    for back in (0..=60).rev() {
        if let Some(at) = end.checked_sub(Duration::from_secs(back)) {
            recent.push(at, reading(back as f64));
        }
    }
    recent
}

/// Thirty days with one night off in each.
pub(super) fn load() -> load::History {
    let mut history = load::History::default();
    let now = timeline::now();
    let mut back = 2_592_000.0;
    while back > 30.0 {
        // Away for 7 h 6 min, ten hours before now.
        let day = back % 86_400.0;
        if !(18_000.0..43_560.0).contains(&day) {
            let reading = reading(back / 900.0);
            let values = Resource::ALL.map(|r| r.load(&reading));
            history.record(now - back, now - back + 30.0, values);
        }
        back -= 30.0;
    }
    history
}

/// The nights without records.
pub(super) fn absences() -> Vec<Absence> {
    let night = |n: i32| {
        let end = timeline::now() - 86_400.0 * f64::from(n);
        Absence {
            kind: Off,
            from: end - 43_560.0,
            to: end - 18_000.0,
        }
    };
    (0..30).rev().map(night).collect()
}

pub(super) fn history() -> usage::History {
    let mut history = usage::History::new(false);
    #[rustfmt::skip]
    let used = [
        ("blender.exe", 2262, 418, 12.0, 521.0),
        ("helium.exe", 1752, 220, 51.8, 61.3),
        ("Code.exe", 1496, 171, 6.7, 19.4),
        ("Figma.exe", 1298, 154, 9.5, 6.8),
        ("steam.exe", 987, 86, 62.7, 73.4),
        ("Warp.exe", 703, 92, 1.8, 27.4),
        ("Discord.exe", 612, 128, 3.1, 2.6),
        ("Files.exe", 566, 37, 91.0, 84.2),
        ("Spotify.exe", 440, 72, 12.9, 5.6),
        ("Notion.exe", 221, 46, 0.32, 0.4),
        ("TaskManager.exe", 136, 18, 0.1, 0.32),
        ("Photos.exe", 118, 24, 4.2, 0.18),
        ("Telegram.exe", 58, 19, 1.1, 0.58),
        ("GitHubDesktop.exe", 45, 11, 2.3, 2.1),
    ];
    // Work goes on in the daytime, and on some days nobody is there.
    let now = usage::hour();
    // Some of the days are longer than others.
    let work = |hour: &u64| {
        let (ago, long) = (now / 24 - hour / 24, 6 + hour / 24 * 7 % 11);
        ![5, 12, 13, 21].contains(&ago) && (6..6 + long).contains(&(hour % 24))
    };
    // An hour has up to six parts of ten minutes.
    let parts = (now.saturating_sub(28 * 24)..=now).filter(work);
    let parts = parts.flat_map(|hour| std::iter::repeat_n(hour, 3 + (hour * 7 % 4) as usize));
    let parts: Vec<_> = parts.collect();
    let mut at = 0;
    for (file, focus, processor, read, written) in used {
        let all = [focus * 60, processor * 60]
            .into_iter()
            .chain([read, written].map(|n| (n * GB) as u64));
        let all: Vec<_> = all.collect();
        let count = focus.div_ceil(10);
        for n in 0..count {
            // The sums stay exact.
            let share = |i: usize| {
                let end = |n: u64| (u128::from(all[i]) * u128::from(n) / u128::from(count)) as u64;
                end(n + 1) - end(n)
            };
            let totals = usage::Totals {
                focus: Duration::from_secs(share(0)),
                processor: Duration::from_secs(share(1)),
                read: share(2),
                written: share(3),
            };
            // One program comes back every other day.
            at = (at + 43) % parts.len();
            history.record(parts[at], &path(file), totals);
        }
    }
    history
}

/// Now, lowest and highest value of every sensor.
type Values = &'static [(Sensor, [f64; 3])];

#[rustfmt::skip]
const SENSORS: [(Kind, &str, Values); 3] = [
    (Kind::Processor, "AMD Ryzen 7 9700X", &[
        (Sensor::Load, [18.0, 2.0, 96.0]),
        (Sensor::Temperature, [62.0, 39.0, 82.0]),
        (Sensor::Clock, [4.83e9, 0.62e9, 5.47e9]),
        (Sensor::Power, [67.0, 19.0, 104.0]),
        (Sensor::Fan, [f64::NAN; 3]),
    ]),
    (Kind::Graphics, "NVIDIA GeForce RTX 5070", &[
        (Sensor::Load, [62.0, 1.0, 99.0]),
        (Sensor::Temperature, [68.0, 34.0, 75.0]),
        (Sensor::Clock, [2.595e9, 0.21e9, 2.73e9]),
        (Sensor::Power, [185.0, 14.0, 235.0]),
        (Sensor::Memory, [8.4 * GB, 0.9 * GB, 10.5 * GB]),
        (Sensor::Fan, [1312.0, 0.0, 1688.0]),
    ]),
    (Kind::Disk, "Samsung 990 PRO", &[
        (Sensor::Temperature, [43.0, 32.0, 57.0]),
        (Sensor::Read, [15.2 * MB, 0.0, 2814.0 * MB]),
        (Sensor::Write, [34.6 * MB, 0.0, 1330.0 * MB]),
    ]),
];

/// What these devices say about themselves, by their places above.
pub(super) fn limits() -> Limits {
    let limit = |n: usize, sensor, warning, most| {
        let limit = Limit {
            warning,
            most: Some(most),
        };
        (format!("scene {n}"), sensor, limit)
    };
    vec![
        limit(1, Sensor::Temperature, Some(88.0), 90.0),
        limit(1, Sensor::Memory, None, 12.0 * GB),
        limit(1, Sensor::Fan, None, 3200.0),
        limit(2, Sensor::Temperature, Some(82.0), 85.0),
    ]
}

/// The values of a moment in the past, 0 is now. The two earliest moments hold
/// the lowest and the highest value.
pub(super) fn sensors(back: f64) -> Vec<Device> {
    let device = |(n, (kind, name, sensors)): (usize, (Kind, &str, Values))| {
        let value = |(sensor, [now, low, high]): &(Sensor, [f64; 3])| {
            let value = match back {
                62.0.. => *high,
                61.0.. => *low,
                _ => {
                    // The curve stays between the two.
                    let room = (high - now).min(now - low);
                    now + (wave(1.0, back, now % 7.0) - 1.0) * room / 0.6
                }
            };
            (*sensor, now.is_finite().then_some(value))
        };
        Device {
            id: match kind {
                // The number of `disks`.
                Kind::Disk => "disk 0 scene".into(),
                _ => format!("scene {n}"),
            },
            kind,
            name: Some(name.into()),
            sensors: sensors.iter().map(value).collect(),
        }
    };
    SENSORS.into_iter().enumerate().map(device).collect()
}

/// From here on one process. Without the scene each of these asks Windows.
pub(super) fn identity(pid: u32) -> Option<(u64, Option<PathBuf>)> {
    if !on() {
        return processes::identity(pid);
    }
    let found = processes().rows.into_iter().find(|p| p.pid == pid)?;
    Some((found.started?, found.image))
}

pub(super) fn some(wanted: impl Fn(u32) -> bool) -> Result<Vec<Process>> {
    if !on() {
        return Ok(processes::snapshot_where(wanted)?);
    }
    let mut rows = processes().rows;
    rows.retain(|p| wanted(p.pid));
    Ok(rows)
}

pub(super) fn about(pid: u32, started: u64, image: Option<&Path>) -> io::Result<About> {
    if !on() {
        return about::read(pid, started, image);
    }
    let explorer = processes().rows.into_iter().find(|p| p.pid == 3704);
    Ok(About {
        command: image.map(|i| format!(r#""{}" "D:\Projects\Orbit\Orbit.blend""#, i.display())),
        parent: explorer.filter(|p| p.pid != pid),
        user: Some("Local user".into()),
        handles: apps().find(|a| a.pid == pid).map(|a| a.handles),
        signature: image.map(signature),
        version: Some("5.0.0".into()),
        architecture: Some("64-bit"),
        elevated: Some(false),
        priority: Some(Priority::Normal),
        processors: Some((0xffff, 0xffff)),
        efficiency: Some(false),
    })
}

pub(super) fn signature(path: &Path) -> Signature {
    if !on() {
        return signature::read(path);
    }
    let windows = path.starts_with(r"C:\Windows");
    let publisher = match path.file_name().and_then(|n| n.to_str()) {
        Some("blender.exe") => Some("Blender Foundation"),
        Some("Photos.exe") => Some("Microsoft"),
        Some("python311.dll") => Some("Python Software Foundation"),
        Some("mDNSResponder.exe") => Some("Apple Inc."),
        Some("RtkAudUService64.exe") => Some("Realtek Semiconductor Corp."),
        Some("steam.exe" | "steamservice.exe") => Some("Valve Corp."),
        Some("SecurityHealthSystray.exe") => Some("Microsoft Windows"),
        _ if windows => Some("Microsoft Windows"),
        _ => {
            let app = apps().find(|a| PathBuf::from(DEMO).join(a.file) == path);
            app.map(|a| a.company).filter(|name| !name.is_empty())
        }
    };
    Signature {
        trust: publisher.map_or(Trust::Unknown, |_| Trust::Valid),
        publisher: publisher.map(str::to_owned),
    }
}

pub(super) fn loaded(pid: u32, started: u64) -> io::Result<Vec<Loaded>> {
    if !on() {
        return new_win::native::modules::list(pid, started);
    }
    const SYSTEM: &str = r"C:\Windows\System32";
    const NAMES: [(&str, &str, &str); 12] = [
        (BLENDER, "blender.exe", "5.0.0"),
        (SYSTEM, "ntdll.dll", "10.0.26100"),
        (SYSTEM, "KERNEL32.DLL", "10.0.26100"),
        (SYSTEM, "KERNELBASE.dll", "10.0.26100"),
        (SYSTEM, "USER32.dll", "10.0.26100"),
        (SYSTEM, "opengl32.dll", "10.0.26100"),
        (BLENDER, "OpenImageDenoise.dll", "2.3.0"),
        (BLENDER, "OpenColorIO.dll", "2.4.1"),
        (BLENDER, "OpenEXRCore.dll", "3.3.2"),
        (BLENDER, "python311.dll", "3.11"),
        (SYSTEM, "dwmapi.dll", "10.0.26100"),
        (SYSTEM, "dxgi.dll", "10.0.26100"),
    ];
    let named = NAMES.map(|(folder, name, version)| (folder, name.to_owned(), version));
    let rest = (13..=312).map(|n| (SYSTEM, format!("module{n}.dll"), "10.0.26100"));
    let all = named.into_iter().chain(rest);
    Ok(all
        .map(|(folder, name, version)| Loaded {
            path: Path::new(folder).join(name),
            version: Some(version.into()),
        })
        .collect())
}

pub(super) fn handles(pid: u32, started: u64) -> io::Result<Handles> {
    if !on() {
        return handles::list(pid, started);
    }
    const NAMED: [(HandleKind, &str, &str, u32, usize); 12] = [
        (
            HandleKind::File,
            "File",
            r"D:\Projects\Orbit\Renders\Orbit_Hero.png",
            3,
            0x1ac,
        ),
        (
            HandleKind::File,
            "File",
            r"D:\Projects\Orbit\Orbit.blend",
            3,
            0x1f8,
        ),
        (
            HandleKind::File,
            "File",
            r"D:\Projects\Orbit\Textures\Titanium.exr",
            1,
            0x2bc,
        ),
        (
            HandleKind::File,
            "File",
            r"D:\Projects\Orbit\Textures\Softbox_01.hdr",
            1,
            0x324,
        ),
        (HandleKind::Folder, "File", r"D:\Projects\Orbit", 1, 0x354),
        (
            HandleKind::Other,
            "Event",
            r"Local\RenderQueue",
            0x10_0000,
            0x360,
        ),
        (
            HandleKind::Section,
            "Section",
            r"Local\ShaderCache",
            4,
            0x48c,
        ),
        (
            HandleKind::Key,
            "Key",
            r"HKCU\Software\Blender Foundation",
            1,
            0x52c,
        ),
        (HandleKind::Process, "Process", "PID 8240", 0x1000, 0x6a0),
        (
            HandleKind::Folder,
            "File",
            r"C:\Users\Local\Blender\5.0\config",
            1,
            0x830,
        ),
        (HandleKind::Other, "Timer", "", 0x10_0000, 0x8a8),
        (
            HandleKind::Folder,
            "File",
            r"D:\Projects\Orbit\Renders",
            3,
            0x8dc,
        ),
    ];
    let handle =
        |(kind, kind_name, name, access, value): (HandleKind, &str, &str, u32, usize)| Handle {
            value,
            // The viewer of the picture only reads it.
            access: if pid == 8240 { access } else { access & !2 },
            kind,
            kind_name: kind_name.into(),
            name: (!name.is_empty()).then(|| name.into()),
        };
    let rest = (12..824).map(|n| (HandleKind::Other, "Event", "", 0x10_0000, 0x900 + n * 4));
    Ok(Handles {
        found: NAMED.into_iter().chain(rest).map(handle).collect(),
        unavailable: 0,
    })
}

pub(super) fn windows(pid: u32, started: u64) -> Vec<String> {
    if !on() {
        let found = tasks::for_process(pid, started).unwrap_or_default();
        return found.into_iter().map(|t| t.title).collect();
    }
    match pid {
        8240 => vec!["Orbit.blend".into()],
        10948 => vec!["Orbit_Hero.png".into()],
        _ => Vec::new(),
    }
}

/// The size of the checked file.
pub(super) const PICTURE: u64 = 19_293_798;

/// The checked file does not exist. A picture beside the program stands for it.
pub(super) fn picture() -> Option<PathBuf> {
    on().then(|| std::env::current_exe().ok())??
        .with_file_name("scene.png")
        .into()
}

/// Who uses a file. Its name can ask for an answer without anybody and for one
/// that Windows did not give in full.
pub(super) fn users(path: &Path) -> io::Result<(FILE_ID_INFO, Report)> {
    if !on() {
        return file_use::inspect_with_identity(path);
    }
    let name = path.to_string_lossy();
    let user = |pid, name: &str, changed| FileUser {
        pid,
        started: identity(pid).map_or(0, |(started, _)| started + changed),
        application: name.into(),
        service: String::new(),
    };
    let users = if name.contains("free") {
        Vec::new()
    } else {
        let partial = u64::from(name.contains("partial"));
        vec![user(8240, "Blender", 0), user(10948, "Photos", partial)]
    };
    Ok((
        FILE_ID_INFO::default(),
        Report {
            users,
            // Denied without higher rights.
            reboot_reasons: u32::from(name.contains("partial")),
        },
    ))
}

/// None for a page that does not read through a worker of its own.
pub(super) fn section(section: Section) -> Option<sections::Data> {
    Some(match section {
        Section::Startup => startup(),
        Section::Users => {
            // The number of a real session is needed, its user is not.
            let mut sessions = sessions::list().ok()?;
            sessions.truncate(1);
            let sample = processes();
            let usage = |mut session: sessions::Session| {
                session.user = "Local user".into();
                session.active = true;
                sections::Usage {
                    session,
                    administrator: Some(true),
                    members: sample.rows.clone(),
                }
            };
            let users = sessions.into_iter().map(usage).collect();
            sections::Data::Users(users, sample)
        }
        Section::Details => details(),
        Section::Services => services(),
        Section::Network => connections(),
        Section::Storage => storage(),
        Section::Hardware => sections::Data::Hardware(Box::new(devices())),
        Section::System => sections::Data::System(Box::new(overview())),
        _ => return None,
    })
}
