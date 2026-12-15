//! Rotating the logs of a parsed configuration: deciding, renaming or
//! copying, creating the new log, compressing, removing old copies and
//! running the scripts, in logrotate's order.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::config::{Config, Criterion, LogEntry, Options, strerror};
use crate::decide::{Decision, Facts, decide};
use crate::log::Logger;
use crate::state::State;
use crate::sys;
use crate::time::{Clock, Tm, date_glob, format_date, glob_escape};

/// Settings from the command line.
#[derive(Clone, Copy, Debug, Default)]
pub struct Settings {
    /// -d: print what would happen, change nothing.
    pub debug: bool,
    /// -f: rotate even if not due.
    pub force: bool,
}

/// Runs a configuration against the state.
pub struct Engine<'a> {
    clock: &'a dyn Clock,
    log: &'a mut Logger,
    state: &'a mut State,
    set: Settings,
    now: i64,
    now_tm: Tm,
    failed: bool,
    fails: usize,
    pattern: String,
    shell: PathBuf,
}

/// One log about to be rotated, with its names worked out.
struct Prepared {
    log: PathBuf,
    md: fs::Metadata,
    rotated: PathBuf,
    dispose: Vec<PathBuf>,
}

/// One rotated log: what is left to do after the postrotate script.
struct Plan {
    /// The rotated copy, before compression.
    rotated: PathBuf,
    /// Old copies to remove once the log has been rotated.
    dispose: Vec<PathBuf>,
    /// The log renamed aside, for renamecopy.
    tmp: Option<PathBuf>,
}

fn exists(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok()
}

fn with_suffix(p: &Path, suffix: &str) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

fn hm(tm: &Tm) -> String {
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        tm.year, tm.mon, tm.mday, tm.hour, tm.min
    )
}

/// Whether `cmd` can be run: an existing path, or found in $PATH.
fn runnable(cmd: &str) -> bool {
    if cmd.contains('/') {
        return Path::new(cmd).is_file();
    }
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).any(|d| d.join(cmd).is_file()))
        .unwrap_or(false)
}

