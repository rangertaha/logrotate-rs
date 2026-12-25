# Contributing

Thanks for taking a look. Bug reports and small focused pull requests are welcome.

## Build and test

```bash
make build        # cargo build --release
make test         # unit, fixture, engine and e2e tests
make e2e          # end-to-end tests against the built binary
make compare      # black-box diff against the system logrotate
make check        # everything CI runs
```

The tests work in temporary directories with private state files. They
never touch `/var/log`, `/etc` or `/var/lib/logrotate`, and they need no
root. The comparison with logrotate is opt-in:

```bash
cargo test --release --test compare -- --ignored
scripts/compare.sh -v              # every difference, with diffs
scripts/compare.sh dateext olddir  # only some cases
```

To try a config by hand, use `-d` and a state file of your own:

```bash
cargo run -- -d -s /tmp/status /etc/logrotate.conf
```

## Code style

Run these before opening a pull request:

```bash
cargo fmt
cargo clippy --all-targets -- -D warnings
```

Keep pull requests small and focused on one change. Update CHANGELOG.md when the
change is user-facing. A change in behavior should come with a case in
`scripts/compare.sh` showing that logrotate does the same.

## Clean-room rule

logrotate-rs is written from logrotate's man page and its observed behavior.
Do not copy or translate code from logrotate. The comparison script runs both
programs on the same files and diffs the results; it never reads logrotate's
source.

## Releases

1. Bump `version` in `Cargo.toml` and add a section to `CHANGELOG.md`.
2. Commit.
3. Tag `vX.Y.Z` (matching the Cargo.toml version) and push the tag.
4. Start the release: `gh workflow run release.yml --ref vX.Y.Z`

The release workflow builds the `.deb`, `.rpm` and a
static tarball and attaches them to a GitHub Release.

## Code of conduct

This project follows the [Code of Conduct](CODE_OF_CONDUCT.md).
