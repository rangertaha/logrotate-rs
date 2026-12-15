// Runs the library on real files in temporary directories with a fixed
// clock, so dates in names and time-based decisions are deterministic.

use std::fs::{self, File};
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use logrotate_rs::app::{self, RunOptions};
use logrotate_rs::log::Logger;
use logrotate_rs::time::{Clock, FixedClock};

struct Env {
    dir: tempfile::TempDir,
}

impl Env {
    fn new() -> Env {
        Env {
            dir: tempfile::tempdir().unwrap(),
        }
    }

    fn p(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn d(&self) -> String {
        self.dir.path().display().to_string()
    }

    fn put(&self, name: &str, text: &str) {
        let p = self.p(name);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.p(name)).unwrap()
    }

    fn gunzip(&self, name: &str) -> String {
        let mut s = String::new();
        flate2::read::GzDecoder::new(File::open(self.p(name)).unwrap())
            .read_to_string(&mut s)
            .unwrap();
        s
    }

    /// Sets a file's modification time to `secs` after the epoch.
    fn mtime(&self, name: &str, secs: i64) {
        let f = File::options().write(true).open(self.p(name)).unwrap();
        f.set_modified(UNIX_EPOCH + Duration::from_secs(secs as u64))
            .unwrap();
    }

    fn files(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut stack = vec![self.dir.path().to_path_buf()];
        while let Some(d) = stack.pop() {
            for e in fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                let rel = p
                    .strip_prefix(self.dir.path())
                    .unwrap()
                    .display()
                    .to_string();
                if rel == "conf" || rel.starts_with("state") {
                    continue;
                }
                if p.is_dir() {
                    out.push(format!("{rel}/"));
                    stack.push(p);
                } else {
                    out.push(rel);
                }
            }
        }
        out.sort();
        out
    }

    /// Writes `conf` (with @D@ replaced by the directory) and runs once.
    fn run(&self, conf: &str, clock: &dyn Clock, force: bool) -> (i32, Vec<String>) {
        self.run_with(conf, clock, |o| o.force = force)
    }

    fn run_with(
        &self,
        conf: &str,
        clock: &dyn Clock,
        tweak: impl FnOnce(&mut RunOptions),
    ) -> (i32, Vec<String>) {
        fs::write(self.p("conf"), conf.replace("@D@", &self.d())).unwrap();
        let mut opts = RunOptions {
            configs: vec![self.p("conf")],
            state: self.p("state"),
            ..RunOptions::default()
        };
        tweak(&mut opts);
        let mut log = Logger::capture();
        let code = app::run(&opts, clock, &mut log);
        let lines = log
            .lines()
            .iter()
            .map(|l| l.replace(&self.d(), "@D@"))
            .collect();
        (code, lines)
    }

    fn state(&self) -> String {
        fs::read_to_string(self.p("state"))
            .unwrap()
            .replace(&self.d(), "@D@")
    }
}

/// 2026-12-15 10:30:00 UTC, a Tuesday.
fn tuesday() -> FixedClock {
    FixedClock::at(2026, 12, 15, 10, 30, 0)
}

#[test]
fn daily_follows_the_state_file() {
    let e = Env::new();
    e.put("app.log", "one\n");
    let conf = "@D@/app.log {\n daily\n rotate 3\n}\n";
    // First run: no state, so the log counts as rotated this hour.
    let (code, lines) = e.run(conf, &tuesday(), false);
    assert_eq!(code, 0);
    assert!(lines.contains(&"  log does not need rotating (log has already been rotated)".into()));
    assert_eq!(
        e.state(),
        "logrotate state -- version 2\n\"@D@/app.log\" 2026-12-15-10:0:0\n"
    );
    assert_eq!(e.files(), ["app.log"]);

    // Same day: still nothing.
    e.run(conf, &FixedClock::at(2026, 12, 15, 23, 59, 0), false);
    assert_eq!(e.files(), ["app.log"]);

    // Next day: rotated, and the state records the exact time.
    let (_, lines) = e.run(conf, &FixedClock::at(2026, 12, 16, 0, 5, 9), false);
    assert!(lines.contains(&"  Last rotated at 2026-12-15 10:00".into()));
    assert!(lines.contains(&"  log needs rotating".into()));
    assert_eq!(e.files(), ["app.log.1"]);
    assert_eq!(
        e.state(),
        "logrotate state -- version 2\n\"@D@/app.log\" 2026-12-16-0:5:9\n"
    );
}

