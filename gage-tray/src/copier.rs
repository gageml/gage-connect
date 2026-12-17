//! Running the copying for Task Scheduler on Windows. `gage-connect` is a
//! program of the console, and the task would open a window for it. This
//! program has none, so the task runs it, and it runs `gage-connect run`.

use std::env;
use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::mem;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::process::{Child, Stdio};
use std::ptr;
use std::thread;
use std::time::Duration;

use anyhow::{Context, bail};
use gage_connect::connection;
use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject,
};

use crate::system;

/// How long to wait before the copying is started again after a failure.
const RESTART_AFTER: Duration = Duration::from_secs(10);

/// The log starts anew when it is larger than this, and the one before is
/// kept.
const MAX_LOG: u64 = 1024 * 1024;

/// Run the copying until it ends as it was asked to.
pub fn run() -> anyhow::Result<()> {
    let program = env::current_exe()
        .context("finding this program")?
        .with_file_name(system::CONNECT);
    let job = Job::new().context("preparing to run the copying")?;
    loop {
        let log = open_log().context("opening the log")?;
        let mut child = system::command(&program)
            .args(["run", "--service"])
            .stdin(Stdio::null())
            .stdout(log.try_clone().context("opening the log")?)
            .stderr(log)
            .spawn()
            .with_context(|| format!("running {}", program.display()))?;
        job.add(&child).context("tying the copying to the task")?;
        if child.wait().context("waiting for the copying")?.success() {
            return Ok(());
        }
        if !program.is_file() {
            bail!("{} is gone", program.display());
        }
        thread::sleep(RESTART_AFTER);
    }
}

fn open_log() -> io::Result<File> {
    let path = connection::path().with_file_name("connect.log");
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    if size(&path)? > MAX_LOG {
        fs::rename(&path, path.with_extension("log.old"))?;
    }
    File::options().append(true).create(true).open(path)
}

fn size(path: &Path) -> io::Result<u64> {
    match fs::metadata(path) {
        Ok(metadata) => Ok(metadata.len()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(0),
        Err(e) => Err(e),
    }
}

/// Ends the processes in it when this process ends in any way, as when the
/// user ends the task. Its handle is closed by that alone.
struct Job(HANDLE);

impl Job {
    fn new() -> io::Result<Self> {
        // SAFETY: both arguments may be null
        let job = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
        if job.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: zeros are valid for this structure, which has only numbers
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { mem::zeroed() };
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: the pointer and the size are those of the structure
        let is_set = unsafe {
            SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32,
            )
        };
        if is_set == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(job))
    }

    fn add(&self, child: &Child) -> io::Result<()> {
        // SAFETY: both handles are open
        match unsafe { AssignProcessToJobObject(self.0, child.as_raw_handle()) } {
            0 => Err(io::Error::last_os_error()),
            _ => Ok(()),
        }
    }
}
