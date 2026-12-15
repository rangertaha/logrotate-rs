//! A Rust rewrite of logrotate. It reads logrotate's configuration files
//! and state file and rotates, compresses and removes logs the same way.

pub mod config;
pub mod log;
pub mod state;
pub mod sys;
pub mod time;
