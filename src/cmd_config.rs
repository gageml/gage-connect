//! The command that shows and edits the Gage config.

use clap::Args;

use crate::config::{self, Config};
use crate::error::CliError;

#[derive(Args)]
pub struct ConfigArgs {
    /// Name this site [default: user@hostname]
    ///
    /// Sessions that were copied under the earlier name move to this one.
    #[arg(long, value_name = "NAME")]
    site: Option<String>,
}

/// Write what was given to the config, then show the config as it is.
pub fn run(args: &ConfigArgs) -> Result<(), CliError> {
    let path = config::path();
    if let Some(site) = &args.site {
        config::save_site(&path, site)?;
    }
    let config = Config::load(&path)?;
    println!("Config  {}", path.display());
    println!("Site    {}", config.site()?);
    Ok(())
}