impl<'a> Engine<'a> {
    pub fn new(
        clock: &'a dyn Clock,
        log: &'a mut Logger,
        state: &'a mut State,
        set: Settings,
    ) -> Engine<'a> {
        let now = clock.now();
        let now_tm = clock.local(now);
        Engine {
            clock,
            log,
            state,
            set,
            now,
            now_tm,
            failed: false,
            fails: 0,
            pattern: String::new(),
            shell: PathBuf::from("/bin/sh"),
        }
    }

    /// Rotates every entry. Returns false if anything failed.
    pub fn run(&mut self, cfg: &Config) -> bool {
        self.log.info("");
        self.log
            .info(format!("Handling {} logs", cfg.entries.len()));
        for e in &cfg.entries {
            self.entry(e);
        }
        !self.failed
    }

    fn fail(&mut self, msg: impl AsRef<str>) {
        self.failed = true;
        self.fails += 1;
        self.log.error(msg);
    }

    fn describe(&self, o: &Options) -> String {
        let mut s = String::new();
        if self.set.force {
            s.push_str("forced from command line ");
        } else {
            s.push_str(&match o.criterion {
                Criterion::Hourly => "hourly ".to_string(),
                Criterion::Daily => "after 1 days ".to_string(),
                Criterion::Weekly(_) => "weekly ".to_string(),
                Criterion::Monthly => "monthly ".to_string(),
                Criterion::Yearly => "yearly ".to_string(),
                Criterion::Size => format!("{} bytes ", o.size),
            });
        }
        if let Some(d) = &o.olddir {
            s.push_str(&format!("olddir is {d}, "));
        }
        s.push_str(if o.if_empty {
            "empty log files are rotated, "
        } else {
            "empty log files are not rotated, "
        });
        if let Some(m) = o.min_size {
            s.push_str(&format!("only log files >= {m} bytes are rotated, "));
        }
        if o.rotate == 0 {
            s.push_str("no old logs will be kept");
        } else {
            s.push_str(&format!("({} rotations), old logs are removed", o.rotate));
        }
        s
    }

    fn entry(&mut self, e: &LogEntry) {
        let o = &e.opts;
        self.pattern = e.pattern.clone();
        self.log.info("");
        let desc = self.describe(o);
        self.log
            .info(format!("rotating pattern: {} {desc}", e.pattern));
        if e.files.is_empty() {
            self.log.info("No logs found. Rotation not needed.");
            return;
        }

        let saved = (sys::euid(), sys::egid());
        let mut switched = false;
        if let Some((user, group)) = &o.su {
            let Some((uid, primary)) = sys::lookup_user(user) else {
                self.fail(format!("{}:{} unknown user '{user}'", e.source, e.line));
                return;
            };
            let gid = match group {
                Some(g) => match sys::lookup_group(g) {
                    Some(gid) => gid,
                    None => {
                        self.fail(format!("{}:{} unknown group '{g}'", e.source, e.line));
                        return;
                    }
                },
                None => primary,
            };
            if (uid, gid) != saved {
                self.log.info(format!(
                    "switching euid from {} to {uid} and egid from {} to {gid}",
                    saved.0, saved.1
                ));
                if let Err(err) = sys::switch_ids(uid, gid) {
                    self.fail(format!(
                        "error switching euid to {uid} and egid to {gid}: {}",
                        strerror(&err)
                    ));
                    let _ = sys::restore_ids(saved.0, saved.1);
                    return;
                }
                switched = true;
            }
        }

        self.rotate_entry(e);

        if switched {
            self.log.info(format!(
                "switching euid from {} to {} and egid from {} to {}",
                sys::euid(),
                saved.0,
                sys::egid(),
                saved.1
            ));
            if let Err(err) = sys::restore_ids(saved.0, saved.1) {
                self.fail(format!("error switching euid back: {}", strerror(&err)));
            }
        }
    }

    fn rotate_entry(&mut self, e: &LogEntry) {
        let o = &e.opts;
        let mut todo = Vec::new();
        let fails = self.fails;
        for f in &e.files {
            if self.consider(o, f) {
                todo.push(f.clone());
            }
        }
        if todo.is_empty() || (o.shared_scripts && self.fails != fails) {
            // With sharedscripts, an error on any log stops the whole block.
            return;
        }

        if let Some(s) = &o.firstaction {
            self.log.info("running first action script");
            if !self.script(s, &[&e.pattern]) {
                self.fail(format!(
                    "error running first action script for {}",
                    e.pattern
                ));
                return;
            }
        }

        if o.shared_scripts {
            // A failure skips the remaining steps for every log, but the
            // lastaction script still runs.
            let mut ok = true;
            if let Some(s) = &o.prerotate {
                self.log.info("running prerotate script");
                if !self.script(s, &[&e.pattern]) {
                    self.fail(format!(
                        "error running shared prerotate script for '{}'",
                        e.pattern
                    ));
                    ok = false;
                }
            }
            let mut prepared = Vec::new();
            if ok {
                for f in &todo {
                    match self.prepare(o, f) {
                        Some(p) => prepared.push(p),
                        None => ok = false,
                    }
                }
            }
            let mut plans = Vec::new();
            if ok {
                for p in prepared {
                    match self.rotate_prepared(o, p) {
                        Some(p) => plans.push(p),
                        None => ok = false,
                    }
                }
            }
            if ok && let Some(s) = &o.postrotate {
                self.log.info("running postrotate script");
                if !self.script(s, &[&e.pattern]) {
                    self.fail(format!(
                        "error running shared postrotate script for '{}'",
                        e.pattern
                    ));
                    ok = false;
                }
            }
            if ok {
                for p in plans {
                    self.finish(o, p);
                }
            }
        } else {
            for f in &todo {
                let fs_ = f.display().to_string();
                if let Some(s) = &o.prerotate {
                    self.log.info("running prerotate script");
                    if !self.script(s, &[&fs_]) {
                        self.fail(format!(
                            "error running non-shared prerotate script for {fs_} of '{}'",
                            e.pattern
                        ));
                        continue;
                    }
                }
                let Some(p) = self.rotate_one(o, f) else {
                    continue;
                };
                if let Some(s) = &o.postrotate {
                    self.log.info("running postrotate script");
                    let rotated = p.rotated.display().to_string();
                    if !self.script(s, &[&fs_, &rotated]) {
                        self.fail(format!(
                            "error running non-shared postrotate script for {fs_} of '{}'",
                            e.pattern
                        ));
                        continue;
                    }
                }
                self.finish(o, p);
            }
        }

        if let Some(s) = &o.lastaction {
            self.log.info("running last action script");
            if !self.script(s, &[&e.pattern]) {
                self.fail(format!(
                    "error running last action script for {}",
                    e.pattern
                ));
            }
        }
    }

    /// Looks at one log and decides whether it is rotated.
    fn consider(&mut self, o: &Options, f: &Path) -> bool {
        let key = f.display().to_string();
        self.log.info(format!("considering log {key}"));
        let last = match self.state.get(&key) {
            Some(t) => t,
            None => {
                let t = self.now_tm.truncate_hour();
                self.log.info("Creating new state");
                self.state.set(&key, t);
                t
            }
        };
        let md = match fs::symlink_metadata(f) {
            Ok(md) => md,
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                if o.missing_ok {
                    self.log
                        .info(format!("  log {key} does not exist -- skipping"));
                } else {
                    self.fail(format!("stat of {key} failed: {}", strerror(&err)));
                }
                return false;
            }
            Err(err) => {
                self.fail(format!("stat of {key} failed: {}", strerror(&err)));
                return false;
            }
        };
        if md.file_type().is_symlink() {
            self.log.info(format!(
                "  log {key} is symbolic link. Rotation of symbolic links is not allowed to avoid security issues -- skipping."
            ));
            return false;
        }
        if !md.is_file() {
            self.log
                .info(format!("  log {key} is not a regular file -- skipping"));
            return false;
        }
        if md.nlink() > 1 && !o.allow_hardlink {
            self.log.info(format!(
                "  log {key} has multiple ({}) hard links. Rotation of files with multiple hard links is not allowed for {key} -- skipping.",
                md.nlink()
            ));
            return false;
        }
        if sys::euid() == 0
            && o.su.is_none()
            && let Some(parent) = f.parent()
            && let Ok(pm) = fs::metadata(if parent.as_os_str().is_empty() {
                Path::new(".")
            } else {
                parent
            })
        {
            let mode = pm.mode();
            if mode & 0o002 != 0 || (mode & 0o020 != 0 && pm.gid() != 0) {
                self.fail(format!(
                    "skipping \"{key}\" because parent directory has insecure permissions (It's world writable or writable by group which is not \"root\") Set \"su\" directive in config file to tell logrotate which user/group should be used for rotation."
                ));
                return false;
            }
        }
        self.log.info(format!("  Now: {}", hm(&self.now_tm)));
        self.log.info(format!("  Last rotated at {}", hm(&last)));
        let facts = Facts {
            size: md.len(),
            mtime: md.mtime(),
            last,
            now: self.now_tm,
            now_epoch: self.now,
            force: self.set.force,
        };
        match decide(o, &facts) {
            Decision::Rotate => {
                self.log.info("  log needs rotating");
                true
            }
            Decision::Skip(why) => {
                self.log
                    .info(format!("  log does not need rotating ({why})"));
                false
            }
        }
    }

    /// The directory rotated copies go to, created if `createolddir` says
    /// so.
    fn target_dir(&mut self, o: &Options, f: &Path, md: &fs::Metadata) -> Option<PathBuf> {
        let logdir = f.parent().map(Path::to_path_buf).unwrap_or_default();
        let Some(od) = &o.olddir else {
            return Some(logdir);
        };
        let od = if let Some(rest) = od.strip_prefix("~/") {
            std::env::var_os("HOME")
                .map(|h| PathBuf::from(h).join(rest))
                .unwrap_or_else(|| PathBuf::from(od))
        } else {
            PathBuf::from(od)
        };
        let dir = logdir.join(od);
        if !dir.exists() {
            match &o.create_olddir {
                Some(spec) => {
                    let mode = spec.mode.unwrap_or(0o755);
                    self.log
                        .info(format!("creating olddir {} mode 0{mode:o}", dir.display()));
                    if !self.set.debug {
                        if let Err(err) = fs::create_dir(&dir) {
                            self.fail(format!(
                                "error creating olddir {}: {}",
                                dir.display(),
                                strerror(&err)
                            ));
                            return None;
                        }
                        let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(mode));
                        self.set_owner(&dir, spec.owner.as_deref(), spec.group.as_deref());
                    }
                }
                None => {
                    self.fail(format!("olddir {} does not exist", dir.display()));
                    return None;
                }
            }
        } else if !(o.copy || o.copy_truncate || o.rename_copy)
            && let Ok(dm) = fs::metadata(&dir)
            && dm.dev() != md.dev()
        {
            self.fail(format!(
                "destination {} is on different device than log {}",
                dir.display(),
                f.display()
            ));
            return None;
        }
        Some(dir)
    }

    /// Prepares the names, moves the older copies along and rotates the log
    /// itself. Returns the plan for the steps after postrotate.
    fn rotate_one(&mut self, o: &Options, f: &Path) -> Option<Plan> {
        let p = self.prepare(o, f)?;
        self.rotate_prepared(o, p)
    }

    /// Works out the names for one log and moves its older copies along.
    fn prepare(&mut self, o: &Options, f: &Path) -> Option<Prepared> {
        let key = f.display().to_string();
        self.log.info(format!(
            "rotating log {key}, log->rotateCount is {}",
            o.rotate
        ));
        let md = match fs::symlink_metadata(f) {
            Ok(md) => md,
            Err(err) => {
                self.fail(format!("stat of {key} failed: {}", strerror(&err)));
                return None;
            }
        };
        let dir = self.target_dir(o, f, &md)?;
        let fname = f
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let (base, fext) = match (&o.add_extension, &o.extension) {
            (Some(ext), _) => (
                fname
                    .strip_suffix(ext.as_str())
                    .unwrap_or(&fname)
                    .to_string(),
                ext.clone(),
            ),
            (None, Some(ext)) if fname.ends_with(ext.as_str()) && fname.len() > ext.len() => {
                (fname[..fname.len() - ext.len()].to_string(), ext.clone())
            }
            _ => (fname.clone(), String::new()),
        };
        let ext = o.ext().to_string();
        // Printed for every log, as logrotate does.
        self.log
            .info(format!("dateext suffix '{}'", self.date_suffix(o)));
        self.log
            .info(format!("glob pattern '{}'", date_glob(o.date_format())));

        let (rotated, dispose) = if o.dateext {
            self.prepare_dated(o, &dir, &base, &fext, &ext)?
        } else {
            self.prepare_numbered(o, &dir, &base, &fext, &ext)
        };
        Some(Prepared {
            log: f.to_path_buf(),
            md,
            rotated,
            dispose,
        })
    }

    /// Renames or copies the log itself and creates the new one.
    fn rotate_prepared(&mut self, o: &Options, p: Prepared) -> Option<Plan> {
        let Prepared {
            log,
            md,
            rotated,
            dispose,
        } = p;
        let f = log.as_path();
        let key = f.display().to_string();
        let mut tmp = None;
        if o.copy || o.copy_truncate {
            self.log
                .info(format!("copying {key} to {}", rotated.display()));
            if !self.set.debug
                && let Err(err) = copy_file(f, &rotated, &md)
            {
                self.fail(format!(
                    "error copying {key} to {}: {}",
                    rotated.display(),
                    strerror(&err)
                ));
                return None;
            }
            if o.copy_truncate {
                self.log.info(format!("truncating {key}"));
                if !self.set.debug
                    && let Err(err) = OpenOptions::new()
                        .write(true)
                        .open(f)
                        .and_then(|h| h.set_len(0))
                {
                    self.fail(format!("error truncating {key}: {}", strerror(&err)));
                    return None;
                }
            } else {
                self.log.info(format!("Not truncating {key}"));
            }
        } else if o.rename_copy {
            let t = with_suffix(f, ".tmp");
            self.log.info(format!("renaming {key} to {}", t.display()));
            if !self.set.debug
                && let Err(err) = fs::rename(f, &t)
            {
                self.fail(format!(
                    "failed to rename {key} to {}: {}",
                    t.display(),
                    strerror(&err)
                ));
                return None;
            }
            tmp = Some(t);
        } else {
            self.log
                .info(format!("renaming {key} to {}", rotated.display()));
            if !self.set.debug
                && let Err(err) = fs::rename(f, &rotated)
            {
                self.fail(format!(
                    "failed to rename {key} to {}: {}",
                    rotated.display(),
                    strerror(&err)
                ));
                return None;
            }
        }

        if let Some(spec) = &o.create
            && !(o.copy || o.copy_truncate)
        {
            let mode = spec.mode.unwrap_or(md.mode() & 0o7777);
            let uid = match &spec.owner {
                Some(u) => match sys::lookup_user(u) {
                    Some((uid, _)) => uid,
                    None => {
                        self.fail(format!("unknown user '{u}'"));
                        md.uid()
                    }
                },
                None => md.uid(),
            };
            let gid = match &spec.group {
                Some(g) => match sys::lookup_group(g) {
                    Some(gid) => gid,
                    None => {
                        self.fail(format!("unknown group '{g}'"));
                        md.gid()
                    }
                },
                None => md.gid(),
            };
            self.log.info(format!(
                "creating new {key} mode = 0{mode:o} uid = {uid} gid = {gid}"
            ));
            if !self.set.debug {
                match OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(f)
                {
                    Err(err) => {
                        self.fail(format!(
                            "error creating output file {key}: {}",
                            strerror(&err)
                        ));
                    }
                    Ok(h) => {
                        // The new file belongs to us; change that only if
                        // it should belong to someone else.
                        if (uid, gid) != (sys::euid(), sys::egid())
                            && let Err(err) = std::os::unix::fs::fchown(&h, Some(uid), Some(gid))
                        {
                            self.fail(format!(
                                "error setting owner of {key} to uid {uid} and gid {gid}: {}",
                                strerror(&err)
                            ));
                        }
                        if let Err(err) = h.set_permissions(fs::Permissions::from_mode(mode)) {
                            self.fail(format!("error setting mode of {key}: {}", strerror(&err)));
                        }
                    }
                }
            }
        }

        if !self.set.debug {
            self.state.set(&key, self.now_tm);
        }
        Some(Plan {
            rotated,
            dispose,
            tmp,
        })
    }

    fn prepare_numbered(
        &mut self,
        o: &Options,
        dir: &Path,
        base: &str,
        fext: &str,
        ext: &str,
    ) -> (PathBuf, Vec<PathBuf>) {
        let start = o.start;
        let name = |i: u64| dir.join(format!("{base}.{i}{fext}{ext}"));
        let plain = |i: u64| dir.join(format!("{base}.{i}{fext}"));
        let rotated = plain(start);

        if o.compress && o.delay_compress {
            let prev = plain(start);
            if exists(&prev) {
                self.compress(o, &prev);
            } else {
                self.log
                    .info(format!("previous log {} does not exist", prev.display()));
            }
        }

        let count = if o.rotate < 0 {
            let mut n = 0;
            while exists(&name(start + n)) {
                n += 1;
            }
            n
        } else {
            o.rotate as u64
        };

        if let Some(days) = o.max_age {
            let cutoff = self.now - days as i64 * 86400;
            for i in start..start + count {
                let p = name(i);
                if let Ok(md) = fs::metadata(&p)
                    && md.mtime() < cutoff
                {
                    self.remove_old(o, &p);
                }
            }
        }

        let dispose = if o.rotate < 0 {
            Vec::new()
        } else {
            vec![name(start + count)]
        };
        for i in (start..start + count).rev() {
            let src = name(i);
            let dst = name(i + 1);
            self.log.info(format!(
                "renaming {} to {} (rotatecount {count}, logstart {start}, i {i}), ",
                src.display(),
                dst.display()
            ));
            if self.set.debug {
                continue;
            }
            if !exists(&src) {
                self.log
                    .info(format!("old log {} does not exist", src.display()));
            } else if let Err(err) = fs::rename(&src, &dst) {
                self.fail(format!(
                    "error renaming {} to {}: {}",
                    src.display(),
                    dst.display(),
                    strerror(&err)
                ));
            }
        }
        for d in &dispose {
            if !exists(d) {
                self.log.info(format!(
                    "log {} doesn't exist -- won't try to dispose of it",
                    d.display()
                ));
            }
        }

        (rotated, dispose)
    }

    /// The `dateext` suffix for now, after dateyesterday or datehourago.
    fn date_suffix(&self, o: &Options) -> String {
        let mut t = self.now;
        if o.date_yesterday {
            t -= 86400;
        }
        if o.date_hour_ago {
            t -= 3600;
        }
        format_date(o.date_format(), &self.clock.local(t), t)
    }

    fn prepare_dated(
        &mut self,
        o: &Options,
        dir: &Path,
        base: &str,
        fext: &str,
        ext: &str,
    ) -> Option<(PathBuf, Vec<PathBuf>)> {
        let fmt = o.date_format();
        let suffix = self.date_suffix(o);
        let rotated = dir.join(format!("{base}{suffix}{fext}"));
        let final_ = with_suffix(&rotated, ext);
        let prefix = format!(
            "{}/{}{}",
            glob_escape(&dir.to_string_lossy()),
            glob_escape(base),
            date_glob(fmt)
        );
        let find = |tail: &str| -> Vec<PathBuf> {
            let pat = format!("{prefix}{}", glob_escape(tail));
            let mut v: Vec<PathBuf> = glob::glob(&pat)
                .map(|g| g.flatten().collect())
                .unwrap_or_default();
            v.retain(|p| *p != rotated && *p != final_);
            v.sort();
            v
        };

        if o.compress && o.delay_compress {
            for prev in find(fext) {
                self.compress(o, &prev);
            }
        }

        let mut old = find(&format!("{fext}{ext}"));
        if let Some(days) = o.max_age {
            let cutoff = self.now - days as i64 * 86400;
            let mut keep = Vec::new();
            for p in old {
                match fs::metadata(&p) {
                    Ok(md) if md.mtime() < cutoff => self.remove_old(o, &p),
                    _ => keep.push(p),
                }
            }
            old = keep;
        }
        if o.rotate >= 0 {
            let excess = (old.len() + 1).saturating_sub(o.rotate as usize);
            for p in old.iter().take(excess) {
                self.log.info(format!("removing {}", p.display()));
                self.remove_old(o, p);
            }
        }

        if exists(&rotated) || exists(&final_) {
            self.fail(format!(
                "destination {} already exists, skipping rotation",
                final_.display()
            ));
            return None;
        }
        let dispose = if o.rotate == 0 {
            vec![final_]
        } else {
            Vec::new()
        };
        Some((rotated, dispose))
    }

    /// The steps after postrotate: renamecopy's copy, compression and
    /// removing the oldest copy.
    fn finish(&mut self, o: &Options, p: Plan) {
        if let Some(tmp) = &p.tmp {
            self.log.info(format!(
                "copying {} to {}",
                tmp.display(),
                p.rotated.display()
            ));
            if !self.set.debug {
                let res = fs::symlink_metadata(tmp)
                    .and_then(|md| copy_file(tmp, &p.rotated, &md))
                    .and_then(|_| fs::remove_file(tmp));
                if let Err(err) = res {
                    self.fail(format!(
                        "error copying {} to {}: {}",
                        tmp.display(),
                        p.rotated.display(),
                        strerror(&err)
                    ));
                    return;
                }
            }
        }
        if o.compress && !o.delay_compress {
            self.compress(o, &p.rotated);
        }
        for d in &p.dispose {
            if exists(d) {
                self.remove_old(o, d);
            }
        }
    }

    /// Compresses `src` into `src` + compressext and removes `src`.
    fn compress(&mut self, o: &Options, src: &Path) -> bool {
        let dst = with_suffix(src, &o.compress_ext);
        let cmd = compressor(&o.compress_cmd);
        let builtin = cmd.is_none();
        let cmd = cmd.unwrap_or_default();
        if builtin {
            self.log.info("compressing log with: built-in gzip");
        } else {
            self.log.info(format!("compressing log with: {cmd}"));
        }
        if self.set.debug {
            return true;
        }
        let res = if builtin {
            builtin_gzip(src, &dst, &o.compress_options).map(|_| Vec::new())
        } else {
            external(&cmd, &o.compress_options, src, &dst)
        };
        match res {
            Ok(stderr) => {
                if !stderr.is_empty() {
                    // Reported as an error, but logrotate keeps the
                    // compressed file and does not change the exit status.
                    self.log.error(format!(
                        "Compressing program wrote following message to stderr when compressing log {}:\n{}",
                        src.display(),
                        String::from_utf8_lossy(&stderr).trim_end()
                    ));
                }
                if let Ok(md) = fs::metadata(src) {
                    let _ = sys::chown(&dst, md.uid(), md.gid());
                }
                self.remove(o, src, false);
                true
            }
            Err(_) => {
                let _ = fs::remove_file(&dst);
                self.fail(format!("failed to compress log {}", src.display()));
                false
            }
        }
    }

    /// Removes an old copy: preremove script, then shred or unlink.
    fn remove_old(&mut self, o: &Options, p: &Path) {
        self.remove(o, p, true);
    }

    /// Removes a file logrotate is done with. `expired` is for old copies
    /// past the rotate count or maxage, as opposed to the uncompressed
    /// source of a compressed copy.
    fn remove(&mut self, o: &Options, p: &Path, expired: bool) {
        if expired && let Some(addr) = &o.mail {
            self.log.warn(format!(
                "not mailing {} to {addr}: mail is not supported",
                p.display()
            ));
        }
        if expired {
            self.log.info(format!("removing old log {}", p.display()));
        }
        if let Some(s) = &o.preremove {
            self.log.info("running preremove script");
            let ps = p.display().to_string();
            if !self.script(s, &[&ps]) {
                self.fail(format!(
                    "error running preremove script for {ps} of '{}'. Not removing this file.",
                    self.pattern
                ));
                return;
            }
        }
        if self.set.debug {
            return;
        }
        if o.shred {
            let mut cmd = Command::new("shred");
            cmd.arg("-u");
            if let Some(n) = o.shred_cycles {
                cmd.arg(format!("-n{n}"));
            }
            cmd.arg(p);
            match cmd.status() {
                Ok(s) if s.success() => return,
                _ => {
                    self.fail(format!("Failed to shred {}", p.display()));
                    return;
                }
            }
        }
        if let Err(err) = fs::remove_file(p) {
            self.fail(format!(
                "Failed to remove old log {}: {}",
                p.display(),
                strerror(&err)
            ));
        }
    }

    /// Changes the owner and group of `p` to the named ones, keeping our
    /// own ids for anything not named.
    fn set_owner(&mut self, p: &Path, owner: Option<&str>, group: Option<&str>) {
        if owner.is_none() && group.is_none() {
            return;
        }
        let (fu, fg) = (sys::euid(), sys::egid());
        let uid = owner.and_then(sys::lookup_user).map(|u| u.0).unwrap_or(fu);
        let gid = group.and_then(sys::lookup_group).unwrap_or(fg);
        if let Err(err) = sys::chown(p, uid, gid) {
            self.fail(format!(
                "error setting owner of {} to uid {uid} and gid {gid}: {}",
                p.display(),
                strerror(&err)
            ));
        }
    }

    /// Runs a script with /bin/sh, the way logrotate does: `sh -c script
    /// logrotate_script args...`.
    fn script(&mut self, body: &str, args: &[&str]) -> bool {
        if self.set.debug {
            self.log.info(format!(
                "running script with args {}: \"\n{body}\n\"",
                args.join(" ")
            ));
            return true;
        }
        let _ = io::stdout().flush();
        let status = Command::new(&self.shell)
            .arg("-c")
            .arg(body)
            .arg("logrotate_script")
            .args(args)
            .status();
        matches!(status, Ok(s) if s.success())
    }
}

