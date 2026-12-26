//! Installed devices, read once per request. Disks are asked without access to
//! their contents, no handle stays open, and no serial numbers are read.
mod devices;
mod firmware;
mod network;
mod panels;
mod sound;
pub use devices::{Driver, Installed, Link};
pub use firmware::{Case, Firmware, Module, Stick, read as firmware, slots};
pub use network::{Adapter, State, adapters};
pub use panels::{Panel, Plug, panels};
pub use sound::{Format, Sound, sounds};
use std::{fs::File, io, os::windows::io::AsRawHandle, path::Path, time::Instant};
use windows::{
    Win32::{
        Devices::DeviceAndDriverInstallation::GUID_DEVCLASS_DISPLAY,
        Foundation::HANDLE,
        Graphics::Dxgi::*,
        Storage::FileSystem::*,
        System::{
            Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SetThreadErrorMode, THREAD_ERROR_MODE},
            IO::DeviceIoControl,
            Ioctl::*,
            SystemInformation::*,
            WindowsProgramming::{DRIVE_FIXED, DRIVE_REMOVABLE},
        },
    },
    core::HSTRING,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Disk {
    pub number: u32,
    pub model: Option<String>,
    pub size: Option<u64>,
    pub bus: Option<&'static str>,
    pub celsius: Option<i16>,
}

/// A disk with what only the list of the hardware shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Drive {
    pub disk: Disk,
    pub firmware: Option<String>,
    /// Whether it has to wait for a turning plate.
    pub turns: Option<bool>,
    pub link: Option<Link>,
    /// The letters of its volumes.
    pub letters: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Volume {
    /// For example "C:".
    pub letter: String,
    pub label: String,
    pub file_system: String,
    pub total: u64,
    /// What this user may still write, with quotas.
    pub free: u64,
    /// Missing when the volume spans several disks.
    pub disk: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gpu {
    /// High and low part of the number that Windows gives an adapter.
    pub luid: (i32, u32),
    pub name: String,
    pub memory: u64,
}

/// A graphics card with what only the list of the hardware shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    pub gpu: Gpu,
    /// The part of the usual memory that it may take.
    pub shared: u64,
    pub driver: Driver,
}

/// What a processor is made of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Chip {
    pub cores: Option<usize>,
    /// Bytes of the second and the third level.
    pub caches: [u64; 2],
    /// The speed that it always keeps under load.
    pub megahertz: Option<u32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Screen {
    pub name: Option<String>,
    pub width: u32,
    pub height: u32,
    pub hertz: f64,
}

pub(super) fn device(path: &str) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .access_mode(0)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0)
        .open(Path::new(path))
}

/// Fills `output` and returns the number of bytes that Windows wrote.
fn ask(
    file: &File,
    code: u32,
    input: Option<&STORAGE_PROPERTY_QUERY>,
    output: &mut [u64],
) -> Option<usize> {
    let mut written = 0;
    unsafe {
        DeviceIoControl(
            HANDLE(file.as_raw_handle()),
            code,
            input.map(|q| (q as *const STORAGE_PROPERTY_QUERY).cast()),
            input.map_or(0, |_| size_of::<STORAGE_PROPERTY_QUERY>() as u32),
            Some(output.as_mut_ptr().cast()),
            size_of_val(output) as u32,
            Some(&mut written),
            None,
        )
    }
    .ok()?;
    Some(written as usize)
}

/// Eight-byte cells keep every structure below aligned.
fn answer<T: Copy>(output: &[u64], written: usize) -> Option<T> {
    if written < size_of::<T>() || size_of_val(output) < size_of::<T>() || align_of::<T>() > 8 {
        return None;
    }
    Some(unsafe { *output.as_ptr().cast() })
}

// The names come from Windows.
#[allow(non_upper_case_globals)]
fn bus(kind: STORAGE_BUS_TYPE) -> Option<&'static str> {
    Some(match kind {
        BusTypeNvme => "NVMe",
        BusTypeSata => "SATA",
        BusTypeAta => "ATA",
        BusTypeUsb => "USB",
        BusTypeSd => "SD",
        BusTypeMmc => "MMC",
        BusTypeUfs => "UFS",
        BusTypeSas => "SAS",
        BusTypeScsi => "SCSI",
        BusTypeRAID => "RAID",
        BusTypeSpaces => "Storage Spaces",
        BusTypeVirtual | BusTypeFileBackedVirtual => "VHD",
        _ => return None,
    })
}

fn text_at(bytes: &[u8], offset: u32) -> Option<String> {
    let rest = bytes.get(offset as usize..).filter(|_| offset > 0)?;
    let end = rest.iter().position(|&b| b == 0).unwrap_or(rest.len());
    let text = String::from_utf8_lossy(&rest[..end]).trim().to_owned();
    (!text.is_empty()).then_some(text)
}

