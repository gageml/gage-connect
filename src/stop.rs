//! Stopping a command that runs until it is told to stop.

use std::io::{self, Read};
use std::os::fd::IntoRawFd;
use std::os::unix::net::UnixStream;
use std::process;
use std::sync::atomic::{AtomicI32, Ordering};
use std::thread;

/// The signals that ask for a normal end: Ctrl-C, `kill`, and a terminal
/// that is closed.
const SIGNALS: [libc::c_int; 3] = [libc::SIGINT, libc::SIGTERM, libc::SIGHUP];

/// Where the signal handler writes.
static WAKE: AtomicI32 = AtomicI32::new(-1);

/// From here on, run `last` and end the process with success when a signal
/// asks it to stop. It ends at once, whatever it is doing. A signal that the
/// process was started to ignore, as `nohup` does, is still ignored.
pub fn on_signal(last: impl FnOnce() + Send + 'static) -> io::Result<()> {
    let (mut wake, waker) = UnixStream::pair()?;
    WAKE.store(waker.into_raw_fd(), Ordering::Relaxed);
    thread::spawn(move || {
        if wake.read_exact(&mut [0]).is_ok() {
            last();
            process::exit(0);
        }
    });
    let handler = handle as extern "C" fn(libc::c_int) as libc::sighandler_t;
    for signal in SIGNALS {
        // SAFETY: handle makes only async-signal-safe calls
        unsafe {
            if libc::signal(signal, handler) == libc::SIG_IGN {
                libc::signal(signal, libc::SIG_IGN);
            }
        }
    }
    Ok(())
}

extern "C" fn handle(_: libc::c_int) {
    let byte = 0u8;
    // SAFETY: write is async-signal-safe, and byte outlives the call
    unsafe {
        libc::write(WAKE.load(Ordering::Relaxed), (&raw const byte).cast(), 1);
    }
}