#[test]
fn weekly_monthly_yearly_hourly() {
    let e = Env::new();
    for n in ["w", "m", "y", "h"] {
        e.put(&format!("{n}.log"), "x\n");
    }
    let conf = "rotate 1\n@D@/w.log {\n weekly\n}\n@D@/m.log {\n monthly\n}\n@D@/y.log {\n yearly\n}\n@D@/h.log {\n hourly\n}\n";
    fs::write(
        e.p("state"),
        format!(
            "logrotate state -- version 2\n\"{d}/w.log\" 2026-12-12-9:0:0\n\"{d}/m.log\" 2026-12-1-0:0:0\n\"{d}/y.log\" 2026-1-1-0:0:0\n\"{d}/h.log\" 2026-12-15-10:0:0\n",
            d = e.d()
        ),
    )
    .unwrap();
    // Saturday to Tuesday crosses a Sunday; the rest are not due.
    let (_, lines) = e.run(conf, &tuesday(), false);
    let decisions: Vec<_> = lines
        .iter()
        .filter(|l| l.contains("need"))
        .cloned()
        .collect();
    assert_eq!(
        decisions,
        [
            "  log needs rotating",
            "  log does not need rotating (log has already been rotated)",
            "  log does not need rotating (log has already been rotated)",
            "  log does not need rotating (log has already been rotated)",
        ]
    );
    // An hour later the hourly log is due as well.
    let (_, lines) = e.run(conf, &FixedClock::at(2026, 12, 15, 11, 0, 0), false);
    assert_eq!(
        lines
            .iter()
            .filter(|l| *l == "  log needs rotating")
            .count(),
        1
    );
    assert_eq!(e.files(), ["h.log.1", "m.log", "w.log.1", "y.log"]);
}

#[test]
fn dateext_names_use_the_clock() {
    let e = Env::new();
    e.put("a.log", "a\n");
    e.put("b.log", "b\n");
    e.put("c.log", "c\n");
    e.put("d.log", "d\n");
    let conf = "dateext\nrotate 1\n@D@/a.log {\n}\n@D@/b.log {\n dateyesterday\n}\n@D@/c.log {\n hourly\n datehourago\n}\n@D@/d.log {\n dateformat .%Y-%m-%d_%H%M%S_%s_%V_%z\n}\n";
    let (code, _) = e.run(conf, &tuesday(), true);
    assert_eq!(code, 0);
    assert_eq!(
        e.files(),
        [
            "a.log-20261215",
            "b.log-20261214",
            "c.log-2026121509",
            "d.log.2026-12-15_103000_1797330600_51_+0000"
        ]
    );
}

#[test]
fn dateext_keeps_rotate_count_and_refuses_overwrite() {
    let e = Env::new();
    e.put("app.log", "new\n");
    for day in ["20261210", "20261211", "20261212", "20261213"] {
        e.put(&format!("app.log-{day}.gz"), "x");
    }
    e.put("app.log-20261209", "uncompressed, not matched");
    let conf = "@D@/app.log {\n rotate 3\n dateext\n compress\n}\n";
    e.run(conf, &tuesday(), true);
    assert_eq!(
        e.files(),
        [
            "app.log-20261209",
            "app.log-20261212.gz",
            "app.log-20261213.gz",
            "app.log-20261215.gz"
        ]
    );
    assert_eq!(e.gunzip("app.log-20261215.gz"), "new\n");

    // Again on the same day: the destination exists.
    e.put("app.log", "again\n");
    let (code, lines) = e.run(conf, &tuesday(), true);
    assert_eq!(code, 1);
    assert!(
        lines
            .iter()
            .any(|l| l.ends_with("app.log-20261215.gz already exists, skipping rotation"))
    );
    assert_eq!(e.read("app.log"), "again\n");
}