fn property<T: Copy>(
    file: &File,
    id: STORAGE_PROPERTY_ID,
    output: &mut [u64],
) -> Option<(T, usize)> {
    let query = STORAGE_PROPERTY_QUERY {
        PropertyId: id,
        QueryType: PropertyStandardQuery,
        ..Default::default()
    };
    let written = ask(file, IOCTL_STORAGE_QUERY_PROPERTY, Some(&query), output)?;
    Some((answer(output, written)?, written))
}

fn physical(number: u32) -> Option<File> {
    device(&format!(r"\\.\PhysicalDrive{number}")).ok()
}

/// What a disk has done since Windows counts it.
pub(super) struct Work {
    pub path: String,
    pub number: u32,
    pub at: Instant,
    pub counts: DISK_PERFORMANCE,
}

impl Work {
    /// How long the disk had nothing to do and the moment, in units of 100 ns.
    pub fn times(&self) -> (i64, i64) {
        (self.counts.IdleTime, self.counts.QueryTime)
    }
}

/// This does not wake a disk that sleeps.
pub(super) fn disk_work() -> Vec<Work> {
    let work = |path: String| {
        let file = device(&path).ok()?;
        let mut output = [0; size_of::<DISK_PERFORMANCE>().div_ceil(8)];
        let written = ask(&file, IOCTL_DISK_PERFORMANCE, None, &mut output)?;
        let at = Instant::now();
        Some(Work {
            number: number(&file)?,
            counts: answer(&output, written)?,
            path,
            at,
        })
    };
    let paths = devices::disk_paths().into_iter();
    paths.filter_map(work).collect()
}

/// The disks behind every drive letter. A volume can span several.
pub(super) fn disk_letters() -> Vec<(char, Vec<u32>)> {
    letters()
        .filter(|&letter| local(letter))
        .filter_map(|letter| {
            let file = device(&format!(r"\\.\{letter}:")).ok()?;
            Some((
                letter,
                number(&file).map_or_else(|| parts(&file), |n| vec![n]),
            ))
        })
        .collect()
}

/// The disks of a volume that spans several of them.
fn parts(volume: &File) -> Vec<u32> {
    let mut output = [0; 128];
    let code = IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS;
    let written = ask(volume, code, None, &mut output).unwrap_or_default();
    let Some(found) = answer::<VOLUME_DISK_EXTENTS>(&output, written) else {
        return Vec::new();
    };
    let first = std::mem::offset_of!(VOLUME_DISK_EXTENTS, Extents);
    let room = (written - first) / size_of::<DISK_EXTENT>();
    let count = room.min(found.NumberOfDiskExtents as usize);
    let all = unsafe {
        let all = output
            .as_ptr()
            .cast::<u8>()
            .add(first)
            .cast::<DISK_EXTENT>();
        std::slice::from_raw_parts(all, count)
    };
    all.iter().map(|part| part.DiskNumber).collect()
}

/// Now, and where the disk itself calls it too warm and dangerous.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Heat {
    pub celsius: Option<i16>,
    pub warning: Option<i16>,
    pub critical: Option<i16>,
}

fn heat_of(file: &File) -> Heat {
    type Answer = STORAGE_TEMPERATURE_DATA_DESCRIPTOR;
    let found = property::<Answer>(file, StorageDeviceTemperatureProperty, &mut [0; 128]);
    // 0x8000 means that the sensor has no reading. A limit of zero is none.
    let limit = |t: i16| (t > 0).then_some(t);
    found.map_or_else(Heat::default, |(found, _)| Heat {
        celsius: Some(found.TemperatureInfo[0].Temperature)
            .filter(|t| found.InfoCount > 0 && *t != i16::MIN),
        warning: limit(found.WarningTemperature),
        critical: limit(found.CriticalTemperature),
    })
}

pub fn heat(number: u32) -> Heat {
    physical(number).map_or_else(Heat::default, |file| heat_of(&file))
}

