#!/usr/bin/env bash
# Black-box comparison with logrotate. Each case builds the same tree of log
# files twice under a temporary directory, runs logrotate on one copy and
# logrotate-rs on the other with the same config and a private state file,
# then diffs the resulting file listings (names, types, modes), the file
# contents (decompressed), the state files, what the scripts printed and
# the exit status. Nothing outside the temporary directory is touched.
#
#   scripts/compare.sh            summary and the cases that differ
#   scripts/compare.sh -v         also the diff of every differing case
#   scripts/compare.sh NAME...    only the named cases
set -u

RS="${RS_BIN:-./target/release/logrotate-rs}"
ORIG="${ORIG_BIN:-$(command -v logrotate || echo /usr/sbin/logrotate)}"
VERBOSE=0
if [ "${1:-}" = "-v" ]; then
    VERBOSE=1
    shift
fi
ONLY=("$@")

if [ "$(id -u)" = 0 ]; then
    echo "refusing to run as root"
    exit 1
fi
if [ ! -x "$ORIG" ]; then
    echo "logrotate not found, skipping comparison"
    exit 0
fi
if [ ! -x "$RS" ]; then
    echo "build the release binary first: cargo build --release"
    exit 1
fi

work="$(mktemp -d)"
trap '[ -n "${KEEP:-}" ] || rm -rf "$work"' EXIT
umask 022

# Helpers for the cases. $D is the case's directory, $C its config file and
# $S its state file.
put() { mkdir -p "$(dirname "$D/$1")"; printf '%s\n' "${2:-line}" >"$D/$1"; }
old() { touch -d "$2 days ago" "$D/$1"; }
seed() { printf '"%s" %s\n' "$D/$1" "$2" >>"$S"; }
seed_header() { echo "logrotate state -- version 2" >"$S"; }
today() { date +%Y-%-m-%-d; }
days_ago() { date -d "$1 days ago" +%Y-%-m-%-d; }
hours_ago() { date -d "$1 hours ago" +%Y-%-m-%-d-%-H:0:0; }
stamp() { date -d "$1 days ago" +%Y%m%d; }

# Cases: name, number of runs, extra arguments, then the function that
# sets up $D, $C and $S. Between runs every log listed in $D/../NAME.logs
# gets a new line, as if the program writing it went on.
CASES=()
add() { CASES+=("$1|$2|$3"); }

