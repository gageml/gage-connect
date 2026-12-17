//! Stopping through the events of the console, and through a request of
//! another program of Gage. Windows has no signal that asks a process
//! without a window to end.

use std::io;
use std::process;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use gage_connect::ending::Ending;
use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT, SetConsoleCtrlHandler};

/// What the handler of the console tells to end.
static ENDING: OnceLock<Ending> = OnceLock::new();

/// How long Windows lets a handler take when the console is closed or the
/// user logs out. The process has ended before that.
const CLOSING_TIME: Duration = Duration::from_secs(5);

/// From here on, run `last` and end the process with success when the
/// console or another program of Gage asks it to stop. It ends at once,
/// whatever it is doing.
pub fn on_signal(last: impl FnOnce() + Send + 'static) -> io::Result<()> {
    let ending = Ending::of_this_process()?;
    let waiting = ending.clone();
    drop(ENDING.set(ending));
    thread::spawn(move || {
        if waiting.wait().is_ok() {
            last();
            process::exit(0);
        }
    });
    // SAFETY: handle has the signature that is asked for
    if unsafe { SetConsoleCtrlHandler(Some(handle), 1) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Windows runs this on a thread of its own.
unsafe extern "system" fn handle(event: u32) -> i32 {
    let Some(Ok(())) = ENDING.get().map(Ending::ask) else {
        return 0;
    };
    // For the other events the process is ended as soon as this returns.
    if !matches!(event, CTRL_C_EVENT | CTRL_BREAK_EVENT) {
        thread::sleep(CLOSING_TIME);
    }
    1
}

/// Has Ctrl+C recorded for its lifetime in place of ending the process. A
/// prompt reads Ctrl+C as a key, so this is for when none is shown.
pub struct Interrupts(());

impl Interrupts {
    pub fn new() -> Self {
        INTERRUPTED.store(false, Ordering::Relaxed);
        // SAFETY: on_interrupt has the signature that is asked for. When
        // this fails, Ctrl+C ends the process as it does by default.
        unsafe { SetConsoleCtrlHandler(Some(on_interrupt), 1) };
        Self(())
    }

    /// Whether Ctrl+C was pressed since the last of these was made.
    pub fn any() -> bool {
        INTERRUPTED.load(Ordering::Relaxed)
    }
}

impl Drop for Interrupts {
    fn drop(&mut self) {
        // SAFETY: removes what new added
        unsafe { SetConsoleCtrlHandler(Some(on_interrupt), 0) };
    }
}

/// Set by the first Ctrl+C.
static INTERRUPTED: AtomicBool = AtomicBool::new(false);

/// The first Ctrl+C is recorded, so that a loop can stop. A second one is
/// left to the handler that ends the process.
unsafe extern "system" fn on_interrupt(event: u32) -> i32 {
    let is_first = event == CTRL_C_EVENT && !INTERRUPTED.swap(true, Ordering::Relaxed);
    i32::from(is_first)
}
