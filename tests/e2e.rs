// End-to-end tests: run the built binary on real files in temporary
// directories, with a private state file, and check the resulting trees.

use assert_cmd::Command;
use std::fs::{self, File};
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

struct Tree {
    dir: tempfile::TempDir,
}

struct Out {
    code: i32,
    stdout: String,
    stderr: String,
}

impl Tree {
    fn new() -> Tree {
        Tree {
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

    fn mode(&self, name: &str) -> u32 {
        fs::metadata(self.p(name)).unwrap().permissions().mode() & 0o7777
    }

    /// Files and directories under the tree, without the config and state.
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
                if rel == "conf" || rel == "state" {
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

    fn conf(&self, text: &str) {
        fs::write(self.p("conf"), text.replace("@D@", &self.d())).unwrap();
    }

    fn run(&self, args: &[&str]) -> Out {
        let state = self.p("state");
        let conf = self.p("conf");
        let out = Command::cargo_bin("logrotate-rs")
            .unwrap()
            .arg("-s")
            .arg(&state)
            .args(args)
            .arg(&conf)
            .current_dir(self.dir.path())
            .output()
            .unwrap();
        let mask = |b: &[u8]| String::from_utf8_lossy(b).replace(&self.d(), "@D@");
        Out {
            code: out.status.code().unwrap_or(-1),
            stdout: mask(&out.stdout),
            stderr: mask(&out.stderr),
        }
    }

    fn force(&self) -> Out {
        self.run(&["-f"])
    }
}

fn bin() -> Command {
    Command::cargo_bin("logrotate-rs").unwrap()
}

#[test]
fn numbered_rotation_cycles() {
    let t = Tree::new();
    t.put("app.log", "gen 1\n");
    t.conf("@D@/app.log {\n rotate 3\n}\n");
    for g in 2..=5 {
        assert_eq!(t.force().code, 0);
        t.put("app.log", &format!("gen {g}\n"));
    }
    assert_eq!(
        t.files(),
        ["app.log", "app.log.1", "app.log.2", "app.log.3"]
    );
    assert_eq!(t.read("app.log.1"), "gen 4\n");
    assert_eq!(t.read("app.log.3"), "gen 2\n");
}

#[test]
fn compress_and_delaycompress() {
    let t = Tree::new();
    t.put("a.log", "a1\n");
    t.put("b.log", "b1\n");
    t.conf("compress\nrotate 2\n@D@/a.log {\n}\n@D@/b.log {\n delaycompress\n}\n");
    t.force();
    assert_eq!(t.files(), ["a.log.1.gz", "b.log.1"]);
    t.put("a.log", "a2\n");
    t.put("b.log", "b2\n");
    t.force();
    t.put("a.log", "a3\n");
    t.put("b.log", "b3\n");
    t.force();
    assert_eq!(
        t.files(),
        ["a.log.1.gz", "a.log.2.gz", "b.log.1", "b.log.2.gz"]
    );
    assert_eq!(t.gunzip("a.log.2.gz"), "a2\n");
    assert_eq!(t.read("b.log.1"), "b3\n");
    assert_eq!(t.gunzip("b.log.2.gz"), "b2\n");
}

#[test]
fn dateext_rotation() {
    let t = Tree::new();
    t.put("app.log", "today\n");
    t.put("app.log-20000101", "ancient\n");
    t.put("app.log-20000102", "ancient\n");
    t.conf("@D@/app.log {\n rotate 2\n dateext\n}\n");
    let out = t.force();
    assert_eq!(out.code, 0, "{}", out.stderr);
    let files = t.files();
    assert_eq!(files.len(), 2, "{files:?}");
    assert_eq!(files[0], "app.log-20000102");
    assert!(files[1].starts_with("app.log-20"));
    assert_eq!(t.read(&files[1]), "today\n");
}

#[test]
fn copytruncate_keeps_the_inode() {
    use std::os::unix::fs::MetadataExt;
    let t = Tree::new();
    t.put("app.log", "content\n");
    let ino = fs::metadata(t.p("app.log")).unwrap().ino();
    t.conf("@D@/app.log {\n rotate 1\n copytruncate\n}\n");
    assert_eq!(t.force().code, 0);
    assert_eq!(fs::metadata(t.p("app.log")).unwrap().ino(), ino);
    assert_eq!(t.read("app.log"), "");
    assert_eq!(t.read("app.log.1"), "content\n");
}

#[test]
fn copy_leaves_the_log_alone() {
    let t = Tree::new();
    t.put("app.log", "content\n");
    t.conf("@D@/app.log {\n rotate 1\n copy\n create 0600\n}\n");
    assert_eq!(t.force().code, 0);
    assert_eq!(t.read("app.log"), "content\n");
    assert_eq!(t.read("app.log.1"), "content\n");
}

#[test]
fn renamecopy() {
    let t = Tree::new();
    t.put("app.log", "content\n");
    t.conf("@D@/app.log {\n rotate 1\n renamecopy\n postrotate\n  ls @D@\n endscript\n}\n");
    let out = t.force();
    assert_eq!(out.code, 0);
    assert!(out.stdout.contains("app.log.tmp"));
    assert_eq!(t.files(), ["app.log.1"]);
}

#[test]
fn create_modes() {
    let t = Tree::new();
    t.put("a.log", "a\n");
    t.put("b.log", "b\n");
    fs::set_permissions(t.p("b.log"), fs::Permissions::from_mode(0o640)).unwrap();
    t.put("c.log", "c\n");
    t.conf("rotate 1\n@D@/a.log {\n create 0600\n}\n@D@/b.log {\n create\n}\n@D@/c.log {\n nocreate\n}\n");
    assert_eq!(t.force().code, 0);
    assert_eq!(t.mode("a.log"), 0o600);
    assert_eq!(t.mode("b.log"), 0o640);
    assert_eq!(t.read("a.log"), "");
    assert!(!t.p("c.log").exists());
}

#[test]
fn olddir_relative_and_missing() {
    let t = Tree::new();
    t.put("app.log", "x\n");
    fs::create_dir(t.p("old")).unwrap();
    t.conf("@D@/app.log {\n rotate 2\n olddir old\n compress\n}\n");
    assert_eq!(t.force().code, 0);
    assert_eq!(t.files(), ["old/", "old/app.log.1.gz"]);

    t.conf("@D@/app.log {\n olddir nope\n}\n");
    let out = t.force();
    assert_eq!(out.code, 1);
    assert!(out.stderr.contains("error verifying olddir path @D@/nope"));
}

#[test]
fn maxage_cleanup() {
    let t = Tree::new();
    t.put("app.log", "x\n");
    t.put("app.log.1", "recent\n");
    t.put("app.log.2", "stale\n");
    let f = File::options().write(true).open(t.p("app.log.2")).unwrap();
    f.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(40 * 86400))
        .unwrap();
    t.conf("@D@/app.log {\n rotate 5\n maxage 30\n}\n");
    assert_eq!(t.force().code, 0);
    assert_eq!(t.files(), ["app.log.1", "app.log.2"]);
    assert_eq!(t.read("app.log.2"), "recent\n");
}

#[test]
fn scripts_per_log() {
    let t = Tree::new();
    t.put("a.log", "a\n");
    t.put("b.log", "b\n");
    t.put("a.log.1", "old\n");
    t.conf(
        "@D@/*.log {\n rotate 1\n firstaction\n  echo \"first $1\"\n endscript\n prerotate\n  echo \"pre $1\"\n endscript\n postrotate\n  echo \"post $1 $2\"\n endscript\n preremove\n  echo \"rm $1\"\n endscript\n lastaction\n  echo \"last $1\"\n endscript\n}\n",
    );
    let out = t.force();
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "first @D@/*.log\npre @D@/a.log\npost @D@/a.log @D@/a.log.1\nrm @D@/a.log.2\npre @D@/b.log\npost @D@/b.log @D@/b.log.1\nlast @D@/*.log\n"
    );
}

#[test]
fn sharedscripts_run_once() {
    let t = Tree::new();
    t.put("a.log", "a\n");
    t.put("b.log", "b\n");
    t.conf(
        "@D@/a.log @D@/b.log {\n rotate 1\n sharedscripts\n prerotate\n  echo \"pre [$1] [$2]\"\n endscript\n postrotate\n  echo \"post [$1] [$2]\"\n endscript\n}\n",
    );
    let out = t.force();
    assert_eq!(out.code, 0);
    assert_eq!(
        out.stdout,
        "pre [@D@/a.log @D@/b.log] []\npost [@D@/a.log @D@/b.log] []\n"
    );
    assert_eq!(t.files(), ["a.log.1", "b.log.1"]);
}

#[test]
fn failing_scripts() {
    let t = Tree::new();
    t.put("a.log", "a\n");
    t.put("b.log", "b\n");
    t.conf(
        "@D@/a.log {\n rotate 1\n prerotate\n  exit 1\n endscript\n}\n@D@/b.log {\n rotate 1\n}\n",
    );
    let out = t.force();
    assert_eq!(out.code, 1);
    assert!(
        out.stderr
            .contains("error running non-shared prerotate script for @D@/a.log")
    );
    assert_eq!(t.files(), ["a.log", "b.log.1"]);
}

#[test]
fn missingok_and_notifempty() {
    let t = Tree::new();
    t.put("here.log", "x\n");
    fs::write(t.p("empty.log"), "").unwrap();
    t.conf("@D@/gone.log @D@/here.log @D@/empty.log {\n missingok\n notifempty\n rotate 1\n}\n");
    let out = t.force();
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(t.files(), ["empty.log", "here.log.1"]);

    t.conf("@D@/gone.log {\n}\n");
    let out = t.force();
    assert_eq!(out.code, 1);
    assert!(
        out.stderr
            .contains("error: stat of @D@/gone.log failed: No such file or directory")
    );
}

#[test]
fn size_threshold() {
    let t = Tree::new();
    fs::write(t.p("big.log"), vec![b'x'; 2048]).unwrap();
    t.put("small.log", "x\n");
    t.conf("@D@/*.log {\n size 1k\n rotate 1\n}\n");
    let out = t.run(&["-v"]);
    assert_eq!(out.code, 0);
    assert!(
        out.stderr
            .contains("log size is below the 'size' threshold")
    );
    assert_eq!(t.files(), ["big.log.1", "small.log"]);
}

#[test]
fn state_file_written_in_logrotate_format() {
    let t = Tree::new();
    t.put("a.log", "x\n");
    t.conf("@D@/a.log {\n daily\n}\n");
    t.run(&[]);
    let st = fs::read_to_string(t.p("state")).unwrap();
    let mut lines = st.lines();
    assert_eq!(lines.next(), Some("logrotate state -- version 2"));
    let entry = lines.next().unwrap();
    assert!(entry.starts_with(&format!("\"{}/a.log\" 20", t.d())));
    assert!(entry.ends_with(":0:0"));
    assert_eq!(t.mode("state"), 0o640);
}

#[test]
fn include_directory_and_taboo() {
    let t = Tree::new();
    t.put("a.log", "a\n");
    t.put("b.log", "b\n");
    t.put("conf.d/a", &format!("{}/a.log {{\n rotate 1\n}}\n", t.d()));
    t.put(
        "conf.d/b.rpmsave",
        &format!("{}/b.log {{\n rotate 1\n}}\n", t.d()),
    );
    t.conf("include @D@/conf.d\n");
    let out = t.run(&["-f", "-v"]);
    assert_eq!(out.code, 0);
    assert!(
        out.stderr
            .contains("Ignoring b.rpmsave, because of *.rpmsave pattern match")
    );
    assert_eq!(
        t.files(),
        [
            "a.log.1",
            "b.log",
            "conf.d/",
            "conf.d/a",
            "conf.d/b.rpmsave"
        ]
    );
}

#[test]
fn debug_mode_is_a_dry_run() {
    let t = Tree::new();
    t.put("a.log", "a\n");
    t.conf("@D@/a.log {\n rotate 1\n compress\n postrotate\n  echo ran\n endscript\n}\n");
    let out = t.run(&["-d", "-f"]);
    assert_eq!(out.code, 0);
    assert_eq!(out.stdout, "");
    assert!(out.stderr.contains("renaming @D@/a.log to @D@/a.log.1"));
    assert_eq!(t.files(), ["a.log"]);
    assert!(!t.p("state").exists());
}

#[test]
fn log_file_gets_verbose_output() {
    let t = Tree::new();
    t.put("a.log", "a\n");
    t.conf("@D@/a.log {\n rotate 1\n}\n");
    let log = t.p("run.log");
    let out = t.run(&["-f", "-l", log.to_str().unwrap()]);
    assert_eq!(out.code, 0);
    assert_eq!(out.stderr, "");
    let text = fs::read_to_string(&log).unwrap();
    assert!(text.contains("rotating pattern:"));
    assert!(text.contains("log needs rotating"));

    let out = t.run(&["-l", "/nonexistent/dir/run.log"]);
    assert_eq!(out.code, 1);
}

#[test]
fn mail_option_warns() {
    let t = Tree::new();
    t.put("a.log", "a\n");
    t.conf("@D@/a.log {\n}\n");
    let out = t.run(&["-m", "/usr/bin/mail"]);
    assert_eq!(out.code, 0);
    assert!(out.stderr.contains("warning: mail is not supported"));
}

#[test]
fn config_errors_exit_1() {
    let t = Tree::new();
    t.put("a.log", "a\n");
    t.conf("@D@/a.log {\n rotate abc\n}\n");
    let out = t.force();
    assert_eq!(out.code, 1);
    assert!(out.stderr.contains("conf:2 bad rotation count 'abc'"));
    assert_eq!(t.files(), ["a.log"]);
}

#[test]
fn no_arguments_prints_usage() {
    let out = bin().output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("Usage: logrotate-rs"));
}

