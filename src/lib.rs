//! The parts of gage-connect that another program can use: signing in
//! through GitHub, the record of this computer's connection, and the state
//! of the copying.

#[cfg(windows)]
pub mod browser;
pub mod connection;
#[cfg(windows)]
pub mod ending;
pub mod github;
pub mod state;
