//! Asking a program of Gage on Windows to end, as a signal does elsewhere.
//! Each has an event that is named for its pid.

use std::io;
use std::ptr;
use std::sync::Arc;

use windows_sys::Win32::Foundation::{CloseHandle, ERROR_FILE_NOT_FOUND, HANDLE, WAIT_OBJECT_0};
use windows_sys::Win32::System::Threading::{
    CreateEventW, EVENT_MODIFY_STATE, INFINITE, OpenEventW, SetEvent, WaitForSingleObject,
};

/// The event that ends a process.
#[derive(Clone)]
pub struct Ending(Arc<Event>);

struct Event(HANDLE);

// SAFETY: the handle of an event can be used from every thread.
unsafe impl Send for Event {}
// SAFETY: as above
unsafe impl Sync for Event {}

impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: the handle is open, and nothing has it after this
        unsafe { CloseHandle(self.0) };
    }
}

impl Ending {
    pub fn of_this_process() -> io::Result<Self> {
        let name = name(std::process::id());
        // SAFETY: the name ends with a zero. The event stays set once it is.
        let handle = unsafe { CreateEventW(ptr::null(), 1, 0, name.as_ptr()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(Arc::new(Event(handle))))
    }

    /// Wait until the process is asked to end.
    pub fn wait(&self) -> io::Result<()> {
        // SAFETY: the handle is open
        match unsafe { WaitForSingleObject(self.0.0, INFINITE) } {
            WAIT_OBJECT_0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    }

    pub fn ask(&self) -> io::Result<()> {
        // SAFETY: the handle is open
        match unsafe { SetEvent(self.0.0) } {
            0 => Err(io::Error::last_os_error()),
            _ => Ok(()),
        }
    }

    /// For a wait on more than this. It is open as long as this is.
    pub fn handle(&self) -> HANDLE {
        self.0.0
    }
}

/// Ask the process with this pid to end. Returns whether there is one that
/// can be asked.
pub fn ask(pid: u32) -> io::Result<bool> {
    let name = name(pid);
    // SAFETY: the name ends with a zero
    let handle = unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr()) };
    if handle.is_null() {
        let e = io::Error::last_os_error();
        return match e.raw_os_error() {
            Some(code) if code == ERROR_FILE_NOT_FOUND as i32 => Ok(false),
            _ => Err(e),
        };
    }
    Ending(Arc::new(Event(handle))).ask()?;
    Ok(true)
}

/// The name is for every session of the computer, since the user can be
/// logged in over SSH too.
fn name(pid: u32) -> Vec<u16> {
    let name = format!("Global\\gage-ending-{pid}\0");
    name.encode_utf16().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_is_asked_to_end_by_its_pid() {
        assert!(!ask(u32::MAX).unwrap());
        let ending = Ending::of_this_process().unwrap();
        assert!(ask(std::process::id()).unwrap());
        ending.wait().unwrap();
    }
}
