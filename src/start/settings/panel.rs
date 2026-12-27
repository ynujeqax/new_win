use super::*;
use crate::{
    start::cities::{MOST, Place},
    taskbar::{Grouping, Hide, Middle, Options},
};

pub(super) fn encode(bar: Options) -> String {
    let group = match bar.grouping {
        Grouping::Always => "always",
        Grouping::WhenFull => "auto",
        Grouping::Never => "never",
    };
    let middle = match bar.middle {
        Middle::None => "none",
        Middle::NewWindow => "new",
        Middle::Close => "close",
    };
    let hide = match bar.hide {
        Hide::Never => 0,
        Hide::Always => 1,
        Hide::Covered => 2,
    };
    // Written only when changed, so that an earlier version still reads the file.
    let now = [
        bar.cpu,
        bar.gpu,
        bar.keys,
        bar.folders,
        bar.search,
        bar.copies,
        bar.shots,
        bar.switcher,
        bar.displays,
        bar.memory,
        bar.network,
    ];
    let usual = [
        false,
        false,
        Options::KEYS,
        true,
        true,
        true,
        true,
        true,
        false,
        false,
        false,
    ];
    let changed = (0..now.len()).rfind(|&n| now[n] != usual[n]);
    // The first two always stand together, and the cities come after all.
    let count = match bar.cities {
        [None, ..] => changed.map_or(0, |n| n.max(1) + 1),
        _ => now.len(),
    };
    let flags = now[..count].iter().map(|&on| format!("\t{}", u8::from(on)));
    let cities = bar.cities.iter().flatten();
    let more: String = flags
        .chain(cities.map(|city| format!("\t{}", city.name(false))))
        .collect();
    format!(
        "B\t{}\t{}\t{group}\t{middle}\t{}\t{}\t{hide}{more}\n",
        bar.height,
        bar.icon,
        u8::from(bar.desktops),
        u8::from(bar.edge)
    )
}

pub(super) fn decode(line: &str) -> io::Result<Options> {
    let invalid = ErrorKind::InvalidData;
    let mut parts = line.split('\t');
    if parts.next() != Some("B") {
        return Err(invalid.into());
    }
    let height = parts.next().and_then(|v| v.parse().ok()).ok_or(invalid)?;
    let icon = parts.next().and_then(|v| v.parse().ok()).ok_or(invalid)?;
    let grouping = match parts.next() {
        Some("always") => Grouping::Always,
        Some("auto") => Grouping::WhenFull,
        Some("never") => Grouping::Never,
        _ => return Err(invalid.into()),
    };
    let middle = match parts.next() {
        Some("none") => Middle::None,
        Some("new") => Middle::NewWindow,
        Some("close") => Middle::Close,
        _ => return Err(invalid.into()),
    };
    let desktops = flag(parts.next())?;
    let edge = flag(parts.next())?;
    let hide = match parts.next() {
        Some("0") => Hide::Never,
        Some("1") => Hide::Always,
        Some("2") => Hide::Covered,
        _ => return Err(invalid.into()),
    };
    let (cpu, gpu) = match parts.next() {
        None => (false, false),
        cpu => (flag(cpu)?, flag(parts.next())?),
    };
    let keys = match parts.next() {
        None => Options::KEYS,
        keys => flag(keys)?,
    };
    let folders = match parts.next() {
        None => true,
        folders => flag(folders)?,
    };
    let search = match parts.next() {
        None => true,
        search => flag(search)?,
    };
    let copies = match parts.next() {
        None => true,
        copies => flag(copies)?,
    };
    let shots = match parts.next() {
        None => true,
        shots => flag(shots)?,
    };
    let switcher = match parts.next() {
        None => true,
        switcher => flag(switcher)?,
    };
    let displays = match parts.next() {
        None => false,
        displays => flag(displays)?,
    };
    let memory = match parts.next() {
        None => false,
        memory => flag(memory)?,
    };
    let network = match parts.next() {
        None => false,
        network => flag(network)?,
    };
    let mut cities = [None; MOST];
    for (n, name) in parts.enumerate() {
        let city = Place::of(name).filter(|city| !cities.contains(&Some(*city)));
        *cities.get_mut(n).ok_or(invalid)? = Some(city.ok_or(invalid)?);
    }
    Ok(Options {
        height,
        icon,
        grouping,
        middle,
        desktops,
        edge,
        hide,
        cpu,
        gpu,
        memory,
        network,
        keys,
        folders,
        search,
        copies,
        shots,
        switcher,
        displays,
        cities,
    })
}

