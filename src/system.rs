//! The parts that differ between Windows and Linux, behind the same names.

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::*;

/// An error as a sentence for the user, whichever system it came from.
pub trait Shown {
    fn shown(&self) -> String;
}

#[cfg(windows)]
impl Shown for ::windows::core::Error {
    fn shown(&self) -> String {
        self.message()
    }
}

impl Shown for String {
    fn shown(&self) -> String {
        self.clone()
    }
}

/// A second copy that waits for this one to end, then repairs the devices.
pub fn start_guard() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(guard);
}