add numbered 4 -f
case_numbered() {
    put a.log; put b.log
    cat >"$C" <<EOF
$D/*.log {
    rotate 3
}
EOF
}

add compress 3 -f
case_compress() {
    put app.log "some text"
    cat >"$C" <<EOF
$D/app.log {
    rotate 2
    compress
}
EOF
}

add delaycompress 4 -f
case_delaycompress() {
    put app.log
    cat >"$C" <<EOF
$D/app.log {
    rotate 2
    compress
    delaycompress
}
EOF
}

add dateext 2 -f
case_dateext() {
    put app.log
    put "app.log-$(stamp 3)" old3; put "app.log-$(stamp 2)" old2; put "app.log-$(stamp 1)" old1
    cat >"$C" <<EOF
$D/app.log {
    rotate 2
    dateext
}
EOF
}

add dateext_compress 1 -f
case_dateext_compress() {
    put app.log
    put "app.log-$(stamp 5).gz" x; put "app.log-$(stamp 4).gz" x; put "app.log-$(stamp 3)" plain
    cat >"$C" <<EOF
$D/app.log {
    rotate 2
    dateext
    compress
}
EOF
}

add dateext_delay 1 -f
case_dateext_delay() {
    put app.log
    put "app.log-$(stamp 2).gz" x; put "app.log-$(stamp 1)" plain
    cat >"$C" <<EOF
$D/app.log {
    rotate 5
    dateext
    compress
    delaycompress
}
EOF
}

add dateformat 1 -f
case_dateformat() {
    put app.log
    cat >"$C" <<EOF
$D/app.log {
    rotate 2
    dateext
    dateformat .%Y-%m-%d
    dateyesterday
}
EOF
}

add copytruncate 2 -f
case_copytruncate() {
    put app.log "keep me"
    cat >"$C" <<EOF
$D/app.log {
    rotate 2
    copytruncate
}
EOF
}

add copy 2 -f
case_copy() {
    put app.log "copied"
    cat >"$C" <<EOF
$D/app.log {
    rotate 2
    copy
}
EOF
}

add create_modes 1 -f
case_create_modes() {
    put a.log; put b.log; put c.log; chmod 0644 "$D/c.log"
    cat >"$C" <<EOF
$D/a.log {
    create 0600
}
$D/b.log {
    create
}
$D/c.log {
    create 0640 $(id -un) $(id -gn)
}
EOF
}

add nocreate 2 -f
case_nocreate() {
    put app.log
    cat >"$C" <<EOF
create
$D/app.log {
    nocreate
    rotate 1
}
EOF
}

add olddir 3 -f
case_olddir() {
    put app.log; mkdir -p "$D/old"
    cat >"$C" <<EOF
$D/app.log {
    rotate 2
    olddir old
    compress
}
EOF
}

add olddir_abs 1 -f
case_olddir_abs() {
    put logs/app.log; mkdir -p "$D/archive"
    cat >"$C" <<EOF
$D/logs/app.log {
    rotate 2
    olddir $D/archive
}
EOF
}

add createolddir 1 -f
case_createolddir() {
    put app.log
    cat >"$C" <<EOF
$D/app.log {
    rotate 2
    olddir hist
    createolddir 0700
}
EOF
}

add olddir_missing 1 -f
case_olddir_missing() {
    put app.log
    cat >"$C" <<EOF
$D/app.log {
    olddir nope
}
EOF
}

add maxage 1 -f
case_maxage() {
    put app.log; put app.log.1 a; put app.log.2 b; put app.log.3 c
    old app.log.2 10; old app.log.3 20
    cat >"$C" <<EOF
$D/app.log {
    rotate 5
    maxage 7
}
EOF
}

add maxage_dateext 1 -f
case_maxage_dateext() {
    put app.log
    put "app.log-$(stamp 20)" a; old "app.log-$(stamp 20)" 20
    put "app.log-$(stamp 2)" b; old "app.log-$(stamp 2)" 2
    cat >"$C" <<EOF
$D/app.log {
    rotate 5
    dateext
    maxage 7
}
EOF
}

add shared 2 -f
case_shared() {
    put a.log; put b.log
    cat >"$C" <<EOF
$D/a.log "$D/b.log" {
    rotate 2
    compress
    delaycompress
    sharedscripts
    firstaction
        echo "first [\$1] [\$2]"
    endscript
    prerotate
        echo "pre [\$1] [\$2]"
    endscript
    postrotate
        echo "post [\$1] [\$2]"
    endscript
    lastaction
        echo "last [\$1] [\$2]"
    endscript
    preremove
        echo "preremove [\$1]"
    endscript
}
EOF
}

add scripts 3 -f
case_scripts() {
    put a.log; put b.log
    cat >"$C" <<EOF
$D/*.log {
    rotate 1
    compress
    firstaction
        echo "first [\$1]"
    endscript
    prerotate
        echo "pre [\$1] [\$2]"
    endscript
    postrotate
        echo "post [\$1] [\$2]"
    endscript
    lastaction
        echo "last [\$1]"
    endscript
    preremove
        echo "preremove [\$1]"
    endscript
}
EOF
}

add prerotate_fails 1 -f
case_prerotate_fails() {
    put a.log; put b.log
    cat >"$C" <<EOF
$D/a.log {
    prerotate
        exit 1
    endscript
}
$D/b.log {
    rotate 1
}
EOF
}

add firstaction_fails 1 -f
case_firstaction_fails() {
    put a.log
    cat >"$C" <<EOF
$D/a.log {
    rotate 1
    firstaction
        false
    endscript
}
EOF
}

add missingok 1 -f
case_missingok() {
    put here.log
    cat >"$C" <<EOF
$D/gone.log $D/here.log {
    missingok
    rotate 1
}
EOF
}

add nomissingok 1 -f
case_nomissingok() {
    put here.log
    cat >"$C" <<EOF
$D/gone.log $D/here.log {
    rotate 1
}
EOF
}

add glob_nomatch 1 ""
case_glob_nomatch() {
    cat >"$C" <<EOF
$D/sub/*.log {
    missingok
}
$D/none/*.log {
}
EOF
}

add notifempty 1 -f
case_notifempty() {
    : >"$D/empty.log"; put full.log
    cat >"$C" <<EOF
$D/*.log {
    notifempty
    rotate 1
}
EOF
}

add ifempty 1 -f
case_ifempty() {
    : >"$D/empty.log"
    cat >"$C" <<EOF
notifempty
$D/empty.log {
    ifempty
    rotate 1
}
EOF
}

add size 1 ""
case_size() {
    head -c 100 /dev/zero >"$D/eq.log"; head -c 99 /dev/zero >"$D/small.log"; head -c 2048 /dev/zero >"$D/big.log"
    cat >"$C" <<EOF
$D/eq.log $D/small.log {
    size 100
    rotate 1
}
$D/big.log {
    size 1k
    rotate 1
}
EOF
}

add default_size 1 ""
case_default_size() {
    head -c 1048576 /dev/zero >"$D/big.log"; put small.log
    cat >"$C" <<EOF
$D/*.log {
    rotate 1
}
EOF
}

add daily 1 ""
case_daily() {
    put due.log; put done.log; put new.log
    seed_header
    seed due.log "$(days_ago 1)-23:0:0"
    seed done.log "$(today)-0:0:0"
    cat >"$C" <<EOF
$D/*.log {
    daily
    rotate 2
}
EOF
}

add weekly 1 ""
case_weekly() {
    put due.log; put done.log
    seed_header
    seed due.log "$(days_ago 8)-0:0:0"
    seed done.log "$(today)-0:0:0"
    cat >"$C" <<EOF
$D/*.log {
    weekly
    rotate 2
}
EOF
}

add weekly_day 1 ""
case_weekly_day() {
    put a.log; put b.log; put c.log
    seed_header
    seed a.log "$(days_ago 1)-0:0:0"
    seed b.log "$(days_ago 3)-0:0:0"
    seed c.log "$(days_ago 6)-0:0:0"
    cat >"$C" <<EOF
$D/*.log {
    weekly $(date +%w)
    rotate 2
}
EOF
}

add monthly 1 ""
case_monthly() {
    put due.log; put done.log
    seed_header
    seed due.log "$(days_ago 40)-0:0:0"
    seed done.log "$(today)-0:0:0"
    cat >"$C" <<EOF
$D/*.log {
    monthly
    rotate 2
}
EOF
}

add yearly 1 ""
case_yearly() {
    put due.log; put done.log
    seed_header
    seed due.log "$(days_ago 400)-0:0:0"
    seed done.log "$(today)-0:0:0"
    cat >"$C" <<EOF
$D/*.log {
    yearly
    rotate 2
}
EOF
}

add hourly 1 ""
case_hourly() {
    put due.log; put new.log
    seed_header
    seed due.log "$(hours_ago 2)"
    cat >"$C" <<EOF
$D/*.log {
    hourly
    rotate 2
}
EOF
}

add minsize 1 ""
case_minsize() {
    put small.log; head -c 5000 /dev/zero >"$D/big.log"
    seed_header
    seed small.log "$(days_ago 2)-0:0:0"
    seed big.log "$(days_ago 2)-0:0:0"
    cat >"$C" <<EOF
$D/*.log {
    daily
    minsize 4k
    rotate 1
}
EOF
}

add maxsize 1 ""
case_maxsize() {
    put small.log; head -c 5000 /dev/zero >"$D/big.log"
    seed_header
    seed small.log "$(today)-0:0:0"
    seed big.log "$(today)-0:0:0"
    cat >"$C" <<EOF
$D/*.log {
    weekly
    maxsize 4k
    rotate 1
}
EOF
}

add rotate0 1 -f
case_rotate0() {
    put a.log; put b.log
    cat >"$C" <<EOF
$D/a.log {
    rotate 0
}
$D/b.log {
    rotate 0
    compress
    create
}
EOF
}

add rotate_unlimited 1 -f
case_rotate_unlimited() {
    put app.log; put app.log.1 a; put app.log.2 b; put app.log.3 c
    cat >"$C" <<EOF
$D/app.log {
    rotate -1
}
EOF
}

add start0 2 -f
case_start0() {
    put app.log
    cat >"$C" <<EOF
$D/app.log {
    rotate 2
    start 0
}
EOF
}

add extension 2 -f
case_extension() {
    put app.log; put other.txt
    cat >"$C" <<EOF
$D/app.log $D/other.txt {
    rotate 2
    extension .log
    compress
}
EOF
}

add bzip2 2 -f
case_bzip2() {
    put app.log "bz data"
    cat >"$C" <<EOF
$D/app.log {
    rotate 2
    compress
    compresscmd bzip2
}
EOF
}

add xz_options 1 -f
case_xz_options() {
    put app.log "xz data"
    cat >"$C" <<EOF
$D/app.log {
    rotate 2
    compress
    compresscmd xz
    compressoptions -1
    compressext .xz
}
EOF
}

add include_dir 1 -f
case_include_dir() {
    put a.log; put b.log; put c.log
    mkdir -p "$D.d"
    printf '%s {\n rotate 1\n}\n' "$D/a.log" >"$D.d/a"
    printf '%s {\n rotate 1\n}\n' "$D/b.log" >"$D.d/b.dpkg-old"
    printf '%s {\n rotate 1\n}\n' "$D/c.log" >"$D.d/c.bak"
    cat >"$C" <<EOF
compress
include $D.d
EOF
}

add tabooext 1 -f
case_tabooext() {
    put a.log; put b.log
    mkdir -p "$D.d"
    printf '%s {\n rotate 1\n}\n' "$D/a.log" >"$D.d/a.conf"
    printf '%s {\n rotate 1\n}\n' "$D/b.log" >"$D.d/b.bak"
    cat >"$C" <<EOF
tabooext .conf
include $D.d
EOF
}

add include_file 1 -f
case_include_file() {
    put a.log; put b.log
    printf 'rotate 3\ncompress\n' >"$D.inc"
    cat >"$C" <<EOF
include $D.inc
$D/a.log {
}
$D/b.log {
    nocompress
}
EOF
}

add spaces 2 -f
case_spaces() {
    put "with space.log"; put plain.log
    cat >"$C" <<EOF
"$D/with space.log" '$D/plain.log' {
    rotate 2
    postrotate
        echo "post [\$1]"
    endscript
}
EOF
}

add duplicate 1 -f
case_duplicate() {
    put a.log
    cat >"$C" <<EOF
$D/a.log {
    rotate 1
}
$D/*.log {
    rotate 2
}
EOF
}

add ignoreduplicates 1 -f
case_ignoreduplicates() {
    put a.log; put b.log
    cat >"$C" <<EOF
$D/a.log {
    ignoreduplicates
    rotate 1
}
$D/*.log {
    rotate 2
}
EOF
}

add ignoreduplicates_late 1 -f
case_ignoreduplicates_late() {
    put a.log; put b.log
    cat >"$C" <<EOF
$D/a.log {
    rotate 1
}
ignoreduplicates
$D/*.log {
    rotate 2
}
EOF
}

add state_bad_line 1 -f
case_state_bad_line() {
    put a.log
    seed_header
    echo '"/x" garbage' >>"$S"
    seed b.log "$(days_ago 3)-1:0:0"
    cat >"$C" <<EOF
$D/a.log {
    rotate 1
}
EOF
}

add unknown_option 1 -f
case_unknown_option() {
    put a.log
    cat >"$C" <<EOF
frobnicate yes
$D/a.log {
    rotate 1
    whatever
}
EOF
}

add bad_value 1 -f
case_bad_value() {
    put a.log; put b.log
    cat >"$C" <<EOF
$D/a.log {
    rotate many
}
$D/b.log {
    rotate 1
}
EOF
}

add symlink 1 -f
case_symlink() {
    put real.log; ln -s real.log "$D/link.log"
    cat >"$C" <<EOF
$D/link.log {
    rotate 1
}
EOF
}

add hardlink 1 -f
case_hardlink() {
    put a.log; ln "$D/a.log" "$D/b.log"; put c.log; ln "$D/c.log" "$D/d.log"
    cat >"$C" <<EOF
$D/a.log {
    rotate 1
}
$D/c.log {
    rotate 1
    allowhardlink
}
EOF
}

add renamecopy 1 -f
case_renamecopy() {
    put app.log
    cat >"$C" <<EOF
$D/app.log {
    rotate 1
    renamecopy
    create
    postrotate
        ls "\$(dirname "\$1")" | sort
    endscript
}
EOF
}

add shred 2 -f
case_shred() {
    put app.log secret
    cat >"$C" <<EOF
$D/app.log {
    rotate 1
    shred
    shredcycles 1
}
EOF
}

add su_self 1 -f
case_su_self() {
    put app.log
    cat >"$C" <<EOF
$D/app.log {
    su $(id -un) $(id -gn)
    rotate 1
}
EOF
}

add keep_state 1 -f
case_keep_state() {
    put a.log
    seed_header
    printf '"%s" %s\n' "/var/log/elsewhere.log" "$(days_ago 3)-1:2:3" >>"$S"
    cat >"$C" <<EOF
$D/a.log {
    rotate 1
}
EOF
}

add debug 1 "-d -f"
case_debug() {
    put a.log; put b.log
    cat >"$C" <<EOF
$D/*.log {
    rotate 2
    compress
    create
    postrotate
        echo should not run
    endscript
}
EOF
}

add brace_styles 1 -f
case_brace_styles() {
    put a.log; put b.log; put c.log
    cat >"$C" <<EOF
# a comment
$D/a.log
{
    rotate 1
}
$D/b.log { rotate 2
     }
$D/c.log {}
EOF
}

add global_override 1 -f
case_global_override() {
    put a.log; put b.log
    cat >"$C" <<EOF
compress
rotate 4
$D/a.log {
}
$D/b.log {
    nocompress
    rotate 1
}
EOF
}

add two_configs 1 -f
case_two_configs() {
    put a.log; put b.log
    printf 'compress\n%s {\n rotate 1\n}\n' "$D/a.log" >"$D.first"
    cat >"$C" <<EOF
$D/b.log {
    rotate 1
}
EOF
    EXTRA_CONF="$D.first"
}

add equals 1 -f
case_equals() {
    put a.log
    cat >"$C" <<EOF
$D/a.log {
    rotate = 2
    size=1
}
EOF
}

add hourly_dateext 1 -f
case_hourly_dateext() {
    put app.log
    cat >"$C" <<EOF
$D/app.log {
    hourly
    dateext
    rotate 3
}
EOF
}

add olddir_dateext 2 -f
case_olddir_dateext() {
    put app.log; mkdir -p "$D/old"
    put "old/app.log-$(stamp 9).gz" x; put "old/app.log-$(stamp 8).gz" y
    cat >"$C" <<EOF
$D/app.log {
    olddir old
    dateext
    compress
    rotate 2
}
EOF
}

add copytruncate_delay 3 -f
case_copytruncate_delay() {
    put app.log
    cat >"$C" <<EOF
$D/app.log {
    copytruncate
    compress
    delaycompress
    rotate 2
}
EOF
}

add maxage_compress 1 -f
case_maxage_compress() {
    put app.log; put app.log.1.gz a; put app.log.2.gz b; old app.log.2.gz 30
    cat >"$C" <<EOF
$D/app.log {
    rotate 4
    compress
    maxage 10
}
EOF
}

add postrotate_fails 1 -f
case_postrotate_fails() {
    put a.log; put b.log
    cat >"$C" <<EOF
$D/*.log {
    rotate 1
    compress
    postrotate
        [ "\$1" != "$D/a.log" ]
    endscript
}
EOF
}

add shared_postrotate_fails 1 -f
case_shared_postrotate_fails() {
    put a.log; put b.log
    cat >"$C" <<EOF
$D/*.log {
    rotate 1
    compress
    sharedscripts
    postrotate
        exit 3
    endscript
    lastaction
        echo last
    endscript
}
EOF
}

add shared_missing 1 -f
case_shared_missing() {
    put a.log
    cat >"$C" <<EOF
$D/a.log $D/gone.log {
    rotate 1
    sharedscripts
    postrotate
        echo "post [\$1]"
    endscript
}
EOF
}

add lastaction_fails 1 -f
case_lastaction_fails() {
    put a.log
    cat >"$C" <<EOF
$D/a.log {
    rotate 1
    lastaction
        exit 1
    endscript
}
EOF
}

add preremove_fails 1 -f
case_preremove_fails() {
    put a.log; put a.log.1 old
    cat >"$C" <<EOF
$D/a.log {
    rotate 1
    preremove
        exit 1
    endscript
}
EOF
}

add compress_fails 1 -f
case_compress_fails() {
    put a.log
    cat >"$C" <<EOF
$D/a.log {
    rotate 1
    compress
    compresscmd false
}
EOF
}

add compress_stderr 1 -f
case_compress_stderr() {
    put a.log
    printf '#!/bin/sh\necho noisy >&2\nexec cat\n' >"$D.comp"
    chmod +x "$D.comp"
    cat >"$C" <<EOF
$D/a.log {
    rotate 1
    compress
    compresscmd $D.comp
}
EOF
}

add gaps 1 -f
case_gaps() {
    put a.log; put a.log.2 two; put a.log.4 four
    cat >"$C" <<EOF
$D/a.log {
    rotate 3
}
EOF
}

add dateext_extension 1 -f
case_dateext_extension() {
    put app.log
    cat >"$C" <<EOF
$D/app.log {
    dateext
    extension .log
    compress
    rotate 2
}
EOF
}

add start_delay 3 -f
case_start_delay() {
    put app.log
    cat >"$C" <<EOF
$D/app.log {
    start 5
    rotate 2
    compress
    delaycompress
}
EOF
}

add renamecopy_olddir 1 -f
case_renamecopy_olddir() {
    put app.log; mkdir -p "$D/old"
    cat >"$C" <<EOF
$D/app.log {
    renamecopy
    olddir old
    rotate 1
}
EOF
}

add config_dir 1 -f
case_config_dir() {
    put a.log; put b.log
    mkdir -p "$D.d"
    printf '%s {\n rotate 1\n}\n' "$D/a.log" >"$D.d/1"
    printf '%s {\n rotate 2\n compress\n}\n' "$D/b.log" >"$D.d/2"
    C="$D.d"
}

add bad_state 1 -f
case_bad_state() {
    put a.log
    echo "not a state file" >"$S"
    cat >"$C" <<EOF
$D/a.log {
    rotate 1
}
EOF
}

add missing_endscript 1 -f
case_missing_endscript() {
    put a.log; put b.log
    cat >"$C" <<EOF
$D/b.log {
    rotate 1
}
$D/a.log {
    rotate 1
    postrotate
        echo hi
}
EOF
}

add addextension 2 -f
case_addextension() {
    put app.log; put app
    cat >"$C" <<EOF
$D/app.log $D/app {
    addextension .log
    rotate 2
}
EOF
}

add debug_dateext 1 "-d -f"
case_debug_dateext() {
    put a.log; put "a.log-$(stamp 3)" x; put "a.log-$(stamp 2)" y
    cat >"$C" <<EOF
$D/a.log {
    dateext
    rotate 1
}
EOF
}

add state_devnull 1 -f
case_state_devnull() {
    put a.log
    cat >"$C" <<EOF
$D/a.log {
    rotate 1
}
EOF
    S=/dev/null
}

add maxage_unlimited_dateext 1 -f
case_maxage_unlimited_dateext() {
    put app.log
    for n in 40 30 3 2; do put "app.log-$(stamp $n)" "d$n"; old "app.log-$(stamp $n)" "$n"; done
    cat >"$C" <<EOF
$D/app.log {
    rotate -1
    dateext
    maxage 10
}
EOF
}

add copytruncate_olddir 2 -f
case_copytruncate_olddir() {
    put app.log "x"; mkdir -p "$D/old"
    cat >"$C" <<EOF
$D/app.log {
    copytruncate
    olddir old
    compress
    rotate 2
}
EOF
}

add create_from_original 1 -f
case_create_from_original() {
    put a.log; chmod 0600 "$D/a.log"; put b.log; chmod 0640 "$D/b.log"
    cat >"$C" <<EOF
$D/a.log $D/b.log {
    create
    compress
    rotate 1
}
EOF
}

add delay_without_compress 2 -f
case_delay_without_compress() {
    put app.log
    cat >"$C" <<EOF
$D/app.log {
    delaycompress
    rotate 2
}
EOF
}

add delay_existing 1 -f
case_delay_existing() {
    put app.log; put app.log.1 one; put app.log.2.gz two
    cat >"$C" <<EOF
$D/app.log {
    rotate 2
    compress
    delaycompress
}
EOF
}

add copy_create 1 -f
case_copy_create() {
    put app.log
    cat >"$C" <<EOF
$D/app.log {
    copy
    create 0600
    rotate 1
}
EOF
}

add mail 1 -f
case_mail() {
    put app.log; put app.log.1 old
    cat >"$C" <<EOF
$D/app.log {
    rotate 1
    nomail
}
EOF
}

add crlf 1 -f
case_crlf() {
    put app.log
    printf '%s {\r\n    rotate 2\r\n    compress\r\n}\r\n' "$D/app.log" >"$C"
}

add dir_as_log 1 -f
case_dir_as_log() {
    mkdir -p "$D/dir.log"; put a.log
    cat >"$C" <<EOF
$D/dir.log $D/a.log {
    rotate 1
}
EOF
}

add missing_dir 1 -f
case_missing_dir() {
    put a.log
    cat >"$C" <<EOF
$D/nodir/x.log {
    missingok
}
$D/a.log {
    rotate 1
}
EOF
}

add tabooext_add 1 -f
case_tabooext_add() {
    put a.log; put b.log
    mkdir -p "$D.d"
    printf '%s {\n rotate 1\n}\n' "$D/a.log" >"$D.d/a.skip"
    printf '%s {\n rotate 1\n}\n' "$D/b.log" >"$D.d/b"
    cat >"$C" <<EOF
tabooext + .skip
include $D.d
EOF
}

add taboopat 1 -f
case_taboopat() {
    put a.log; put b.log
    mkdir -p "$D.d"
    printf '%s {\n rotate 1\n}\n' "$D/a.log" >"$D.d/skip-a"
    printf '%s {\n rotate 1\n}\n' "$D/b.log" >"$D.d/b"
    cat >"$C" <<EOF
taboopat + skip-*
include $D.d
EOF
}

add minage 1 ""
case_minage() {
    put young.log; put aged.log; old aged.log 5
    seed_header
    seed young.log "$(days_ago 3)-0:0:0"
    seed aged.log "$(days_ago 3)-0:0:0"
    cat >"$C" <<EOF
$D/*.log {
    daily
    minage 2
    rotate 1
}
EOF
}

add size_then_daily 1 ""
case_size_then_daily() {
    head -c 300 /dev/zero >"$D/a.log"
    seed_header
    seed a.log "$(today)-0:0:0"
    cat >"$C" <<EOF
$D/a.log {
    size 100
    daily
    rotate 1
}
EOF
}

add weekly7 1 ""
case_weekly7() {
    put a.log; put b.log
    seed_header
    seed a.log "$(days_ago 6)-0:0:0"
    seed b.log "$(days_ago 7)-0:0:0"
    cat >"$C" <<EOF
$D/*.log {
    weekly 7
    rotate 1
}
EOF
}

add shared_args 1 -f
case_shared_args() {
    put a.log; put b.log
    cat >"$C" <<EOF
$D/a.log
$D/b.log {
    sharedscripts
    rotate 1
    prerotate
        echo "pre [\$1] [\$2] \$#"
    endscript
    postrotate
        echo "post [\$1] [\$2] \$#"
    endscript
}
EOF
}

add rotate_large_compress 4 -f
case_rotate_large_compress() {
    head -c 50000 /dev/urandom | base64 >"$D/app.log"
    cat >"$C" <<EOF
$D/app.log {
    rotate 3
    compress
    compressoptions -9
}
EOF
}

# Run one tool on one case; leaves NAME.tree, NAME.out and NAME.rc.
run_tool() {
    local bin="$1" base="$2" name="$3" runs="$4" args="$5"
    D="$base/$name"
    C="$D.conf"
    S="$D.state"
    EXTRA_CONF=""
    mkdir -p "$D"
    pushd "$D" >/dev/null || return
    "case_$name"
    popd >/dev/null || return
    find "$D" -maxdepth 1 -type f -name '*.log' -printf '%f\n' | sort >"$D.logs"
    : >"$D.out"
    : >"$D.rc"
    local i
    for ((i = 1; i <= runs; i++)); do
        if [ "$i" -gt 1 ]; then
            while read -r f; do echo "run $i" >>"$D/$f"; done <"$D.logs"
        fi
        # shellcheck disable=SC2086
        (cd "$D" && "$bin" -s "$S" $args $EXTRA_CONF "$C") >>"$D.out" 2>"$D.err$i"
        echo "run $i rc=$?" >>"$D.rc"
    done
}

# What a tree looks like: names, types, modes and decompressed contents.
snapshot() {
    local D="$1"
    (
        cd "$D" || exit
        find . -mindepth 1 -printf '%P %y %m\n' | LC_ALL=C sort
        find . -type f -printf '%P\n' | LC_ALL=C sort | while read -r f; do
            case "$f" in
            *.gz) sum=$(gzip -dc "$f" 2>/dev/null | md5sum) ;;
            *.bz2) sum=$(bzip2 -dc "$f" 2>/dev/null | md5sum) ;;
            *.xz) sum=$(xz -dc "$f" 2>/dev/null | md5sum) ;;
            *) sum=$(md5sum <"$f") ;;
            esac
            echo "$f ${sum%% *}"
        done
    )
    echo "--- state"
    if [ -f "$D.state" ]; then
        # Times written now differ by seconds between the runs; keep the
        # date and whether the time was truncated to the hour.
        sed -E "s|$D|@D@|g; s/-([0-9]+):([0-9]+):([0-9]+)\$/-T\1:\2:\3/" "$D.state" |
            awk '{ if ($NF ~ /-T[0-9]+:0:0$/) { sub(/-T/, "-", $NF) } else { sub(/-T.*/, "-now", $NF) } print }' |
            LC_ALL=C sort
    fi
    echo "--- output"
    sed "s|$D|@D@|g" "$D.out"
    echo "--- status"
    cat "$D.rc"
}