#[test]
fn maxage_uses_file_times() {
    let e = Env::new();
    let now = tuesday().now;
    e.put("app.log", "x\n");
    e.put("app.log.1", "1\n");
    e.put("app.log.2", "2\n");
    e.put("app.log.3", "3\n");
    e.mtime("app.log.1", now - 86400);
    e.mtime("app.log.2", now - 9 * 86400);
    e.mtime("app.log.3", now - 30 * 86400);
    e.run(
        "@D@/app.log {\n rotate 10\n maxage 7\n}\n",
        &tuesday(),
        true,
    );
    assert_eq!(e.files(), ["app.log.1", "app.log.2"]);
    assert_eq!(e.read("app.log.1"), "x\n");
    assert_eq!(e.read("app.log.2"), "1\n");

    // The same with dated names.
    let e = Env::new();
    e.put("app.log", "x\n");
    e.put("app.log-20261201", "old\n");
    e.put("app.log-20261214", "recent\n");
    e.mtime("app.log-20261201", now - 14 * 86400);
    e.mtime("app.log-20261214", now - 86400);
    e.run(
        "@D@/app.log {\n rotate -1\n dateext\n maxage 7\n}\n",
        &tuesday(),
        true,
    );
    assert_eq!(e.files(), ["app.log-20261214", "app.log-20261215"]);
}

#[test]
fn minage_and_sizes() {
    let e = Env::new();
    let now = tuesday().now;
    e.put("young.log", "x\n");
    e.put("old.log", "x\n");
    e.mtime("young.log", now - 3600);
    e.mtime("old.log", now - 5 * 86400);
    fs::write(e.p("big.log"), vec![b'x'; 3000]).unwrap();
    e.put("small.log", "x\n");
    fs::write(
        e.p("state"),
        format!(
            "logrotate state -- version 2\n\"{d}/young.log\" 2026-12-1\n\"{d}/old.log\" 2026-12-1\n\"{d}/big.log\" 2026-12-15-10:0:0\n\"{d}/small.log\" 2026-12-1\n",
            d = e.d()
        ),
    )
    .unwrap();
    let conf = "rotate 1\n@D@/young.log @D@/old.log {\n daily\n minage 2\n}\n@D@/big.log {\n daily\n maxsize 2k\n}\n@D@/small.log {\n daily\n minsize 1k\n}\n";
    let (_, lines) = e.run(conf, &tuesday(), false);
    assert!(lines.contains(&"  log does not need rotating (log is too young)".into()));
    assert!(lines.contains(
        &"  log does not need rotating (log size is below the 'minsize' threshold)".into()
    ));
    assert_eq!(
        e.files(),
        ["big.log.1", "old.log.1", "small.log", "young.log"]
    );
}

#[test]
fn debug_changes_nothing() {
    let e = Env::new();
    e.put("a.log", "a\n");
    e.put("a.log.1", "old\n");
    let conf =
        "@D@/a.log {\n rotate 1\n compress\n create\n postrotate\n  touch @D@/ran\n endscript\n}\n";
    let (code, lines) = e.run_with(conf, &tuesday(), |o| {
        o.debug = true;
        o.force = true;
    });
    assert_eq!(code, 0);
    assert_eq!(e.files(), ["a.log", "a.log.1"]);
    assert!(!e.p("state").exists());
    assert!(lines[0].starts_with("warning: logrotate-rs in debug mode"));
    assert!(
        lines
            .iter()
            .any(|l| l == "renaming @D@/a.log to @D@/a.log.1")
    );
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("running script with args @D@/a.log @D@/a.log.1"))
    );
}

