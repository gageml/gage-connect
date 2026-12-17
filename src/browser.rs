//! Opening an address in the user's browser on Windows.

use std::io;
use std::ptr;

use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/// Open `url`, which must be a web address, since Windows would also run a
/// program that is named here.
pub fn open(url: &str) -> io::Result<()> {
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return Err(io::Error::other(format!("{url} is not a web address")));
    }
    let [verb, url] =
        ["open", url].map(|text| format!("{text}\0").encode_utf16().collect::<Vec<_>>());
    // SAFETY: the strings end with a zero, and the others may be null
    let result = unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            verb.as_ptr(),
            url.as_ptr(),
            ptr::null(),
            ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    // It says that it worked with a number above 32.
    if result as usize > 32 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}
