//! Stopping through signals.

use std::io::{self, Read};
use std::os::fd::IntoRawFd;
use std::os::unix::net::UnixStream;
use std::process;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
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

/// Routes SIGINT to [`on_sigint`] for its lifetime and restores the previous
/// disposition on drop. The console crate detects Ctrl+C as a 0x03 byte in
/// raw mode and then calls `libc::raise(SIGINT)`; under the default
/// disposition the raised signal terminates the process before the caller
/// can act on the `ErrorKind::Interrupted` returned by the prompt.
pub struct Interrupts {
    prev: libc::sighandler_t,
}

impl Interrupts {
    pub fn new() -> Self {
        INTERRUPTED.store(false, Ordering::Relaxed);
        let handler = on_sigint as extern "C" fn(libc::c_int) as libc::sighandler_t;
        // SAFETY: on_sigint only touches an atomic and async-signal-safe calls
        let prev = unsafe { libc::signal(libc::SIGINT, handler) };
        Self { prev }
    }

    /// Whether Ctrl+C was pressed since the last of these was made.
    pub fn any() -> bool {
        INTERRUPTED.load(Ordering::Relaxed)
    }
}

impl Drop for Interrupts {
    fn drop(&mut self) {
        // SAFETY: prev is the disposition signal returned in new
        unsafe {
            libc::signal(libc::SIGINT, self.prev);
        }
    }
}

/// Set by the first Ctrl+C.
static INTERRUPTED: AtomicBool = AtomicBool::new(false);

/// The first Ctrl+C records the request and returns, so a prompt can surface
/// `ErrorKind::Interrupted` and a loop can stop. A second Ctrl+C restores the
/// default disposition and re-raises, which terminates the process.
extern "C" fn on_sigint(_: libc::c_int) {
    if INTERRUPTED.swap(true, Ordering::Relaxed) {
        // SAFETY: signal and raise are async-signal-safe
        unsafe {
            libc::signal(libc::SIGINT, libc::SIG_DFL);
            libc::raise(libc::SIGINT);
        }
    }
}
