//! logrotate's state file: when each log was last rotated.
//!
//! ```text
//! logrotate state -- version 2
//! "/var/log/syslog" 2026-12-15-6:25:1
//! ```

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use crate::time::{Tm, format_state, parse_state};

pub const HEADER: &str = "logrotate state -- version 2";

/// The last rotation time of each log, in file order.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct State {
    entries: Vec<(String, Tm)>,
}

impl State {
    /// Parses the state file's text. An empty file is an empty state.
    pub fn parse(text: &str) -> Result<State, String> {
        let mut st = State::default();
        let mut lines = text.lines().enumerate();
        let Some((_, top)) = lines.next() else {
            return Ok(st);
        };
        if !(top.starts_with("logrotate state -- version 1") || top.starts_with(HEADER)) {
            return Err("bad top line in state file".into());
        }
        for (i, line) in lines {
            if line.trim().is_empty() {
                continue;
            }
            let bad = || format!("bad line {} in state file", i + 1);
            let (path, rest) = split_path(line).ok_or_else(bad)?;
            let tm = parse_state(rest.trim()).ok_or_else(bad)?;
            st.set(&path, tm);
        }
        Ok(st)
    }

    /// The state file's text.
    pub fn render(&self) -> String {
        let mut out = String::from(HEADER);
        out.push('\n');
        for (p, tm) in &self.entries {
            out.push('"');
            for c in p.chars() {
                if c == '"' || c == '\\' {
                    out.push('\\');
                }
                out.push(c);
            }
            out.push_str("\" ");
            out.push_str(&format_state(tm));
            out.push('\n');
        }
        out
    }

    pub fn get(&self, path: &str) -> Option<Tm> {
        self.entries
            .iter()
            .find(|(p, _)| p == path)
            .map(|(_, t)| *t)
    }

    pub fn set(&mut self, path: &str, tm: Tm) {
        match self.entries.iter_mut().find(|(p, _)| p == path) {
            Some(e) => e.1 = tm,
            None => self.entries.push((path.to_string(), tm)),
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|(p, _)| p.as_str())
    }

    /// Drops entries for logs that no longer exist and were last rotated
    /// more than a year before `now`.
    pub fn prune(&mut self, now: &Tm) {
        self.entries.retain(|(p, tm)| {
            now.day_number() - tm.day_number() <= 365 || fs::symlink_metadata(p).is_ok()
        });
    }
}

/// Splits `"path" rest` (or an unquoted `path rest`), undoing \ escapes.
fn split_path(line: &str) -> Option<(String, &str)> {
    let line = line.trim_start();
    if let Some(body) = line.strip_prefix('"') {
        let mut path = String::new();
        let mut chars = body.char_indices();
        while let Some((i, c)) = chars.next() {
            match c {
                '\\' => path.push(chars.next()?.1),
                '"' => return Some((path, &body[i + 1..])),
                _ => path.push(c),
            }
        }
        None
    } else {
        let end = line.find(char::is_whitespace)?;
        Some((line[..end].to_string(), &line[end..]))
    }
}

/// An open state file, locked against other logrotate runs.
pub struct StateFile {
    pub path: PathBuf,
    _lock: Option<File>,
}

#[derive(Debug)]
pub enum OpenError {
    /// Another process holds the lock.
    Locked,
    Io(io::Error),
}

impl StateFile {
    /// Opens (creating an empty stub if needed) and locks the state file.
    /// Returns whether a stub was created.
    pub fn open(path: &Path, lock: bool, wait: bool) -> Result<(StateFile, bool), OpenError> {
        let created = !path.exists();
        let f = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o640)
            .open(path)
            .map_err(OpenError::Io)?;
        if created {
            let _ = f.set_permissions(fs::Permissions::from_mode(0o640));
        }
        let lock_file = if lock {
            let op = if wait {
                libc::LOCK_EX
            } else {
                libc::LOCK_EX | libc::LOCK_NB
            };
            // SAFETY: flock on a descriptor we own.
            let rc = unsafe { libc::flock(f.as_raw_fd(), op) };
            if rc != 0 {
                let e = io::Error::last_os_error();
                return Err(if e.raw_os_error() == Some(libc::EWOULDBLOCK) {
                    OpenError::Locked
                } else {
                    OpenError::Io(e)
                });
            }
            Some(f)
        } else {
            None
        };
        Ok((
            StateFile {
                path: path.to_path_buf(),
                _lock: lock_file,
            },
            created,
        ))
    }

    /// Writes the state through a temporary file and a rename, keeping the
    /// old file's mode.
    pub fn write(&self, state: &State) -> io::Result<()> {
        write_state(&self.path, state)
    }
}