impl Store {
    /// Changes outside the panel may already have been saved in another component.
    /// Read and merge under the same writer lock as the final replacement.
    pub fn save_taskbar(&self, expected: Options, next: Options) -> io::Result<Snapshot> {
        let lock = acquire(&self.0, "start.lock")?;
        let snapshot = self.load()?;
        if snapshot.settings.taskbar != expected {
            return Err(ErrorKind::WouldBlock.into());
        }
        let settings = Settings {
            taskbar: next,
            ..snapshot.settings.clone()
        };
        self.write_locked(&lock, &snapshot, &settings)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn options_reject_unavailable_sizes_commands_and_non_boolean_flags() {
        let base = "new_win.start\t4\ten\t0\nV\t32\t1\t1\t0\t64\n";
        for row in [
            "B\t40\t28\talways\tnone\t1\t1\t0",
            "B\t48\t255\talways\tnone\t1\t1\t0",
            "B\t255\t24\talways\tnone\t1\t1\t0",
            "B\t48\t24\tunknown\tnone\t1\t1\t0",
            "B\t48\t24\tnever\trun\t1\t1\t0",
            "B\t48\t24\talways\tnone\t2\t1\t0",
            "B\t48\t24\talways\tnone\t1\t1\t3",
            "B\t48\t24\talways\tnone\t1\t1\t0\textra",
            "B\t48\t24\talways\tnone\t1\t1\t0\t1",
            "B\t48\t24\talways\tnone\t1\t1\t0\t1\t1\t2",
            "B\t48\t24\talways\tnone\t1\t1\t0\t1\t1\t0\t2",
            "B\t48\t24\talways\tnone\t1\t1\t0\t1\t1\t0\t0\t2",
            "B\t48\t24\talways\tnone\t1\t1\t0\t1\t1\t0\t0\t0\t2",
            "B\t48\t24\talways\tnone\t1\t1\t0\t1\t1\t0\t0\t0\t0\t2",
            "B\t48\t24\talways\tnone\t1\t1\t0\t1\t1\t0\t0\t0\t0\t0\t2",
            "B\t48\t24\talways\tnone\t1\t1\t0\t1\t1\t0\t0\t0\t0\t0\t0\t2",
            "B\t48\t24\talways\tnone\t1\t1\t0\t1\t1\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0",
            "B\t48\t24\talways\tnone\t1\t1\t0\t0\t0\t1\t1\t1\t1\t1\t1\t0\t0\t0\tAtlantis",
            "B\t48\t24\talways\tnone\t1\t1\t0\t0\t0\t1\t1\t1\t1\t1\t1\t0\t0\t0\tParis\tParis",
            "B\t48\t24\talways\tnone\t1\t1\t0\t0\t0\t1\t1\t1\t1\t1\t1\t0\t0\t0\tParis\tRome\tOslo\tKyiv",
        ] {
            assert_eq!(
                super::super::decode(format!("{base}{row}\n").as_bytes())
                    .unwrap_err()
                    .kind(),
                ErrorKind::InvalidData
            );
        }
        let now = Options::KEYS;
        let changed = format!("0\t0\t0\t{}\n", u8::from(!now));
        let explorer = format!("0\t0\t0\t{}\t0\n", u8::from(now));
        let windows = format!("0\t0\t0\t{}\t1\t0\n", u8::from(now));
        let list = format!("0\t0\t0\t{}\t1\t1\t0\n", u8::from(now));
        for (cpu, gpu, keys, folders, search, copies, end) in [
            (false, false, now, true, true, true, "0\n"),
            (true, false, now, true, true, true, "0\t1\t0\n"),
            (false, false, !now, true, true, true, changed.as_str()),
            (false, false, now, false, true, true, explorer.as_str()),
            (false, false, now, true, false, true, windows.as_str()),
            (false, false, now, true, true, false, list.as_str()),
        ] {
            let opt = Options {
                cpu,
                gpu,
                keys,
                folders,
                search,
                copies,
                ..Default::default()
            };
            let text = encode(opt);
            assert!(text.ends_with(&format!("\t1\t1\t{end}")));
            assert_eq!(decode(text.trim_end()).unwrap(), opt);
        }
        let shots = Options {
            shots: false,
            ..Default::default()
        };
        assert!(encode(shots).ends_with("\t1\t1\t1\t0\n"));
        assert_eq!(decode(encode(shots).trim_end()).unwrap(), shots);
        let switcher = Options {
            switcher: false,
            ..Default::default()
        };
        assert!(encode(switcher).ends_with("\t1\t1\t1\t1\t0\n"));
        assert_eq!(decode(encode(switcher).trim_end()).unwrap(), switcher);
        let displays = Options {
            displays: true,
            ..Default::default()
        };
        assert!(encode(displays).ends_with("\t1\t1\t1\t1\t1\t1\n"));
        assert_eq!(decode(encode(displays).trim_end()).unwrap(), displays);
        let network = Options {
            network: true,
            ..Default::default()
        };
        assert!(encode(network).ends_with("\t1\t1\t1\t1\t0\t0\t1\n"));
        assert_eq!(decode(encode(network).trim_end()).unwrap(), network);
        let cities = Options {
            cities: [Place::of("New York"), Place::of("Tokyo"), None],
            ..Default::default()
        };
        assert!(encode(cities).ends_with("\t1\t1\t1\t1\t0\t0\t0\tNew York\tTokyo\n"));
        assert_eq!(decode(encode(cities).trim_end()).unwrap(), cities);
        for (hide, end) in [(Hide::Always, "\t1\n"), (Hide::Covered, "\t2\n")] {
            let opt = Options {
                hide,
                ..Default::default()
            };
            assert!(encode(opt).ends_with(end));
            assert_eq!(decode(encode(opt).trim_end()).unwrap(), opt);
        }
        for height in Options::HEIGHTS {
            for icon in Options::ICONS {
                for grouping in [Grouping::Always, Grouping::WhenFull, Grouping::Never] {
                    for middle in [Middle::None, Middle::NewWindow, Middle::Close] {
                        let opt = Options {
                            height,
                            icon,
                            grouping,
                            middle,
                            hide: Hide::Always,
                            edge: false,
                            ..Default::default()
                        };
                        let text = encode(opt);
                        assert_eq!(decode(text.trim_end()).unwrap(), opt);
                        let result = super::super::decode(format!("{base}{text}").as_bytes());
                        assert_eq!(result.is_ok(), height >= icon + 16);
                    }
                }
            }
        }
    }
}