# Cases where logrotate-rs is known to differ, on purpose (see the README).
# They are reported but do not fail the comparison.
KNOWN=" crlf "

total=0
same=0
diffs=()
known=()
for c in "${CASES[@]}"; do
    IFS='|' read -r name runs args <<<"$c"
    if [ "${#ONLY[@]}" -gt 0 ] && [[ ! " ${ONLY[*]} " == *" $name "* ]]; then
        continue
    fi
    total=$((total + 1))
    run_tool "$ORIG" "$work/a" "$name" "$runs" "$args"
    run_tool "$RS" "$work/b" "$name" "$runs" "$args"
    snapshot "$work/a/$name" >"$work/$name.a"
    snapshot "$work/b/$name" >"$work/$name.b"
    if diff -q "$work/$name.a" "$work/$name.b" >/dev/null; then
        same=$((same + 1))
    elif [[ "$KNOWN" == *" $name "* ]]; then
        known+=("$name")
    else
        diffs+=("$name")
    fi
done

pct() { awk -v a="$1" -v b="$2" 'BEGIN { printf "%.1f", b ? 100 * a / b : 0 }'; }
echo "logrotate:  $("$ORIG" --version 2>&1 | head -1)"
echo "cases:      $total"
echo "identical:  $same / $total ($(pct "$same" "$total")%)"
if [ "${#known[@]}" -gt 0 ]; then
    echo "known:      ${known[*]}"
fi
if [ "$VERBOSE" = 1 ]; then
    for name in "${known[@]}"; do
        echo
        echo "=== $name, known difference (< logrotate, > logrotate-rs)"
        diff "$work/$name.a" "$work/$name.b"
    done
fi
if [ "${#diffs[@]}" -gt 0 ]; then
    echo "different:  ${diffs[*]}"
    if [ "$VERBOSE" = 1 ]; then
        for name in "${diffs[@]}"; do
            echo
            echo "=== $name (< logrotate, > logrotate-rs)"
            diff "$work/$name.a" "$work/$name.b"
        done
    fi
    exit 1
fi
