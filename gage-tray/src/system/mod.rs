//! What differs between systems: the icon and whether there is a place for
//! it, the event loop, and how programs, addresses, and dialogs are opened.

#[cfg(windows)]
mod event_loop;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
pub use linux::{CONNECT, ICON, command, has_dialogs, has_tray, open_url, run, with_icon};
#[cfg(windows)]
pub use windows::{CONNECT, ICON, command, has_dialogs, has_tray, open_url, run, with_icon};