/// The compression command to run, or None for the built-in gzip: used
/// when the command is gzip and neither the configured path nor gzip in
/// $PATH can be run.
fn compressor(cmd: &str) -> Option<String> {
    if runnable(cmd) {
        return Some(cmd.to_string());
    }
    if Path::new(cmd).file_name().and_then(|n| n.to_str()) != Some("gzip") {
        // Not ours to replace; running it reports the error.
        return Some(cmd.to_string());
    }
    if runnable("gzip") {
        return Some("gzip".to_string());
    }
    None
}

/// Copies `src` to a new file `dst` with the same mode and, as far as we
/// may, the same owner.
fn copy_file(src: &Path, dst: &Path, md: &fs::Metadata) -> io::Result<()> {
    let mut input = File::open(src)?;
    let mut out = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(dst)?;
    io::copy(&mut input, &mut out)?;
    let _ = std::os::unix::fs::fchown(&out, Some(md.uid()), Some(md.gid()));
    out.set_permissions(fs::Permissions::from_mode(md.mode() & 0o7777))?;
    Ok(())
}

/// Runs `cmd options < src > dst` and returns what it wrote to stderr.
fn external(cmd: &str, options: &str, src: &Path, dst: &Path) -> io::Result<Vec<u8>> {
    let input = File::open(src)?;
    let mode = input.metadata()?.mode() & 0o7777;
    let out = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(dst)?;
    let mut child = Command::new(cmd)
        .args(options.split_whitespace())
        .stdin(Stdio::from(input))
        .stdout(Stdio::from(out.try_clone()?))
        .stderr(Stdio::piped())
        .spawn()?;
    let mut err = Vec::new();
    if let Some(mut e) = child.stderr.take() {
        let _ = e.read_to_end(&mut err);
    }
    let status = child.wait()?;
    if !status.success() {
        return Err(io::Error::other(format!(
            "{cmd} exited with {}",
            status.code().map_or("a signal".into(), |c| c.to_string())
        )));
    }
    out.set_permissions(fs::Permissions::from_mode(mode))?;
    Ok(err)
}

