//! Finding programs as the user's shell does.

use std::env;
use std::path::PathBuf;

/// What a program is called besides its name. The agents that npm installs
/// on Windows are scripts.
const ENDINGS: &[&str] = if cfg!(windows) {
    &[".exe", ".cmd", ".bat"]
} else {
    &[""]
};

/// The program that `name` runs, or `None` when there is none.
pub fn find(name: &str) -> Option<PathBuf> {
    env::split_paths(&env::var_os("PATH")?)
        .flat_map(|dir| {
            let path = move |ending: &&str| dir.join(format!("{name}{ending}"));
            ENDINGS.iter().map(path)
        })
        .find(|path| path.is_file())
}
