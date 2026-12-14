//! The `init` command: the dialog that connects this machine to Gage.
//!
//! The dialog says what setup does and asks before anything happens.
//! Setup itself is not built yet, so a yes ends the dialog.

use clap::Args;
use cliclack as cli;
use console::Term;

use crate::dialog::{self, DialogError, DialogResult};
use crate::error::CliError;

#[derive(Args)]
pub struct InitArgs {
    /// Skip prompts
    #[arg(short, long)]
    pub yes: bool,
}

pub fn run(args: InitArgs) -> Result<(), CliError> {
    dialog::run("Welcome to Gage", || init_dialog(&args))
}

fn init_dialog(args: &InitArgs) -> Result<DialogResult, DialogError> {
    cli::log::info(dialog::wrap_text(&Term::stdout(), WELCOME))?;
    dialog::confirm_prompt(args.yes, CONNECT, true)?;
    Ok("Setup is not built yet. Nothing was changed.".into())
}

/// What Gage does, shown before the first question.
const WELCOME: &str = "Gage copies your coding agent sessions from this computer to Gage. \
                       Then you search them from any computer.";

/// The question that starts setup.
const CONNECT: &str = "Connect to Gage?";
