// Opt-in black-box comparison with the system logrotate. Ignored by default
// because the result depends on the installed logrotate version; run with:
//
//   cargo test --release --test compare -- --ignored
//
// It runs scripts/compare.sh, which builds identical trees of log files in
// a temporary directory, runs both programs with the same config and a
// private state file, and diffs the trees, the state files, the script
// output and the exit status. Skipped when logrotate is not installed or
// when running as root.

use std::path::Path;
use std::process::Command;

#[test]
#[ignore]
fn matches_logrotate() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let out = Command::new("bash")
        .arg(root.join("scripts/compare.sh"))
        .env("RS_BIN", env!("CARGO_BIN_EXE_logrotate-rs"))
        .current_dir(root)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    eprintln!("{stdout}");
    assert!(out.status.success(), "{stdout}");
}
