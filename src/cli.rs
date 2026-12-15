use clap::{ArgAction, Parser};
use std::path::PathBuf;

/// How logrotate-rs relates to logrotate, for --help and the man page.
macro_rules! compatibility {
    () => {
        "logrotate-rs reads logrotate's configuration files and state file and
takes the same command line, so it can run in logrotate's place from cron
or a systemd timer. It installs as logrotate-rs and sets up no schedule of
its own.

The mail and maillast/mailfirst directives and -m are accepted, with a
warning; logs are removed instead of mailed. Scripts are run with /bin/sh
and get the same arguments as under logrotate. When the gzip command is
not installed, compression with the default gzip settings uses a built-in
gzip encoder."
    };
}

pub const COMPATIBILITY: &str = compatibility!();

pub const DIRECTIVES: &str = "\
Frequency: hourly, daily, weekly [weekday], monthly, yearly, size SIZE,
minsize SIZE, maxsize SIZE (SIZE takes k, M or G).

Rotation: rotate COUNT, start COUNT, maxage DAYS, minage DAYS, olddir DIR,
noolddir, createolddir [MODE [OWNER [GROUP]]], nocreateolddir, su USER
[GROUP], missingok, nomissingok, ifempty, notifempty, allowhardlink,
noallowhardlink, ignoreduplicates.

Files: create [MODE] [OWNER [GROUP]], nocreate, copy, nocopy, copytruncate,
nocopytruncate, renamecopy, norenamecopy, shred, noshred, shredcycles COUNT.

Compression: compress, nocompress, delaycompress, nodelaycompress,
compresscmd, uncompresscmd, compressext, compressoptions.

Names: dateext, nodateext, dateformat FORMAT (%Y %m %d %H %M %S %V %s %z),
dateyesterday, datehourago, extension EXT, addextension EXT.

Scripts, each ended by endscript: prerotate, postrotate, firstaction,
lastaction, preremove; sharedscripts, nosharedscripts.

Config files: include FILE_OR_DIR, tabooext [+] LIST, taboopat [+] LIST.

Mail (warns, does not mail): mail ADDRESS, nomail, mailfirst, maillast.";

pub const EXIT_STATUS: &str = "\
0 on success, 1 if an error occurred (the state file is still updated), 2
for a bad command line and 3 if the state file is locked by another run.";

/// Rotates, compresses and removes log files, reading logrotate's
/// configuration and state files.
#[derive(Parser)]
#[command(
    name = "logrotate-rs",
    version,
    about,
    override_usage = "logrotate-rs [OPTION...] <configfile>...",
    disable_help_flag = true,
    disable_version_flag = true,
    after_long_help = concat!("Compatibility with logrotate:\n\n", compatibility!())
)]
pub struct Cli {
    /// Config files or directories, read in order.
    #[arg(value_name = "CONFIGFILE")]
    pub configs: Vec<PathBuf>,

    /// Don't do anything, just test and print debug messages.
    #[arg(short = 'd', long)]
    pub debug: bool,

    /// Force file rotation.
    #[arg(short = 'f', long)]
    pub force: bool,

    /// Command to send mail with (accepted; mail is not supported).
    #[arg(short = 'm', long, value_name = "COMMAND")]
    pub mail: Option<String>,

    /// Path of state file.
    #[arg(short = 's', long, value_name = "STATEFILE")]
    pub state: Option<PathBuf>,

    /// Do not lock the state file.
    #[arg(long)]
    pub skip_state_lock: bool,

    /// Wait for the lock on the state file.
    #[arg(long)]
    pub wait_for_state_lock: bool,

    /// Display messages during rotation.
    #[arg(short = 'v', long)]
    pub verbose: bool,

    /// Log file, or 'syslog' to log to syslog.
    #[arg(short = 'l', long, value_name = "LOGFILE")]
    pub log: Option<String>,

    /// Display version information.
    #[arg(long)]
    pub version: bool,

    /// Show this help message.
    #[arg(short = '?', long, action = ArgAction::Help)]
    pub help: Option<bool>,

    /// Display brief usage message.
    #[arg(long)]
    pub usage: bool,
}

/// What the binary parses: the documented options plus hidden packaging
/// flags. The man page and completions are rendered from [`Cli`] alone, so
/// the hidden flags never show up in them.
#[derive(Parser)]
#[command(
    name = "logrotate-rs",
    version,
    about,
    override_usage = "logrotate-rs [OPTION...] <configfile>...",
    disable_help_flag = true,
    disable_version_flag = true,
    after_long_help = concat!("Compatibility with logrotate:\n\n", compatibility!())
)]
pub struct Args {
    #[command(flatten)]
    pub cli: Cli,

    /// Print the man page and exit.
    #[arg(long, hide = true, exclusive = true)]
    pub man: bool,

    /// Print shell completions for SHELL and exit.
    #[arg(long, hide = true, exclusive = true, value_name = "SHELL")]
    pub completions: Option<clap_complete::Shell>,
}

pub const USAGE: &str = "\
Usage: logrotate-rs [-dfv?] [-d|--debug] [-f|--force] [-m|--mail=command]
        [-s|--state=statefile] [--skip-state-lock] [--wait-for-state-lock]
        [-v|--verbose] [-l|--log=logfile] [--version] [-?|--help] [--usage]
        [OPTION...] <configfile>
";

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn command_is_valid() {
        Cli::command().debug_assert();
        Args::command().debug_assert();
    }

    #[test]
    fn parses_logrotate_style() {
        let a = Args::try_parse_from([
            "logrotate-rs",
            "-dfv",
            "-s",
            "/tmp/st",
            "--log=/tmp/l",
            "-m",
            "mail",
            "a.conf",
            "b.d",
        ])
        .unwrap();
        assert!(a.cli.debug && a.cli.force && a.cli.verbose);
        assert_eq!(a.cli.state, Some(PathBuf::from("/tmp/st")));
        assert_eq!(a.cli.log.as_deref(), Some("/tmp/l"));
        assert_eq!(a.cli.configs.len(), 2);
        let a = Args::try_parse_from(["logrotate-rs", "--state=/x", "--skip-state-lock"]).unwrap();
        assert!(a.cli.skip_state_lock);
        assert!(Args::try_parse_from(["logrotate-rs", "-x"]).is_err());
    }
}
