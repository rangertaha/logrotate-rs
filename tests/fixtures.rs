// Parser tests on config files laid out like the ones packages install in
// /etc/logrotate.d. The fixtures were written for this project; they use the
// same constructs (multi-line scripts with backslash continuations, braces
// on their own line, indented closing braces, several patterns per block,
// comments between directives) without copying any package's file.

use std::path::{Path, PathBuf};

use logrotate_rs::config::{Config, CreateSpec, Criterion, Level, LogEntry, Reader};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

/// Reads logrotate.conf with its include pointed at the fixture directory.
fn load() -> Config {
    let dir = fixtures();
    let text = std::fs::read_to_string(dir.join("logrotate.conf"))
        .unwrap()
        .replace("@DIR@", &dir.display().to_string());
    let mut r = Reader::new();
    r.parse_str("logrotate.conf", &text);
    r.finish()
}

fn entry<'a>(c: &'a Config, pattern: &str) -> &'a LogEntry {
    c.entries
        .iter()
        .find(|e| e.pattern == pattern)
        .unwrap_or_else(|| panic!("no entry for {pattern}"))
}

#[test]
fn whole_tree_parses_cleanly() {
    let c = load();
    let problems: Vec<_> = c
        .messages
        .iter()
        .filter(|m| m.level != Level::Info)
        .collect();
    assert!(problems.is_empty(), "{problems:?}");
    let patterns: Vec<_> = c.entries.iter().map(|e| e.pattern.as_str()).collect();
    assert_eq!(
        patterns,
        [
            "/var/log/archive/*.log",
            "/var/log/boot.log",
            "/var/log/broker/broker.log",
            "/var/log/btmp",
            "/var/log/cache/cache-server*.log",
            "/var/lib/database/server.log /var/log/database/*.log",
            "/var/log/queue/queue.log",
            "/var/log/scanner/scanner.log",
            "/var/log/speech/speech.log /var/log/speech/speech-protocol.log",
            "/var/log/speech/debug-a /var/log/speech/debug-b /var/log/speech/debug-c",
            "/var/log/webserver/*.log",
            "/var/log/wtmp",
        ]
    );
}

#[test]
fn taboo_files_are_skipped() {
    let c = load();
    let skipped: Vec<_> = c
        .messages
        .iter()
        .filter(|m| m.text.starts_with("Ignoring"))
        .map(|m| m.text.as_str())
        .collect();
    assert_eq!(
        skipped,
        [
            "Ignoring app.dpkg-old, because of *.dpkg-old pattern match",
            "Ignoring editor~, because of *~ pattern match",
        ]
    );
    assert!(c.entries.iter().all(|e| !e.pattern.contains("old-app")));
}

#[test]
fn globals_reach_included_blocks() {
    let c = load();
    // weekly, rotate 4 and create come from logrotate.conf.
    let e = entry(&c, "/var/log/btmp");
    assert_eq!(e.opts.criterion, Criterion::Monthly);
    assert_eq!(e.opts.rotate, 1);
    let e = entry(&c, "/var/log/queue/queue.log");
    assert_eq!(e.opts.criterion, Criterion::Weekly(0));
    assert_eq!(e.opts.rotate, 4);
    assert!(e.opts.copy_truncate && e.opts.shared_scripts && e.opts.compress);
    assert_eq!(e.opts.su, Some(("_queue".into(), Some("_queue".into()))));
    assert_eq!(
        e.opts.create,
        Some(CreateSpec {
            mode: Some(0o640),
            owner: Some("_queue".into()),
            group: Some("_queue".into())
        })
    );
}

#[test]
fn webserver_scripts_keep_continuations() {
    let c = load();
    let e = entry(&c, "/var/log/webserver/*.log");
    let o = &e.opts;
    assert_eq!(o.criterion, Criterion::Daily);
    assert_eq!(o.rotate, 14);
    assert!(o.missing_ok && o.compress && o.delay_compress && !o.if_empty);
    assert!(o.shared_scripts);
    let pre = o.prerotate.as_deref().unwrap();
    assert!(pre.contains("run-parts /etc/logrotate.d/webserver-prerotate; \\"));
    assert!(pre.ends_with("\t\tfi \\"));
    assert!(o.postrotate.as_deref().unwrap().contains("kill -USR1"));
    assert_eq!(e.files, [PathBuf::from("/var/log/webserver/*.log")]);
}

#[test]
fn database_sizes_and_comments() {
    let c = load();
    let e = entry(&c, "/var/lib/database/server.log /var/log/database/*.log");
    let o = &e.opts;
    assert_eq!(o.criterion, Criterion::Monthly);
    assert_eq!(o.max_size, Some(500 * 1024 * 1024));
    assert_eq!(o.min_size, Some(50 * 1024 * 1024));
    assert_eq!(o.rotate, 6);
    assert_eq!(e.files.len(), 2);
    let post = o.postrotate.as_deref().unwrap();
    assert_eq!(post.lines().count(), 4);
}