#[test]
fn state_file_variants() {
    let e = Env::new();
    e.put("a.log", "a\n");
    let conf = "@D@/a.log {\n rotate 1\n}\n";

    // /dev/null: no state is read or written.
    let (code, _) = e.run_with(conf, &tuesday(), |o| {
        o.state = "/dev/null".into();
        o.force = true;
    });
    assert_eq!(code, 0);
    assert_eq!(e.files(), ["a.log.1"]);

    // A corrupt state file is reported, replaced and the run goes on.
    e.put("a.log", "a\n");
    fs::write(e.p("state"), "nonsense\n").unwrap();
    fs::set_permissions(e.p("state"), fs::Permissions::from_mode(0o600)).unwrap();
    let (code, lines) = e.run(conf, &tuesday(), true);
    assert_eq!(code, 1);
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("error: bad top line in state file"))
    );
    assert!(
        e.state()
            .starts_with("logrotate state -- version 2\n\"@D@/a.log\" 2026-12-15-10:30:0")
    );

    // A world-readable state file is not locked, as logrotate does.
    fs::set_permissions(e.p("state"), fs::Permissions::from_mode(0o644)).unwrap();
    let (_, lines) = e.run(conf, &tuesday(), false);
    assert!(lines.iter().any(|l| l.contains("is world-readable")));

    // An unwritable place for it.
    let (code, _) = e.run_with(conf, &tuesday(), |o| {
        o.state = "/nonexistent/dir/state".into();
    });
    assert_eq!(code, 1);
}

#[test]
fn locked_state_exits_3() {
    let e = Env::new();
    e.put("a.log", "a\n");
    fs::write(e.p("state"), "").unwrap();
    fs::set_permissions(e.p("state"), fs::Permissions::from_mode(0o600)).unwrap();
    let (_held, _) = logrotate_rs::state::StateFile::open(&e.p("state"), true, false).unwrap();
    let (code, lines) = e.run("@D@/a.log {\n}\n", &tuesday(), false);
    assert_eq!(code, 3);
    assert!(lines.iter().any(|l| l.ends_with("is already locked")));
    let (code, _) = e.run_with("@D@/a.log {\n}\n", &tuesday(), |o| {
        o.skip_state_lock = true;
    });
    assert_eq!(code, 0);
}

#[test]
fn mail_is_warned_about() {
    let e = Env::new();
    e.put("a.log", "a\n");
    e.put("a.log.1", "old\n");
    let (code, lines) = e.run_with(
        "@D@/a.log {\n rotate 1\n mail root@localhost\n}\n",
        &tuesday(),
        |o| {
            o.force = true;
            o.mail = Some("/usr/bin/mail".into());
        },
    );
    assert_eq!(code, 0);
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("warning: mail is not supported; -m"))
    );
    assert!(
        lines
            .iter()
            .any(|l| l.contains("mail is not supported; old logs"))
    );
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("warning: not mailing @D@/a.log.2"))
    );
    assert_eq!(e.files(), ["a.log.1"]);
}

#[test]
fn su_to_another_user_fails_without_root() {
    if logrotate_rs::sys::euid() == 0 {
        return;
    }
    let e = Env::new();
    e.put("a.log", "a\n");
    let (code, lines) = e.run("@D@/a.log {\n su root root\n}\n", &tuesday(), true);
    assert_eq!(code, 1);
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("error: error switching euid to 0"))
    );
    assert_eq!(e.files(), ["a.log"]);
    let (code, _) = e.run("@D@/a.log {\n su no-such-user-xyz\n}\n", &tuesday(), true);
    assert_eq!(code, 1);
    let (code, _) = e.run(
        "@D@/a.log {\n su root no-such-group-xyz\n}\n",
        &tuesday(),
        true,
    );
    assert_eq!(code, 1);
}

#[test]
fn create_with_unknown_owner_still_rotates() {
    let e = Env::new();
    e.put("a.log", "a\n");
    let (code, lines) = e.run(
        "@D@/a.log {\n rotate 1\n create 0600 no-such-user-xyz no-such-group-xyz\n}\n",
        &tuesday(),
        true,
    );
    assert_eq!(code, 1);
    assert!(
        lines
            .iter()
            .any(|l| l == "error: unknown user 'no-such-user-xyz'")
    );
    assert_eq!(e.files(), ["a.log", "a.log.1"]);
    let mode = fs::metadata(e.p("a.log")).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
}

