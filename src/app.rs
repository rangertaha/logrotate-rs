//! One run of logrotate-rs: read the configuration, lock and read the
//! state file, rotate, write the state back.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use crate::config::{Level, Reader, strerror};
use crate::log::Logger;
use crate::rotate::{Engine, Settings};
use crate::state::{OpenError, State, StateFile};
use crate::sys;
use crate::time::Clock;

/// logrotate's default state file.
pub const DEFAULT_STATE: &str = "/var/lib/logrotate/status";

/// Exit status when an error occurred.
pub const EXIT_ERROR: i32 = 1;
/// Exit status when the state file is locked by another run.
pub const EXIT_LOCKED: i32 = 3;

/// What the command line asked for.
#[derive(Clone, Debug)]
pub struct RunOptions {
    pub configs: Vec<PathBuf>,
    pub state: PathBuf,
    pub debug: bool,
    pub force: bool,
    pub skip_state_lock: bool,
    pub wait_for_state_lock: bool,
    pub mail: Option<String>,
}

impl Default for RunOptions {
    fn default() -> RunOptions {
        RunOptions {
            configs: Vec::new(),
            state: PathBuf::from(DEFAULT_STATE),
            debug: false,
            force: false,
            skip_state_lock: false,
            wait_for_state_lock: false,
            mail: None,
        }
    }
}

/// Runs once and returns the exit status: 0, 1 if anything failed, 3 if
/// the state file is locked.
pub fn run(opts: &RunOptions, clock: &dyn Clock, log: &mut Logger) -> i32 {
    if opts.debug {
        log.warn("logrotate-rs in debug mode does nothing except printing debug messages!  Consider using verbose mode (-v) instead if this is not what you want.");
        log.info("");
    }
    if opts.mail.is_some() {
        log.warn("mail is not supported; -m is ignored and logs are never mailed");
    }

    let mut reader = Reader::new();
    reader.strict_perms = sys::euid() == 0;
    for c in &opts.configs {
        reader.read_path(c);
    }
    let cfg = reader.finish();
    for m in &cfg.messages {
        match m.level {
            Level::Info => log.info(&m.text),
            Level::Warning => log.warn(&m.text),
            Level::Error => log.error(&m.text),
        }
    }
    let mut code = if cfg.has_errors() { EXIT_ERROR } else { 0 };

    let path = &opts.state;
    let shown = path.display().to_string();
    let devnull = path.as_os_str() == "/dev/null";
    let mut state = State::default();
    let mut file = None;
    if !devnull {
        if opts.debug {
            // Read only: no stub, no lock.
            log.info(format!("Reading state from file: {shown}"));
            if !path.exists() {
                log.info(format!("state file {shown} does not exist"));
            }
        } else {
            let mut lock = !opts.skip_state_lock;
            if lock
                && let Ok(md) = fs::metadata(path)
                && md.permissions().mode() & 0o004 != 0
            {
                log.warn(format!(
                    "state file {shown} is world-readable and thus can be locked from other unprivileged users. Skipping lock acquisition..."
                ));
                lock = false;
            }
            match StateFile::open(path, lock, opts.wait_for_state_lock) {
                Ok((f, created)) => {
                    if created {
                        log.info(format!("Creating stub state file: {shown}"));
                    }
                    if lock {
                        log.info(format!("acquired lock on state file {shown}"));
                    }
                    file = Some(f);
                }
                Err(OpenError::Locked) => {
                    log.error(format!("state file {shown} is already locked"));
                    eprintln!(
                        "logrotate-rs does not support parallel execution on the same set of logfiles."
                    );
                    return EXIT_LOCKED;
                }
                Err(OpenError::Io(e)) => {
                    log.error(format!(
                        "error creating state file {shown}: {}",
                        strerror(&e)
                    ));
                    return EXIT_ERROR;
                }
            }
        }
        match fs::read(path) {
            Ok(bytes) => {
                if !opts.debug {
                    log.info(format!("Reading state from file: {shown}"));
                }
                match State::parse(&String::from_utf8_lossy(&bytes)) {
                    Ok(s) => state = s,
                    Err(e) => {
                        // Like logrotate: report it, start from an empty
                        // state and carry on; the file is rewritten.
                        log.error(format!("{e} {shown}"));
                        code = EXIT_ERROR;
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                log.error(format!(
                    "error opening state file {shown}: {}",
                    strerror(&e)
                ));
                return EXIT_ERROR;
            }
        }
    }

    let settings = Settings {
        debug: opts.debug,
        force: opts.force,
    };
    let ok = Engine::new(clock, log, &mut state, settings).run(&cfg);
    if !ok {
        code = EXIT_ERROR;
    }

    if let Some(f) = &file {
        state.prune(&clock.local(clock.now()));
        if let Err(e) = f.write(&state) {
            log.error(format!(
                "error writing state file {shown}: {}",
                strerror(&e)
            ));
            code = EXIT_ERROR;
        }
    }
    code
}
