//! Where messages go: stderr (info only with -v or -d), the -l log file or
//! syslog. Tests capture them instead.

use std::ffi::CString;
use std::io::Write;

pub struct Logger {
    pub verbose: bool,
    file: Option<Box<dyn Write>>,
    syslog: bool,
    captured: Option<Vec<String>>,
    pub errors: usize,
}

impl Logger {
    /// Messages to stderr; info lines only if `verbose`.
    pub fn stderr(verbose: bool) -> Logger {
        Logger {
            verbose,
            file: None,
            syslog: false,
            captured: None,
            errors: 0,
        }
    }

    /// Keeps every message, info lines included, for tests.
    pub fn capture() -> Logger {
        Logger {
            verbose: true,
            file: None,
            syslog: false,
            captured: Some(Vec::new()),
            errors: 0,
        }
    }

    /// Also writes every message (as with -v) to `w`.
    pub fn set_file(&mut self, w: Box<dyn Write>) {
        self.file = Some(w);
    }

    /// Also sends every message to syslog.
    pub fn set_syslog(&mut self) {
        // SAFETY: the ident is a static C string.
        unsafe { libc::openlog(c"logrotate-rs".as_ptr(), libc::LOG_PID, libc::LOG_DAEMON) };
        self.syslog = true;
    }

    /// The captured messages so far.
    pub fn lines(&self) -> &[String] {
        self.captured.as_deref().unwrap_or(&[])
    }

    fn emit(&mut self, line: &str, always: bool, prio: libc::c_int) {
        if let Some(c) = self.captured.as_mut() {
            c.push(line.to_string());
            return;
        }
        if always || self.verbose {
            eprintln!("{line}");
        }
        if let Some(f) = self.file.as_mut() {
            let _ = writeln!(f, "{line}");
            let _ = f.flush();
        }
        if self.syslog
            && !line.is_empty()
            && let Ok(c) = CString::new(line)
        {
            // SAFETY: format string and argument are valid C strings.
            unsafe { libc::syslog(prio, c"%s".as_ptr(), c.as_ptr()) };
        }
    }

    pub fn info(&mut self, msg: impl AsRef<str>) {
        self.emit(msg.as_ref(), false, libc::LOG_INFO);
    }

    pub fn warn(&mut self, msg: impl AsRef<str>) {
        self.emit(
            &format!("warning: {}", msg.as_ref()),
            true,
            libc::LOG_WARNING,
        );
    }

    pub fn error(&mut self, msg: impl AsRef<str>) {
        self.errors += 1;
        self.emit(&format!("error: {}", msg.as_ref()), true, libc::LOG_ERR);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct Shared(Arc<Mutex<Vec<u8>>>);

    impl Write for Shared {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn capture_counts_errors() {
        let mut l = Logger::capture();
        l.info("a");
        l.warn("b");
        l.error("c");
        assert_eq!(l.lines(), ["a", "warning: b", "error: c"]);
        assert_eq!(l.errors, 1);
    }

    #[test]
    fn file_gets_info_without_verbose() {
        let buf = Shared::default();
        let mut l = Logger::stderr(false);
        l.set_file(Box::new(buf.clone()));
        l.info("quiet line");
        l.error("loud line");
        let text = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
        assert_eq!(text, "quiet line\nerror: loud line\n");
        assert!(l.lines().is_empty());
    }
}