/// A disk with the revision of its firmware.
fn disk(number: u32) -> Option<(Disk, Option<String>)> {
    let file = physical(number)?;
    let mut output = [0u64; 128];
    let mut model = None;
    let mut kind = None;
    let mut revision = None;
    if let Some((found, written)) =
        property::<STORAGE_DEVICE_DESCRIPTOR>(&file, StorageDeviceProperty, &mut output)
    {
        let bytes: Vec<u8> = output.iter().flat_map(|n| n.to_ne_bytes()).collect();
        let bytes = &bytes[..written.min(bytes.len())];
        model = text_at(bytes, found.ProductIdOffset);
        // A SATA disk reports "ATA" or nothing as its vendor.
        if let Some(vendor) = text_at(bytes, found.VendorIdOffset).filter(|v| v != "ATA") {
            model = Some(model.map_or(vendor.clone(), |model| format!("{vendor} {model}")));
        }
        revision = text_at(bytes, found.ProductRevisionOffset);
        kind = bus(found.BusType);
    }
    let size = ask(&file, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, None, &mut output)
        .and_then(|written| answer::<DISK_GEOMETRY_EX>(&output, written))
        .and_then(|g| u64::try_from(g.DiskSize).ok());
    let disk = Disk {
        number,
        model,
        size,
        bus: kind,
        celsius: heat_of(&file).celsius,
    };
    Some((disk, revision))
}

// shortcut: numbers above 31 are not looked for, list the device interfaces
// when a computer with more disks matters.
const NUMBERS: std::ops::Range<u32> = 0..32;

pub fn disks() -> Vec<Disk> {
    NUMBERS.filter_map(|n| Some(disk(n)?.0)).collect()
}

/// The number of a disk or of the disk that holds a volume.
fn number(file: &File) -> Option<u32> {
    let mut output = [0u64; 4];
    let written = ask(file, IOCTL_STORAGE_GET_DEVICE_NUMBER, None, &mut output)?;
    let found = answer::<STORAGE_DEVICE_NUMBER>(&output, written)?;
    Some(found.DeviceNumber)
}

pub fn drives() -> Vec<Drive> {
    let links = devices::disk_links(number);
    let volumes = volumes();
    let more = |(disk, firmware): (Disk, Option<String>)| {
        let own = volumes.iter().filter(|v| v.disk == Some(disk.number));
        let turns = physical(disk.number).and_then(|file| {
            type Answer = DEVICE_SEEK_PENALTY_DESCRIPTOR;
            property::<Answer>(&file, StorageDeviceSeekPenaltyProperty, &mut [0; 4])
        });
        Drive {
            letters: own.map(|v| v.letter.clone()).collect(),
            link: links.iter().find(|l| l.0 == disk.number).map(|l| l.1),
            turns: turns.map(|(found, _)| found.IncursSeekPenalty),
            firmware,
            disk,
        }
    };
    NUMBERS.filter_map(disk).map(more).collect()
}

fn root(letter: char) -> HSTRING {
    HSTRING::from(format!("{letter}:\\"))
}

/// A network drive could answer slowly or never.
fn local(letter: char) -> bool {
    let kind = unsafe { GetDriveTypeW(&root(letter)) };
    matches!(kind, DRIVE_FIXED | DRIVE_REMOVABLE)
}

/// Those that are in use now.
fn letters() -> impl Iterator<Item = char> {
    let mask = unsafe { GetLogicalDrives() };
    let all = ('A'..='Z').enumerate();
    all.filter_map(move |(n, letter)| (mask & 1 << n != 0).then_some(letter))
}

fn volume(letter: char) -> Option<Volume> {
    if !local(letter) {
        return None;
    }
    let root = root(letter);
    let (mut label, mut system) = ([0u16; 261], [0u16; 261]);
    let (mut free, mut total) = (0, 0);
    unsafe {
        GetVolumeInformationW(&root, Some(&mut label), None, None, None, Some(&mut system)).ok()?;
        GetDiskFreeSpaceExW(&root, Some(&mut free), Some(&mut total), None).ok()?;
    }
    let text = |data: &[u16]| {
        let end = data.iter().position(|&c| c == 0).unwrap_or(data.len());
        String::from_utf16_lossy(&data[..end])
    };
    let disk = device(&format!(r"\\.\{letter}:"));
    let disk = disk.ok().and_then(|file| number(&file));
    Some(Volume {
        letter: format!("{letter}:"),
        label: text(&label),
        file_system: text(&system),
        total,
        free,
        disk,
    })
}

pub fn volumes() -> Vec<Volume> {
    let mut before = THREAD_ERROR_MODE::default();
    // An empty card reader must not open a system message.
    let quiet = unsafe { SetThreadErrorMode(SEM_FAILCRITICALERRORS, Some(&mut before)) };
    let found = letters().filter_map(volume).collect();
    if quiet.is_ok() {
        let _ = unsafe { SetThreadErrorMode(before, None) };
    }
    found
}

pub fn graphics() -> Vec<Gpu> {
    video().into_iter().map(|(gpu, _)| gpu).collect()
}

