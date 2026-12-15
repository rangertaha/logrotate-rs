# logrotate-rs

[![Build](https://github.com/rangertaha/logrotate-rs/actions/workflows/release.yml/badge.svg)](https://github.com/rangertaha/logrotate-rs/actions/workflows/release.yml)
[![Coverage](https://img.shields.io/endpoint?url=https://rangertaha.github.io/logrotate-rs/coverage.json)](https://rangertaha.github.io/logrotate-rs/)
[![Release](https://img.shields.io/github/v/release/rangertaha/logrotate-rs)](https://github.com/rangertaha/logrotate-rs/releases/latest)
[![crates.io](https://img.shields.io/crates/v/logrotate-rs.svg)](https://crates.io/crates/logrotate-rs)
[![Docs](https://img.shields.io/badge/docs-site-blue.svg)](https://rangertaha.github.io/logrotate-rs/)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Rust 1.88+](https://img.shields.io/badge/rust-1.88%2B-orange.svg)](https://www.rust-lang.org)
[![Dependencies](https://deps.rs/repo/github/rangertaha/logrotate-rs/status.svg)](https://deps.rs/repo/github/rangertaha/logrotate-rs)
[![Downloads](https://img.shields.io/github/downloads/rangertaha/logrotate-rs/total)](https://github.com/rangertaha/logrotate-rs/releases)
[![Stars](https://img.shields.io/github/stars/rangertaha/logrotate-rs)](https://github.com/rangertaha/logrotate-rs/stargazers)

A Rust rewrite of logrotate. It rotates, compresses and removes log files.
It reads logrotate's configuration files and its state file and takes the
same command line, so it can run in logrotate's place from cron or a
systemd timer (see [Compared with logrotate](#compared-with-logrotate)).

* logrotate's config format: global options, log file blocks, several
  patterns per block, globs, `~/` paths, shell-style quoting, comments,
  `include` of files and directories with `tabooext` and `taboopat`
* Time and size criteria: `hourly`, `daily`, `weekly [weekday]`, `monthly`,
  `yearly`, `size`, `minsize`, `maxsize`, `minage`, `maxage`
* Numbered (`rotate`, `start`) and dated (`dateext`, `dateformat`,
  `dateyesterday`, `datehourago`) names, `extension`, `addextension`,
  `olddir` and `createolddir`
* `create`, `copy`, `copytruncate`, `renamecopy`, `shred`, `su`,
  `missingok`, `notifempty`, `allowhardlink`, `ignoreduplicates`
* Compression by running `gzip` (or `compresscmd`) like logrotate, with
  `delaycompress`, `compressext` and `compressoptions`; a built-in gzip
  encoder is used when gzip is not installed
* `prerotate`, `postrotate`, `firstaction`, `lastaction` and `preremove`
  scripts, run with `/bin/sh` and the same arguments as logrotate, per log
  or once with `sharedscripts`
* The state file in logrotate's format, locked against parallel runs
* logrotate's options (`-d`, `-f`, `-v`, `-s`, `-l`, `--skip-state-lock`,
  `--wait-for-state-lock`) and exit codes (0, 1 on errors, 3 when the state
  file is locked)

![logrotate-rs -v rotating a log](docs/images/verbose.png)

## Requirements

* [Rust](https://www.rust-lang.org/tools/install) 1.88 or newer (edition 2024)
* Linux or another Unix (it uses `libc` for users, groups and file locks)
* `/bin/sh` for scripts, and `gzip` or the configured `compresscmd`

## Installation

Download the `.deb`, `.rpm` or tarball for x86_64 or aarch64 from the
[Releases](https://github.com/rangertaha/logrotate-rs/releases) page. All
of them hold a static binary, so they install on any distribution release.
They include the man page and bash, zsh and fish completions.

```bash
sudo dpkg -i logrotate-rs_0.1.0-1_amd64.deb      # or _arm64.deb
# or
sudo rpm -i logrotate-rs-0.1.0-1.x86_64.rpm      # or .aarch64.rpm
```

The packages install `/usr/bin/logrotate-rs` only. They do not replace
logrotate, add a cron job or enable a timer, so nothing changes until you
run it. An example systemd service and timer are in
`/usr/share/doc/logrotate-rs/examples/`:

```bash
sudo cp /usr/share/doc/logrotate-rs/examples/logrotate-rs.* /etc/systemd/system/
sudo systemctl disable --now logrotate.timer     # stop logrotate's own timer
sudo systemctl enable --now logrotate-rs.timer
```

From crates.io:

```bash
cargo install logrotate-rs
```

From source:

```bash
git clone https://github.com/rangertaha/logrotate-rs
cd logrotate-rs
make build      # or: cargo build --release
```

## Usage

Give it the same config files as logrotate. Try a dry run first: `-d`
prints what would happen and changes nothing, not even the state file.

```
$ logrotate-rs -d /etc/logrotate.conf
```

A config under `/tmp` with one log, rotated with `-f` (force) and `-v`
(verbose) as in the screenshot above, leaves this behind:

```
$ cat /tmp/logdemo/app.conf
/tmp/logdemo/log/app.log {
    daily
    rotate 3
    compress
    delaycompress
    create 0640
    postrotate
        echo "app: reopening $1"
    endscript
}
$ logrotate-rs -v -f -s /tmp/logdemo/status /tmp/logdemo/app.conf
...
$ ls /tmp/logdemo/log
app.log  app.log.1  app.log.2.gz
$ cat /tmp/logdemo/status
logrotate state -- version 2
"/tmp/logdemo/log/app.log" 2026-12-15-11:32:31
```

Run again the same day without `-f`, the `daily` log is not due:

```
$ logrotate-rs -d -s /tmp/logdemo/status /tmp/logdemo/app.conf
warning: logrotate-rs in debug mode does nothing except printing debug messages!  Consider using verbose mode (-v) instead if this is not what you want.

reading config file /tmp/logdemo/app.conf
Reading state from file: /tmp/logdemo/status

Handling 1 logs

rotating pattern: /tmp/logdemo/log/app.log after 1 days empty log files are rotated, (3 rotations), old logs are removed
considering log /tmp/logdemo/log/app.log
  Now: 2026-12-15 11:32
  Last rotated at 2026-12-15 11:32
  log does not need rotating (log has already been rotated)
```

Other options:

```
$ logrotate-rs --usage
Usage: logrotate-rs [-dfv?] [-d|--debug] [-f|--force] [-m|--mail=command]
        [-s|--state=statefile] [--skip-state-lock] [--wait-for-state-lock]
        [-v|--verbose] [-l|--log=logfile] [--version] [-?|--help] [--usage]
        [OPTION...] <configfile>
```

* `-s FILE` uses another state file (`/var/lib/logrotate/status` by
  default, the same as logrotate's). With `-s /dev/null` no state is read
  or written.
* `-l FILE` writes the verbose output to a file, `-l syslog` to syslog.
* `--skip-state-lock` does not lock the state file and
  `--wait-for-state-lock` waits for another run to finish instead of
  exiting with status 3.

`logrotate-rs -?` lists every option and `man logrotate-rs` describes them.

## Configuration

The files are logrotate's; see logrotate(8). A short example:

```
# global options apply to the blocks after them
weekly
rotate 4
create
include /etc/logrotate.d

/var/log/myapp/*.log {
    daily
    rotate 14
    missingok
    notifempty
    compress
    delaycompress
    create 0640 myapp adm
    sharedscripts
    postrotate
        systemctl kill -s HUP myapp.service
    endscript
}
```

Every directive in logrotate 3.22's man page is read. `mail`, `mailfirst`
and `maillast` are accepted with a warning and no mail is sent; old logs are
removed instead. Unknown directives are warned about and skipped, and a bad
value (such as `rotate many`) drops its block with an error, as logrotate
does.

When run as root, config files writable by group or others are refused,
and logs in directories writable by group or others need `su`, the same
checks logrotate makes.

## Compared with logrotate

logrotate-rs was written from logrotate's man page and its observed
behavior. `scripts/compare.sh` (`make compare`) builds the same tree of log
files twice in a temporary directory, runs logrotate on one copy and
logrotate-rs on the other with the same config and a private state file,
and diffs the file names, types and modes, the file contents (decompressed),
the state files, what the scripts printed and the exit status. It never
touches `/var/log` or `/etc` and refuses to run as root.

Last run, against logrotate 3.22.0:

```
logrotate:  logrotate 3.22.0
cases:      101
identical:  100 / 101 (99.0%)
known:      crlf
```

The cases cover every directive family: numbered and dated rotation,
`compress` and `delaycompress` over several runs, `copytruncate`, `copy`,
`renamecopy`, `create` modes, `olddir` and `createolddir`, `maxage` and
`minage`, size and time criteria with seeded state files, scripts per log
and with `sharedscripts` (including failing ones), `missingok`, includes
and taboo lists, duplicates, symlinks and hard links, corrupt state files,
`-d` and more. `cargo test --test compare -- --ignored` runs the same
script.

Differences:

* Config files with CRLF line endings are read; logrotate rejects those
  lines. This is the one known difference above.
* Messages say `logrotate-rs` where logrotate's say `logrotate`. The `-v`
  and `-d` output follows logrotate's wording and order, without its
  "Allocating hash table" line.
* No mail. `mail` and `-m` are accepted with a warning and old logs are
  removed instead of mailed.
* ACLs and SELinux contexts are not copied to new log files.
* With `-l`, scripts do not get the log file as file descriptor 3.
* The state file keeps its existing order and appends new logs; logrotate
  writes it in hash table order. Both read either.
* When gzip is not installed, the built-in encoder compresses with the
  same `-1` to `-9` level; logrotate would fail.

## Documentation

`logrotate-rs -?`, `man logrotate-rs` (installed by the packages) and
logrotate(8) for the config format. The docs site at
https://rangertaha.github.io/logrotate-rs/ goes live once Pages publishes
from a version tag. The library API is documented on
[docs.rs](https://docs.rs/logrotate-rs). See also
[CONTRIBUTING.md](CONTRIBUTING.md) and the [CHANGELOG](CHANGELOG.md).

## TODO

* Mailing old logs (`mail`, `mailfirst`, `maillast`, `-m`)
* Copying ACLs and SELinux contexts to new logs
* File descriptor 3 for scripts when `-l` is given
* `uncompresscmd` (only used by logrotate for mail)
* macOS and BSD builds and tests

## License

MIT, see [LICENSE](LICENSE).
