//! What differs between systems: whether there is a place for the icon, the
//! event loop, and how programs, addresses, and dialogs are opened.

#[cfg(target_os = "linux")]
mod linux;

#[cfg(target_os = "linux")]
pub use linux::{CONNECT, command, has_dialogs, has_tray, open_url, run};
