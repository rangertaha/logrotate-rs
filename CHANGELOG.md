# Changelog

All notable changes to this project are kept here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and this project uses
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.0] - 2026-12-15

### Added

- logrotate's configuration format: global options, log file blocks with
  several patterns, globs, `~/` paths, shell-style quoting, comments,
  scripts ended by endscript, and include of files and directories with
  tabooext and taboopat.
- Every directive in logrotate 3.22's man page: hourly, daily, weekly
  [weekday], monthly, yearly, size, minsize, maxsize, minage, maxage,
  rotate (including -1), start, olddir, createolddir, su, missingok,
  ifempty/notifempty, allowhardlink, ignoreduplicates, create, copy,
  copytruncate, renamecopy, shred, shredcycles, compress, delaycompress,
  compresscmd, uncompresscmd, compressext, compressoptions, dateext,
  dateformat, dateyesterday, datehourago, extension, addextension,
  sharedscripts and the no- forms.
- prerotate, postrotate, firstaction, lastaction and preremove scripts, run
  with /bin/sh and logrotate's arguments, per log or once with
  sharedscripts, with logrotate's handling of failing scripts.
- Compression by running gzip or compresscmd on stdin and stdout, and a
  built-in gzip encoder when gzip is not installed.
- The state file in logrotate's format (version 1 and 2), locked with
  flock, written through a temporary file, with -s /dev/null to skip it.
- logrotate's command line: -d, -f, -v, -s, -l (a file or syslog), -m,
  --skip-state-lock, --wait-for-state-lock, --version, --usage, -? and
  config files or directories; exit status 0, 1 on errors, 2 for a bad
  command line and 3 when the state file is locked.
- The mail directives and -m are accepted with a warning; nothing is
  mailed.
- Unit tests with an injectable clock, parser tests on fixture configs,
  engine and e2e tests on temporary trees, and a comparison with logrotate
  (scripts/compare.sh and tests/compare.rs).
- .deb, .rpm and tarballs for x86_64 and aarch64, all with a static musl
  binary, a man page, bash, zsh and fish completions and an example
  systemd service and timer. No cron job or timer is installed.

[Unreleased]: https://github.com/rangertaha/logrotate-rs/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/rangertaha/logrotate-rs/releases/tag/v0.1.0
