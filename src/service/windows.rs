//! A task of Task Scheduler that starts when the user logs on. A user can
//! add one for their own logon without an administrator.
//!
//! The task runs the applet's program with `--service`, which runs the
//! `run` command without a window and starts it again when it fails. This
//! program itself would open a console window at each logon.

use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use gage_connect::ending;
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, RPC_E_CHANGED_MODE};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::System::TaskScheduler::{
    IRegisteredTask, ITaskFolder, ITaskService, TASK_CREATE_OR_UPDATE,
    TASK_LOGON_INTERACTIVE_TOKEN, TASK_STATE_QUEUED, TASK_STATE_RUNNING, TaskScheduler,
};
use windows::Win32::System::Variant::VARIANT;
use windows::core::{BSTR, HRESULT};

use super::{State, variables};
use crate::applet;
use crate::process::{self, Record};
use crate::windows_user;

/// How long the program has to end by itself before it is ended.
const ENDING_TIME: Duration = Duration::from_secs(10);

pub fn is_available() -> bool {
    folder().is_ok()
}

pub fn state() -> anyhow::Result<State> {
    let Some(task) = task()? else {
        return Ok(State::NotInstalled);
    };
    Ok(if is_running(&task)? {
        State::Running
    } else {
        State::Stopped
    })
}

/// Install the task for the program at `program`, in place of an earlier
/// one, and have it run now and from each logon on.
pub fn install(program: &Path) -> anyhow::Result<()> {
    let runner = program.with_file_name(applet::PROGRAM);
    if !runner.is_file() {
        bail!("{} is missing", runner.display());
    }
    let runner = runner
        .to_str()
        .with_context(|| format!("{} is not UTF-8", runner.display()))?;
    let user = windows_user::account()?;
    // The program takes what it sets first.
    let mut arguments = windows_user::set_arguments(&variables());
    arguments.push("--service".to_string());
    let xml = xml(&user, runner, &windows_user::command_line(&arguments));
    // The one that runs is the program as it was before.
    if state()? == State::Running {
        stop()?;
    }
    let none = VARIANT::default();
    // SAFETY: the arguments are valid for the length of the call
    unsafe {
        folder()?.RegisterTask(
            &BSTR::from(name()?),
            &BSTR::from(xml),
            TASK_CREATE_OR_UPDATE.0,
            &none,
            &none,
            TASK_LOGON_INTERACTIVE_TOKEN,
            &none,
        )
    }
    .context("adding the task")?;
    start()
}

pub fn start() -> anyhow::Result<()> {
    let task = task()?.context("the task is not there")?;
    // SAFETY: the argument is valid for the length of the call
    unsafe { task.Run(&VARIANT::default()) }.context("starting the task")?;
    Ok(())
}

/// Stop the task until the next logon.
pub fn stop() -> anyhow::Result<()> {
    let Some(task) = task()? else { return Ok(()) };
    let record = Record::load(&process::record_path());
    if let Some(record) = record
        && ending::ask(record.pid).context("asking Gage to end")?
        && has_ended(&task)?
    {
        return Ok(());
    }
    // It waits to start the program again, or does not answer.
    // SAFETY: the argument has to be zero
    unsafe { task.Stop(0) }.context("stopping the task")?;
    if !has_ended(&task)? {
        bail!("the task did not end");
    }
    Ok(())
}

/// Stop and remove the task. Returns whether there was one.
pub fn uninstall() -> anyhow::Result<bool> {
    if state()? == State::NotInstalled {
        return Ok(false);
    }
    stop()?;
    // SAFETY: the arguments are valid for the length of the call
    unsafe { folder()?.DeleteTask(&BSTR::from(name()?), 0) }.context("removing the task")?;
    Ok(true)
}

/// Wait for the task to end. Returns whether it did.
fn has_ended(task: &IRegisteredTask) -> anyhow::Result<bool> {
    let until = Instant::now() + ENDING_TIME;
    while is_running(task)? {
        if Instant::now() > until {
            return Ok(false);
        }
        thread::sleep(Duration::from_millis(100));
    }
    Ok(true)
}

fn is_running(task: &IRegisteredTask) -> anyhow::Result<bool> {
    // SAFETY: the call has no requirements
    let state = unsafe { task.State() }.context("asking for the state of the task")?;
    Ok(state == TASK_STATE_RUNNING || state == TASK_STATE_QUEUED)
}

/// The task, or `None` when it is not installed.
fn task() -> anyhow::Result<Option<IRegisteredTask>> {
    // SAFETY: the argument is valid for the length of the call
    match unsafe { folder()?.GetTask(&BSTR::from(name()?)) } {
        Ok(task) => Ok(Some(task)),
        Err(e) if e.code() == HRESULT::from_win32(ERROR_FILE_NOT_FOUND.0) => Ok(None),
        Err(e) => Err(e).context("looking for the task"),
    }
}

/// The folder of tasks that every user can add to.
fn folder() -> anyhow::Result<ITaskFolder> {
    let none = VARIANT::default();
    // SAFETY: the arguments are valid for the length of each call. This
    // thread keeps COM until it ends.
    unsafe {
        let initialized = CoInitializeEx(None, COINIT_MULTITHREADED);
        if initialized != RPC_E_CHANGED_MODE {
            initialized.ok().context("starting COM")?;
        }
        let service: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)
            .context("finding Task Scheduler")?;
        service
            .Connect(&none, &none, &none, &none)
            .context("connecting to Task Scheduler")?;
        service
            .GetFolder(&BSTR::from("\\"))
            .context("opening Task Scheduler")
    }
}

/// The name of the task. The users of a computer have their tasks in one
/// place, so it names the user too.
fn name() -> anyhow::Result<String> {
    let account = windows_user::account()?;
    Ok(format!("Gage Connect ({})", account.replace('\\', " ")))
}

/// The definition of the task. With no limit to its time Windows would end
/// it after three days.
fn xml(user: &str, program: &str, arguments: &str) -> String {
    let [user, program, arguments] = [user, program, arguments].map(escape);
    format!(
        r#"<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>Copies your coding agent sessions to Gage. See https://gage.io/docs</Description>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
      <UserId>{user}</UserId>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <UserId>{user}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>LeastPrivilege</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <RestartOnFailure>
      <Interval>PT1M</Interval>
      <Count>10</Count>
    </RestartOnFailure>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{program}</Command>
      <Arguments>{arguments}</Arguments>
    </Exec>
  </Actions>
</Task>
"#
    )
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_definition_is_escaped() {
        let xml = xml(r"BOX\a&b", r"C:\a&b\gage-tray.exe", "--service");
        assert!(xml.contains(r"<Command>C:\a&amp;b\gage-tray.exe</Command>"));
        assert_eq!(xml.matches(r"<UserId>BOX\a&amp;b</UserId>").count(), 2);
    }

    #[test]
    fn task_scheduler_answers() {
        assert!(is_available());
        state().unwrap();
    }
}
