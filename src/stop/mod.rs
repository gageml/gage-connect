//! Stopping a command that runs until it is told to stop.

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
pub use unix::{Interrupts, on_signal};
#[cfg(windows)]
pub use windows::{Interrupts, on_signal};