pub fn cards() -> Vec<Card> {
    let devices = devices::of_class(GUID_DEVCLASS_DISPLAY);
    let card = |(gpu, shared): (Gpu, u64)| {
        let device = devices.iter().find(|device| device.name == gpu.name);
        // The only one can have another name for DirectX.
        let device = device.or(devices.first().filter(|_| devices.len() == 1));
        Card {
            driver: device.map(|d| d.driver.clone()).unwrap_or_default(),
            gpu,
            shared,
        }
    };
    video().into_iter().map(card).collect()
}

/// The adapters with the usual memory that they may take.
fn video() -> Vec<(Gpu, u64)> {
    let mut found = Vec::new();
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
        return found;
    };
    for n in 0.. {
        let Ok(adapter) = (unsafe { factory.EnumAdapters1(n) }) else {
            break;
        };
        let Ok(about) = (unsafe { adapter.GetDesc1() }) else {
            continue;
        };
        // The basic renderer of Windows does not always carry the software flag.
        let basic = (about.VendorId, about.DeviceId) == (0x1414, 0x8c);
        if !basic && about.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0 {
            let name = String::from_utf16_lossy(&about.Description);
            let gpu = Gpu {
                luid: (about.AdapterLuid.HighPart, about.AdapterLuid.LowPart),
                name: name.trim_end_matches('\0').trim().to_owned(),
                memory: about.DedicatedVideoMemory as u64,
            };
            found.push((gpu, about.SharedSystemMemory as u64));
        }
    }
    found
}

pub fn chip() -> Chip {
    let caches = relations::<CACHE_RELATIONSHIP>(RelationCache);
    // The code and the data of the higher levels are together.
    let size = |level| {
        let own = caches.iter().filter(|cache| cache.Level == level);
        own.map(|cache| u64::from(cache.CacheSize)).sum()
    };
    Chip {
        cores: Some(topology().len()).filter(|&count| count > 0),
        caches: [size(2), size(3)],
        megahertz: super::machine::megahertz(),
    }
}

/// The logical processors of every core as their group and number. Empty when
/// Windows does not tell.
pub fn topology() -> Vec<Vec<(u16, u32)>> {
    let cores = relations::<PROCESSOR_RELATIONSHIP>(RelationProcessorCore).into_iter();
    let numbers = |core: PROCESSOR_RELATIONSHIP| {
        // A core belongs to one group, so its first mask is the only one.
        let owner = core.GroupMask[0];
        let numbers = (0..usize::BITS).filter(|n| owner.Mask & 1 << n != 0);
        numbers.map(|n| (owner.Group, n)).collect()
    };
    cores.map(numbers).collect()
}

/// `T` has to be what Windows writes for this kind of record.
fn relations<T: Copy>(kind: LOGICAL_PROCESSOR_RELATIONSHIP) -> Vec<T> {
    let mut size = 0;
    unsafe {
        let _ = GetLogicalProcessorInformationEx(kind, None, &mut size);
        let mut data = vec![0u64; (size as usize).div_ceil(8)];
        let first = data.as_mut_ptr().cast::<u8>();
        let read = GetLogicalProcessorInformationEx(kind, Some(first.cast()), &mut size);
        let mut found = Vec::new();
        if read.is_err() {
            return found;
        }
        let mut offset = 0;
        while offset + 8 <= size as usize {
            // Every record starts with its kind and its length.
            let length = first.add(offset + 4).cast::<u32>().read_unaligned() as usize;
            if length == 0 {
                break;
            }
            let at =
                offset + std::mem::offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Anonymous);
            if at + size_of::<T>() > size as usize {
                break;
            }
            found.push(first.add(at).cast::<T>().read_unaligned());
            offset += length;
        }
        found
    }
}

pub fn screens() -> Vec<Screen> {
    panels().into_iter().map(|panel| panel.screen).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_computer_has_a_system_disk_with_a_volume_and_cores() {
        let disks = disks();
        let volumes = volumes();
        let system = volumes.iter().find(|v| v.disk.is_some()).unwrap();
        assert!(system.total > 0 && system.free <= system.total);
        let disk = disks
            .iter()
            .find(|d| Some(d.number) == system.disk)
            .unwrap();
        assert!(disk.size.unwrap() >= system.total);
        let chip = chip();
        assert!(chip.cores.unwrap() <= machine_threads());
        assert!(chip.megahertz.is_some_and(|n| n > 500));
        assert!(slots().iter().flatten().all(|m| m.size > 0));
        assert!(screens().iter().all(|s| s.width > 0 && s.hertz > 0.0));
        let drives = drives();
        assert_eq!(drives.len(), disks.len());
        let drive = drives.iter().find(|d| Some(d.disk.number) == system.disk);
        assert!(drive.unwrap().letters.contains(&system.letter));
    }

    fn machine_threads() -> usize {
        std::thread::available_parallelism().unwrap().get()
    }
}
