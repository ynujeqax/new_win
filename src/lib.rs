//! Product state and platform integrations.
pub mod files;
#[cfg(windows)]
pub mod load;
pub mod start;
pub mod storage;
pub mod taskbar;
#[cfg(windows)]
pub mod tracking;
#[cfg(windows)]
pub mod usage;

#[cfg(windows)]
pub mod native;
