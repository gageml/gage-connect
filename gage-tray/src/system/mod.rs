//! What differs between systems: the icon and whether there is a place
//! for it, the event loop, and how programs, addresses, and dialogs are opened.

#[cfg(target_os = "macos")]
mod event_loop;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;

#[cfg(target_os = "linux")]
pub use linux::{CONNECT, ICON, command, has_dialogs, has_tray, open_url, run, with_icon};
#[cfg(target_os = "macos")]
pub use macos::{CONNECT, ICON, command, has_dialogs, has_tray, open_url, run, with_icon};