/// Writes `state` to `path` through `path.tmp` and a rename.
pub fn write_state(path: &Path, state: &State) -> io::Result<()> {
    let mode = fs::metadata(path)
        .map(|m| m.permissions().mode() & 0o7777)
        .unwrap_or(0o640);
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let _ = fs::remove_file(&tmp);
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(&tmp)?;
    let res = f
        .write_all(state.render().as_bytes())
        .and_then(|_| f.set_permissions(fs::Permissions::from_mode(mode)))
        .and_then(|_| f.sync_all())
        .and_then(|_| fs::rename(&tmp, path));
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let text = "logrotate state -- version 2\n\"/var/log/a.log\" 2026-12-15-8:0:0\n\"/var/log/with \\\"quote\\\" and \\\\\" 2026-1-2-3:4:5\n";
        let st = State::parse(text).unwrap();
        assert_eq!(st.len(), 2);
        assert_eq!(st.render(), text);
        assert_eq!(
            st.paths().collect::<Vec<_>>(),
            ["/var/log/a.log", "/var/log/with \"quote\" and \\"]
        );
    }

    #[test]
    fn version_one_and_unquoted() {
        let st = State::parse("logrotate state -- version 1\n/var/log/x 2020-1-2\n\n").unwrap();
        assert_eq!(st.get("/var/log/x"), Some(Tm::new(2020, 1, 2, 0, 0, 0)));
    }

    #[test]
    fn empty_and_bad() {
        assert!(State::parse("").unwrap().is_empty());
        assert!(State::parse("garbage\n").is_err());
        assert!(State::parse("logrotate state -- version 2\n\"/x\" nope\n").is_err());
        assert!(State::parse("logrotate state -- version 2\n\"/x 2020-1-1\n").is_err());
        assert!(State::parse("logrotate state -- version 2\nnospace\n").is_err());
    }

    #[test]
    fn set_replaces() {
        let mut st = State::default();
        st.set("/a", Tm::new(2020, 1, 1, 0, 0, 0));
        st.set("/a", Tm::new(2021, 1, 1, 0, 0, 0));
        assert_eq!(st.len(), 1);
        assert_eq!(st.get("/a").unwrap().year, 2021);
        assert!(st.get("/b").is_none());
    }

    #[test]
    fn prune_old_missing() {
        let mut st = State::default();
        st.set("/nonexistent/old", Tm::new(2020, 1, 1, 0, 0, 0));
        st.set("/nonexistent/new", Tm::new(2026, 12, 1, 0, 0, 0));
        st.set("/", Tm::new(2020, 1, 1, 0, 0, 0));
        st.prune(&Tm::new(2026, 12, 15, 0, 0, 0));
        assert_eq!(st.paths().collect::<Vec<_>>(), ["/nonexistent/new", "/"]);
    }

    #[test]
    fn file_lock_and_write() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("status");
        let (sf, created) = StateFile::open(&p, true, false).unwrap();
        assert!(created);
        assert_eq!(
            fs::metadata(&p).unwrap().permissions().mode() & 0o777,
            0o640
        );
        assert!(matches!(
            StateFile::open(&p, true, false),
            Err(OpenError::Locked)
        ));
        // Without locking it opens fine.
        let (_, created) = StateFile::open(&p, false, false).unwrap();
        assert!(!created);
        let mut st = State::default();
        st.set("/x", Tm::new(2026, 12, 15, 8, 0, 0));
        sf.write(&st).unwrap();
        assert_eq!(
            fs::read_to_string(&p).unwrap(),
            "logrotate state -- version 2\n\"/x\" 2026-12-15-8:0:0\n"
        );
        assert!(matches!(
            StateFile::open(Path::new("/nonexistent/dir/status"), true, false),
            Err(OpenError::Io(_))
        ));
    }
}