/// gzip with flate2, for when the gzip command is not installed. The level
/// comes from a `-N` in compressoptions, 6 by default.
fn builtin_gzip(src: &Path, dst: &Path, options: &str) -> io::Result<()> {
    let level = options
        .split_whitespace()
        .filter_map(|o| o.strip_prefix('-'))
        .filter_map(|o| o.parse::<u32>().ok())
        .find(|n| (1..=9).contains(n))
        .unwrap_or(6);
    let mut input = File::open(src)?;
    let mode = input.metadata()?.mode() & 0o7777;
    let out = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(dst)?;
    let mut enc = flate2::write::GzEncoder::new(out, flate2::Compression::new(level));
    io::copy(&mut input, &mut enc)?;
    let out = enc.finish()?;
    out.set_permissions(fs::Permissions::from_mode(mode))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suffixes() {
        assert_eq!(
            with_suffix(Path::new("/a/b.log"), ".1"),
            PathBuf::from("/a/b.log.1")
        );
        assert_eq!(hm(&Tm::new(2026, 1, 2, 3, 4, 5)), "2026-01-02 03:04");
    }

    #[test]
    fn finds_commands() {
        assert!(runnable("sh"));
        assert!(runnable("/bin/sh"));
        assert!(!runnable("no-such-command-xyz"));
        assert!(!runnable("/nonexistent/gzip"));
    }

    #[test]
    fn builtin_gzip_round_trip() {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("a");
        let dst = d.path().join("a.gz");
        fs::write(&src, b"hello hello hello\n").unwrap();
        builtin_gzip(&src, &dst, "-9").unwrap();
        let mut dec = flate2::read::GzDecoder::new(File::open(&dst).unwrap());
        let mut s = String::new();
        dec.read_to_string(&mut s).unwrap();
        assert_eq!(s, "hello hello hello\n");
        assert!(builtin_gzip(&d.path().join("missing"), &dst, "").is_err());
    }

    #[test]
    fn picks_compressor() {
        assert_eq!(compressor("sh").as_deref(), Some("sh"));
        assert_eq!(
            compressor("/nonexistent/xz").as_deref(),
            Some("/nonexistent/xz")
        );
        let gz = compressor("/nonexistent/gzip");
        if runnable("gzip") {
            assert_eq!(gz.as_deref(), Some("gzip"));
        } else {
            assert_eq!(gz, None);
        }
    }

    #[test]
    fn external_command_failure() {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("a");
        fs::write(&src, b"x").unwrap();
        let dst = d.path().join("a.gz");
        assert!(external("false", "", &src, &dst).is_err());
        assert!(external("no-such-command-xyz", "", &src, &dst).is_err());
        let script = d.path().join("noisy");
        fs::write(&script, "echo oops >&2\ncat\n").unwrap();
        let err = external("sh", script.to_str().unwrap(), &src, &dst).unwrap();
        assert_eq!(err, b"oops\n");
        assert_eq!(fs::read(&dst).unwrap(), b"x");
    }
}