#[test]
fn version_usage_help() {
    let out = bin().arg("--version").output().unwrap();
    assert!(out.status.success());
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(s.starts_with(&format!("logrotate-rs {}\n", env!("CARGO_PKG_VERSION"))));
    assert!(s.contains("Default state file path:    /var/lib/logrotate/status"));

    let out = bin().arg("--usage").output().unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("Usage: logrotate-rs [-dfv?]"));

    let out = bin().arg("-?").output().unwrap();
    assert!(out.status.success());
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(s.contains("--skip-state-lock"));
    assert!(!s.contains("--man"));
}

#[test]
fn bad_option_exits_2() {
    let out = bin().arg("-x").output().unwrap();
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn man_and_completions() {
    let out = bin().arg("--man").output().unwrap();
    assert!(out.status.success());
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(s.starts_with(".ie"));
    assert!(s.contains(".TH logrotate-rs 8"));
    for sh in ["bash", "zsh", "fish"] {
        let out = bin().args(["--completions", sh]).output().unwrap();
        assert!(out.status.success(), "{sh}");
        assert!(String::from_utf8_lossy(&out.stdout).contains("logrotate-rs"));
    }
}

#[test]
fn several_config_files() {
    let t = Tree::new();
    t.put("a.log", "a\n");
    t.put("b.log", "b\n");
    t.put(
        "first",
        &format!("compress\n{}/a.log {{\n rotate 1\n}}\n", t.d()),
    );
    t.conf("@D@/b.log {\n rotate 1\n}\n");
    let out = bin()
        .arg("-f")
        .arg("-s")
        .arg(t.p("state"))
        .arg(t.p("first"))
        .arg(t.p("conf"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    // Globals carry over to later files.
    assert_eq!(t.files(), ["a.log.1.gz", "b.log.1.gz", "first"]);
}