#[test]
fn broker_size_overrides_daily() {
    let c = load();
    let o = &entry(&c, "/var/log/broker/broker.log").opts;
    assert_eq!(o.criterion, Criterion::Size);
    assert_eq!(o.size, 100 * 1024);
    assert_eq!(o.create, None);
}

#[test]
fn brace_layouts() {
    let c = load();
    let boot = entry(&c, "/var/log/boot.log");
    assert!(boot.opts.copy_truncate);
    assert_eq!(boot.opts.rotate, 7);
    let scanner = entry(&c, "/var/log/scanner/scanner.log");
    assert_eq!(scanner.opts.criterion, Criterion::Weekly(0));
    assert_eq!(
        scanner.opts.create,
        Some(CreateSpec {
            mode: Some(0o640),
            owner: Some("scanner".into()),
            group: Some("adm".into())
        })
    );
}

#[test]
fn two_blocks_in_one_file() {
    let c = load();
    let a = entry(
        &c,
        "/var/log/speech/speech.log /var/log/speech/speech-protocol.log",
    );
    let b = entry(
        &c,
        "/var/log/speech/debug-a /var/log/speech/debug-b /var/log/speech/debug-c",
    );
    assert_eq!(a.opts.rotate, 7);
    assert!(a.opts.postrotate.is_some());
    assert_eq!(b.opts.rotate, 2);
    assert!(b.opts.postrotate.is_none());
    assert_eq!(b.files.len(), 3);
}

#[test]
fn every_naming_directive() {
    let c = load();
    let o = &entry(&c, "/var/log/archive/*.log").opts;
    assert_eq!(o.criterion, Criterion::Weekly(1));
    assert_eq!(o.olddir.as_deref(), Some("/var/log/archive/old"));
    assert_eq!(o.create_olddir.as_ref().unwrap().mode, Some(0o750));
    assert!(o.dateext && o.date_yesterday);
    assert_eq!(o.date_format(), "-%Y-%m-%d");
    assert_eq!(o.extension.as_deref(), Some(".log"));
    assert_eq!(o.compress_cmd, "/usr/bin/xz");
    assert_eq!(o.compress_ext, ".xz");
    assert_eq!(o.compress_options, "-T0 -9");
    assert_eq!(o.max_age, Some(90));
    assert_eq!(o.start, 0);
    assert!(o.shred);
    assert_eq!(o.shred_cycles, Some(2));
    assert_eq!(o.mail, None);
}

#[test]
fn reading_the_directory_directly() {
    let mut r = Reader::new();
    r.read_path(&fixtures().join("logrotate.d"));
    let c = r.finish();
    assert_eq!(c.entries.len(), 11);
    // Without logrotate.conf the built-in defaults apply.
    let o = &entry(&c, "/var/log/cache/cache-server*.log").opts;
    assert_eq!(o.criterion, Criterion::Weekly(0));
    let o = &entry(&c, "/var/log/btmp").opts;
    assert_eq!(o.rotate, 1);
    let o = &entry(&c, "/var/log/boot.log").opts;
    assert_eq!(o.create, None);
    let read: Vec<_> = c
        .messages
        .iter()
        .filter(|m| m.text.starts_with("reading config file"))
        .map(|m| {
            m.text
                .trim_start_matches("reading config file ")
                .to_string()
        })
        .collect();
    assert_eq!(
        read,
        [
            "archive",
            "boot",
            "broker",
            "btmp",
            "cache",
            "database",
            "queue",
            "scanner",
            "speech",
            "webserver"
        ]
    );
}

#[test]
fn missing_and_recursive_includes() {
    let mut r = Reader::new();
    r.read_path(Path::new("/nonexistent/logrotate.conf"));
    let c = r.finish();
    assert!(c.has_errors());
    assert_eq!(
        c.messages[0].text,
        "cannot stat /nonexistent/logrotate.conf: No such file or directory"
    );

    let d = tempfile::tempdir().unwrap();
    let a = d.path().join("a.conf");
    std::fs::write(&a, format!("include {}\n", a.display())).unwrap();
    let mut r = Reader::new();
    r.read_path(&a);
    let c = r.finish();
    assert!(
        c.messages
            .iter()
            .any(|m| m.text.contains("recursive include"))
    );
}

#[test]
fn strict_permissions_reject_writable_files() {
    use std::os::unix::fs::PermissionsExt;
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("loose.conf");
    std::fs::write(&f, "/tmp/x.log {\n}\n").unwrap();
    std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o666)).unwrap();
    let mut r = Reader::new();
    r.strict_perms = true;
    r.read_path(&f);
    let c = r.finish();
    assert!(c.has_errors());
    assert!(c.entries.is_empty());
    std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644)).unwrap();
    let mut r = Reader::new();
    r.strict_perms = true;
    r.read_path(&f);
    assert_eq!(r.finish().entries.len(), 1);
}
