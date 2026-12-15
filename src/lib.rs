//! A Rust rewrite of logrotate. It reads logrotate's configuration files
//! and state file and rotates, compresses and removes logs the same way.
//!
//! ```no_run
//! use logrotate_rs::app::{self, RunOptions};
//! use logrotate_rs::log::Logger;
//! use logrotate_rs::time::SystemClock;
//!
//! let opts = RunOptions {
//!     configs: vec!["/etc/logrotate.conf".into()],
//!     state: "/tmp/logrotate.status".into(),
//!     debug: true,
//!     ..RunOptions::default()
//! };
//! let mut log = Logger::stderr(true);
//! let code = app::run(&opts, &SystemClock, &mut log);
//! std::process::exit(code);
//! ```

pub mod app;
pub mod config;
pub mod decide;
pub mod log;
pub mod rotate;
pub mod state;
pub mod sys;
pub mod time;