#[test]
fn olddir_on_the_fly_and_errors() {
    let e = Env::new();
    e.put("logs/a.log", "a\n");
    e.run(
        "@D@/logs/a.log {\n olddir ../archive\n createolddir 0700\n rotate 2\n}\n",
        &tuesday(),
        true,
    );
    assert_eq!(e.files(), ["archive/", "archive/a.log.1", "logs/"]);
    let mode = fs::metadata(e.p("archive")).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o700);

    // olddir that is a file.
    e.put("logs/a.log", "a\n");
    e.put("logs/file", "");
    let (code, lines) = e.run("@D@/logs/a.log {\n olddir file\n}\n", &tuesday(), true);
    assert_eq!(code, 1);
    assert!(lines.iter().any(|l| l.contains("is not a directory")));
}

#[test]
fn builtin_gzip_when_gzip_is_missing() {
    let e = Env::new();
    e.put("a.log", "zip me\n");
    let (code, lines) = e.run(
        "@D@/a.log {\n compress\n compresscmd /nonexistent/gzip\n compressoptions -9\n rotate 1\n}\n",
        &tuesday(),
        true,
    );
    assert_eq!(code, 0);
    assert_eq!(e.files(), ["a.log.1.gz"]);
    assert_eq!(e.gunzip("a.log.1.gz"), "zip me\n");
    let builtin = lines
        .iter()
        .any(|l| l == "compressing log with: built-in gzip");
    let path_gzip = lines.iter().any(|l| l == "compressing log with: gzip");
    assert!(builtin || path_gzip, "{lines:?}");
}

#[test]
fn hardlinks_symlinks_and_directories_are_skipped() {
    let e = Env::new();
    e.put("a.log", "a\n");
    fs::hard_link(e.p("a.log"), e.p("b.log")).unwrap();
    std::os::unix::fs::symlink("a.log", e.p("c.log")).unwrap();
    let (code, lines) = e.run("@D@/a.log @D@/c.log {\n}\n", &tuesday(), true);
    assert_eq!(code, 0);
    assert!(
        lines
            .iter()
            .any(|l| l.contains("has multiple (2) hard links"))
    );
    assert!(lines.iter().any(|l| l.contains("is symbolic link")));
    assert_eq!(e.files(), ["a.log", "b.log", "c.log"]);
}

#[test]
fn missing_logs() {
    let e = Env::new();
    let (code, lines) = e.run("@D@/gone.log {\n}\n", &tuesday(), true);
    assert_eq!(code, 1);
    assert!(
        lines
            .iter()
            .any(|l| l.ends_with("gone.log failed: No such file or directory"))
    );
    let (code, lines) = e.run("@D@/gone.log {\n missingok\n}\n", &tuesday(), true);
    assert_eq!(code, 0);
    assert!(
        lines
            .iter()
            .any(|l| l.ends_with("does not exist -- skipping"))
    );
    fs::create_dir(e.p("dir")).unwrap();
    let (_, lines) = e.run("@D@/none/*.log {\n}\n@D@/dir {\n}\n", &tuesday(), true);
    assert!(
        lines
            .iter()
            .any(|l| l == "No logs found. Rotation not needed.")
    );
}

#[test]
fn shred_removes_old_copies() {
    let e = Env::new();
    e.put("a.log", "a\n");
    e.put("a.log.1", "secret\n");
    let (code, _) = e.run(
        "@D@/a.log {\n rotate 1\n shred\n shredcycles 1\n}\n",
        &tuesday(),
        true,
    );
    if Path::new("/usr/bin/shred").exists() || Path::new("/bin/shred").exists() {
        assert_eq!(code, 0);
    }
    assert_eq!(e.files(), ["a.log.1"]);
    assert_eq!(e.read("a.log.1"), "a\n");
}
