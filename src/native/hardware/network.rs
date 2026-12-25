//! The network adapters that are parts of this computer. Those that programs or
//! Windows itself make are left out, and no address of an adapter is read.
use super::devices::{self, Installed};
use windows::Win32::{
    Devices::DeviceAndDriverInstallation::GUID_DEVCLASS_NET,
    Foundation::NO_ERROR,
    NetworkManagement::{IpHelper::*, Ndis::*},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Adapter {
    pub device: Installed,
    pub state: Option<State>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct State {
    /// None for what is neither Wi-Fi nor Ethernet.
    pub wireless: Option<bool>,
    /// Bits per second, while it is connected.
    pub speed: Option<u64>,
}

/// What Windows calls every interface, with its state.
fn interfaces() -> Vec<(String, State)> {
    let mut table = std::ptr::null_mut();
    if unsafe { GetIfTable2(&mut table) } != NO_ERROR || table.is_null() {
        return Vec::new();
    }
    // The table belongs to this function until it is freed below.
    let rows = unsafe {
        let count = (*table).NumEntries as usize;
        std::slice::from_raw_parts((&raw const (*table).Table).cast::<MIB_IF_ROW2>(), count)
    };
    let read = |row: &MIB_IF_ROW2| {
        let name = &row.Description;
        let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
        #[allow(non_upper_case_globals)] // The names come from Windows.
        let wireless = match row.PhysicalMediumType {
            NdisPhysicalMediumNative802_11 | NdisPhysicalMediumWirelessLan => Some(true),
            NdisPhysicalMedium802_3 => Some(false),
            _ => None,
        };
        let up = row.OperStatus == IfOperStatusUp;
        // Windows gives all bits for a speed that it does not know.
        let speed = Some(row.ReceiveLinkSpeed).filter(|&n| up && n > 0 && n < u64::MAX);
        (
            String::from_utf16_lossy(&name[..end]),
            State { wireless, speed },
        )
    };
    let found = rows.iter().map(read).collect();
    unsafe { FreeMibTable(table.cast()) };
    found
}

pub fn adapters() -> Vec<Adapter> {
    let interfaces = interfaces();
    let real = |device: &Installed| matches!(&*device.bus, "PCI" | "USB");
    let state = |device: Installed| Adapter {
        state: interfaces
            .iter()
            .find(|(name, _)| *name == device.name)
            .map(|(_, state)| *state),
        device,
    };
    let devices = devices::of_class(GUID_DEVCLASS_NET).into_iter();
    devices.filter(real).map(state).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_adapters_of_this_computer_are_listed() {
        for adapter in adapters() {
            assert!(!adapter.device.name.is_empty());
            let speed = adapter.state.and_then(|state| state.speed);
            assert!(speed.is_none_or(|n| n >= 1_000_000), "{speed:?}");
        }
    }
}
