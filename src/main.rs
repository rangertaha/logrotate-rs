mod cli;

use std::io::{self, Write};
use std::process::ExitCode;

use clap::{CommandFactory, Parser};

use cli::{Args, Cli};
use logrotate_rs::app::{self, DEFAULT_STATE, RunOptions};
use logrotate_rs::log::Logger;
use logrotate_rs::time::SystemClock;

const BIN: &str = "logrotate-rs";

fn main() -> ExitCode {
    let args = Args::parse();
    match run(args) {
        Ok(code) => ExitCode::from(code as u8),
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{BIN}: {e}");
            ExitCode::FAILURE
        }
    }
}

fn version() -> String {
    format!(
        "{BIN} {}\n\n    Default mail command:       (mail is not supported)\n    Default compress command:   /bin/gzip\n    Default uncompress command: /bin/gunzip\n    Default compress extension: .gz\n    Default state file path:    {DEFAULT_STATE}\n    ACL support:                no\n    SELinux support:            no\n",
        env!("CARGO_PKG_VERSION")
    )
}

fn run(args: Args) -> io::Result<i32> {
    if args.man {
        print(&man_page()?)?;
        return Ok(0);
    }
    if let Some(shell) = args.completions {
        // Generated into memory: writing straight to stdout panics on errors.
        let mut script = Vec::new();
        clap_complete::generate(shell, &mut Cli::command(), BIN, &mut script);
        print(&script)?;
        return Ok(0);
    }
    let cli = args.cli;
    if cli.version {
        print(version().as_bytes())?;
        return Ok(0);
    }
    if cli.usage {
        print(cli::USAGE.as_bytes())?;
        return Ok(0);
    }
    if cli.configs.is_empty() {
        eprint!(
            "{BIN} {} - a Rust rewrite of logrotate, MIT licensed\n\n{}",
            env!("CARGO_PKG_VERSION"),
            cli::USAGE
        );
        return Ok(1);
    }

    let mut log = Logger::stderr(cli.verbose || cli.debug);
    if let Some(dest) = &cli.log {
        if dest == "syslog" {
            log.set_syslog();
        } else {
            match std::fs::File::create(dest) {
                Ok(f) => log.set_file(Box::new(f)),
                Err(e) => {
                    eprintln!(
                        "error: cannot open log file {dest}: {}",
                        logrotate_rs::config::strerror(&e)
                    );
                    return Ok(1);
                }
            }
        }
    }
    let opts = RunOptions {
        configs: cli.configs,
        state: cli.state.unwrap_or_else(|| DEFAULT_STATE.into()),
        debug: cli.debug,
        force: cli.force,
        skip_state_lock: cli.skip_state_lock,
        wait_for_state_lock: cli.wait_for_state_lock,
        mail: cli.mail,
    };
    Ok(app::run(&opts, &SystemClock, &mut log))
}

fn print(b: &[u8]) -> io::Result<()> {
    let mut out = io::stdout().lock();
    out.write_all(b)?;
    out.flush()
}

fn roff(text: &str) -> String {
    // Escape backslashes, dashes (so options copy as typed), and dots that
    // would start a request.
    text.replace('\\', "\\e")
        .replace('-', "\\-")
        .replace("\n.", "\n\\&.")
}

/// The man page: clap's sections, then the directives, exit status and
/// compatibility notes.
fn man_page() -> io::Result<Vec<u8>> {
    let man = clap_mangen::Man::new(Cli::command()).section("8");
    let mut page = Vec::new();
    man.render_title(&mut page)?;
    man.render_name_section(&mut page)?;
    man.render_synopsis_section(&mut page)?;
    man.render_description_section(&mut page)?;
    man.render_options_section(&mut page)?;
    page.extend_from_slice(b".SH CONFIGURATION\n.PP\nThe configuration language is logrotate's; see logrotate(8). Directives:\n");
    for para in cli::DIRECTIVES.split("\n\n") {
        page.extend_from_slice(format!(".PP\n{}\n", roff(para)).as_bytes());
    }
    page.extend_from_slice(format!(".SH EXIT STATUS\n{}\n", roff(cli::EXIT_STATUS)).as_bytes());
    page.extend_from_slice(
        format!(
            ".SH FILES\n.TP\n{}\nDefault state file, shared with logrotate.\n",
            roff(DEFAULT_STATE)
        )
        .as_bytes(),
    );
    page.extend_from_slice(b".SH COMPATIBILITY\n");
    for para in cli::COMPATIBILITY.split("\n\n") {
        page.extend_from_slice(format!(".PP\n{}\n", roff(para)).as_bytes());
    }
    page.extend_from_slice(b".SH SEE ALSO\nlogrotate(8), gzip(1), shred(1)\n");
    man.render_version_section(&mut page)?;
    Ok(page)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn man_page_sections() {
        let page = String::from_utf8(man_page().unwrap()).unwrap();
        assert!(page.contains(".TH logrotate-rs 8"));
        for s in ["CONFIGURATION", "EXIT STATUS", "FILES", "COMPATIBILITY"] {
            assert!(page.contains(&format!(".SH {s}")), "{s}");
        }
        assert!(page.contains("logrotate\\-rs"));
    }

    #[test]
    fn version_text() {
        assert!(version().starts_with("logrotate-rs 0.1.0\n"));
    }
}
