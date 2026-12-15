//! logrotate's configuration language: global directives, log file blocks,
//! scripts and includes. See logrotate(8) for the directives.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

/// When a log is due for rotation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Criterion {
    Hourly,
    Daily,
    /// Weekday 0 (Sunday) to 6, or 7 for "every 7 days".
    Weekly(u32),
    Monthly,
    Yearly,
    /// Rotate once the log reaches [`Options::size`] bytes.
    Size,
}

/// Mode, owner and group for `create` and `createolddir`. Anything left out
/// is taken from the original log (or 0755 for directories).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CreateSpec {
    pub mode: Option<u32>,
    pub owner: Option<String>,
    pub group: Option<String>,
}

/// Every directive, with logrotate's built-in defaults.
#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    pub criterion: Criterion,
    pub size: u64,
    pub min_size: Option<u64>,
    pub max_size: Option<u64>,
    pub rotate: i64,
    pub start: u64,
    pub max_age: Option<u64>,
    pub min_age: Option<u64>,
    pub missing_ok: bool,
    pub if_empty: bool,
    pub compress: bool,
    pub delay_compress: bool,
    pub compress_cmd: String,
    pub uncompress_cmd: String,
    pub compress_ext: String,
    pub compress_options: String,
    pub copy: bool,
    pub copy_truncate: bool,
    pub rename_copy: bool,
    pub create: Option<CreateSpec>,
    pub create_olddir: Option<CreateSpec>,
    pub olddir: Option<String>,
    pub dateext: bool,
    pub date_format: Option<String>,
    pub date_yesterday: bool,
    pub date_hour_ago: bool,
    pub extension: Option<String>,
    pub add_extension: Option<String>,
    pub shred: bool,
    pub shred_cycles: Option<u32>,
    pub su: Option<(String, Option<String>)>,
    pub shared_scripts: bool,
    pub mail: Option<String>,
    pub mail_first: bool,
    pub allow_hardlink: bool,
    pub ignore_duplicates: bool,
    pub prerotate: Option<String>,
    pub postrotate: Option<String>,
    pub firstaction: Option<String>,
    pub lastaction: Option<String>,
    pub preremove: Option<String>,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            criterion: Criterion::Size,
            size: 1024 * 1024,
            min_size: None,
            max_size: None,
            rotate: 0,
            start: 1,
            max_age: None,
            min_age: None,
            missing_ok: false,
            if_empty: true,
            compress: false,
            delay_compress: false,
            compress_cmd: "/bin/gzip".into(),
            uncompress_cmd: "/bin/gunzip".into(),
            compress_ext: ".gz".into(),
            compress_options: "-6".into(),
            copy: false,
            copy_truncate: false,
            rename_copy: false,
            create: None,
            create_olddir: None,
            olddir: None,
            dateext: false,
            date_format: None,
            date_yesterday: false,
            date_hour_ago: false,
            extension: None,
            add_extension: None,
            shred: false,
            shred_cycles: None,
            su: None,
            shared_scripts: false,
            mail: None,
            mail_first: false,
            allow_hardlink: false,
            ignore_duplicates: false,
            prerotate: None,
            postrotate: None,
            firstaction: None,
            lastaction: None,
            preremove: None,
        }
    }
}

impl Options {
    /// The `dateformat` in effect: the configured one, or logrotate's
    /// default for the rotation frequency.
    pub fn date_format(&self) -> &str {
        match (&self.date_format, self.criterion) {
            (Some(f), _) => f,
            (None, Criterion::Hourly) => "-%Y%m%d%H",
            (None, _) => "-%Y%m%d",
        }
    }

    /// The extension of compressed logs, or "" without compression.
    pub fn ext(&self) -> &str {
        if self.compress {
            &self.compress_ext
        } else {
            ""
        }
    }
}

/// A `{ ... }` block: its patterns, the files they matched and the options.
#[derive(Clone, Debug)]
pub struct LogEntry {
    /// The patterns as written, passed to shared scripts.
    pub pattern: String,
    pub files: Vec<PathBuf>,
    pub opts: Options,
    /// Where the block starts, for messages.
    pub source: String,
    pub line: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    /// Printed with -v or -d.
    Info,
    Warning,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub level: Level,
    pub text: String,
}

/// The parsed configuration.
#[derive(Debug, Default)]
pub struct Config {
    pub entries: Vec<LogEntry>,
    pub messages: Vec<Message>,
}

impl Config {
    /// Whether reading the configuration hit an error (logrotate then exits
    /// with status 1, after rotating whatever it could).
    pub fn has_errors(&self) -> bool {
        self.messages.iter().any(|m| m.level == Level::Error)
    }
}

/// The taboo extensions logrotate starts with.
pub const DEFAULT_TABOO_EXT: &[&str] = &[
    ",v",
    ".bak",
    ".cfsaved",
    ".disabled",
    ".dpkg-bak",
    ".dpkg-del",
    ".dpkg-dist",
    ".dpkg-new",
    ".dpkg-old",
    ".dpkg-tmp",
    ".new",
    ".old",
    ".orig",
    ".rhn-cfg-tmp-*",
    ".rpmnew",
    ".rpmorig",
    ".rpmsave",
    ".swp",
    ".ucf-dist",
    ".ucf-new",
    ".ucf-old",
    "~",
];

const MAX_INCLUDE_DEPTH: usize = 50;

/// Reads configuration files. Feed it files and directories with
/// [`Reader::read_path`] (or text with [`Reader::parse_str`]), then call
/// [`Reader::finish`].
pub struct Reader {
    globals: Options,
    taboo: Vec<String>,
    cfg: Config,
    /// Files already in a block, with that block's `ignoreduplicates`.
    seen: HashMap<PathBuf, bool>,
    stack: Vec<PathBuf>,
    home: Option<PathBuf>,
    /// Refuse group- or world-writable config files, as logrotate does when
    /// it runs as root.
    pub strict_perms: bool,
}

impl Default for Reader {
    fn default() -> Reader {
        Reader::new()
    }
}

struct Block {
    pattern: String,
    opts: Options,
    line: usize,
    bad: bool,
}

impl Reader {
    pub fn new() -> Reader {
        Reader {
            globals: Options::default(),
            taboo: DEFAULT_TABOO_EXT.iter().map(|e| format!("*{e}")).collect(),
            cfg: Config::default(),
            seen: HashMap::new(),
            stack: Vec::new(),
            home: std::env::var_os("HOME").map(PathBuf::from),
            strict_perms: false,
        }
    }

    /// Sets the directory `~` expands to.
    pub fn with_home(mut self, home: Option<PathBuf>) -> Reader {
        self.home = home;
        self
    }

    pub fn finish(self) -> Config {
        self.cfg
    }

    fn msg(&mut self, level: Level, text: String) {
        self.cfg.messages.push(Message { level, text });
    }

    fn info(&mut self, text: String) {
        self.msg(Level::Info, text);
    }

    fn warn(&mut self, text: String) {
        self.msg(Level::Warning, text);
    }

    fn error(&mut self, text: String) {
        self.msg(Level::Error, text);
    }

    /// Reads a config file, or every file in a directory.
    pub fn read_path(&mut self, path: &Path) {
        match fs::metadata(path) {
            Err(e) => self.error(format!("cannot stat {}: {}", path.display(), errstr(&e))),
            Ok(md) if md.is_dir() => self.read_dir(path),
            Ok(_) => self.read_file(path, &path.display().to_string()),
        }
    }

    fn read_dir(&mut self, dir: &Path) {
        let rd = match fs::read_dir(dir) {
            Ok(rd) => rd,
            Err(e) => {
                self.error(format!("cannot open {}: {}", dir.display(), errstr(&e)));
                return;
            }
        };
        let mut names: Vec<_> = rd.flatten().map(|e| e.file_name()).collect();
        names.sort();
        for name in names {
            let path = dir.join(&name);
            let name = name.to_string_lossy().into_owned();
            match fs::metadata(&path) {
                Ok(md) if md.is_file() => {}
                _ => continue,
            }
            if let Some(p) = self.taboo.iter().find(|p| fnmatch(p, &name)) {
                let p = p.clone();
                self.info(format!("Ignoring {name}, because of {p} pattern match"));
                continue;
            }
            self.read_file(&path, &name);
        }
    }

    fn read_file(&mut self, path: &Path, shown: &str) {
        if self.stack.len() >= MAX_INCLUDE_DEPTH {
            self.error(format!(
                "include nesting too deep (over {MAX_INCLUDE_DEPTH}) at {}",
                path.display()
            ));
            return;
        }
        let canon = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        if self.stack.contains(&canon) {
            self.error(format!(
                "recursive include of {} -- ignoring",
                path.display()
            ));
            return;
        }
        if self.strict_perms {
            use std::os::unix::fs::MetadataExt;
            if let Ok(md) = fs::metadata(path)
                && md.mode() & 0o022 != 0
            {
                self.error(format!(
                    "Ignoring {} because it is writable by group or others.",
                    path.display()
                ));
                return;
            }
        }
        let text = match fs::read(path) {
            Ok(b) => String::from_utf8_lossy(&b).into_owned(),
            Err(e) => {
                self.error(format!("cannot open {}: {}", path.display(), errstr(&e)));
                return;
            }
        };
        self.info(format!("reading config file {shown}"));
        self.stack.push(canon);
        self.parse_str(shown, &text);
        self.stack.pop();
    }

    /// Parses config text. `name` is used in messages.
    pub fn parse_str(&mut self, name: &str, text: &str) {
        let short = name.to_string();
        let lines: Vec<&str> = text.lines().collect();
        let mut block: Option<Block> = None;
        // File names seen before the `{`, possibly over several lines.
        let mut names: Option<(String, usize)> = None;
        let mut i = 0;
        while i < lines.len() {
            let lineno = i + 1;
            let raw = lines[i];
            i += 1;
            let t = raw.trim();
            if t.is_empty() || t.starts_with('#') {
                continue;
            }
            let mut rest: Option<String> = None;
            if let Some((mut buf, start)) = names.take() {
                match find_open_brace(t) {
                    Some(pos) => {
                        let head = t[..pos].trim();
                        if !buf.is_empty() && !head.is_empty() {
                            buf.push('\n');
                        }
                        buf.push_str(head);
                        block = Some(self.open_block(buf.trim(), start));
                        rest = Some(t[pos + 1..].trim().to_string());
                    }
                    None => {
                        if !buf.is_empty() {
                            buf.push('\n');
                        }
                        buf.push_str(t);
                        names = Some((buf, start));
                        continue;
                    }
                }
            }
            let t: &str = match &rest {
                Some(r) if r.is_empty() => continue,
                Some(r) => r.as_str(),
                None => t,
            };

            if let Some(after) = t.strip_prefix('}') {
                match block.take() {
                    Some(b) => self.close_block(b, &short, lineno),
                    None => self.error(format!("{short}:{lineno} unexpected }}")),
                }
                if !after.trim().is_empty() {
                    self.warn(format!(
                        "{short}:{lineno} unexpected text after }} -- ignoring"
                    ));
                }
                continue;
            }

            let first = t.chars().next().unwrap_or(' ');
            if first.is_ascii_alphabetic() {
                let (key, args) = split_directive(t);
                if is_script(&key) {
                    let start = lineno;
                    let mut body = Vec::new();
                    let mut closed = false;
                    while i < lines.len() {
                        let l = lines[i];
                        i += 1;
                        if l.trim() == "endscript" {
                            closed = true;
                            break;
                        }
                        body.push(l);
                    }
                    if !closed {
                        // The script ran to the end of the file; logrotate
                        // reports it and drops the unfinished block.
                        self.error(format!(
                            "{short}:prerotate, postrotate or preremove without endscript"
                        ));
                        return;
                    }
                    match block.as_mut() {
                        None => self.error(format!(
                            "{short}:{start} {key} outside of log file definition -- ignoring"
                        )),
                        Some(b) => {
                            let script = body.join("\n");
                            let slot = match key.as_str() {
                                "prerotate" => &mut b.opts.prerotate,
                                "postrotate" => &mut b.opts.postrotate,
                                "firstaction" => &mut b.opts.firstaction,
                                "lastaction" => &mut b.opts.lastaction,
                                _ => &mut b.opts.preremove,
                            };
                            *slot = Some(script);
                        }
                    }
                    continue;
                }
                if key == "endscript" {
                    self.error(format!("{short}:{lineno} unexpected endscript"));
                    continue;
                }
                if key == "include" {
                    if block.is_some() {
                        self.error(format!(
                            "{short}:{lineno} include not allowed inside a log file definition"
                        ));
                        if let Some(b) = block.as_mut() {
                            b.bad = true;
                        }
                        continue;
                    }
                    match args.first() {
                        None => self.error(format!("{short}:{lineno} include needs a path")),
                        Some(p) => {
                            let path = self.expand_home(p);
                            self.info(format!("including {}", path.display()));
                            self.read_path(&path);
                        }
                    }
                    continue;
                }
                let in_block = block.is_some();
                let opts = match block.as_mut() {
                    Some(b) => &mut b.opts,
                    None => &mut self.globals,
                };
                let mut taboo = std::mem::take(&mut self.taboo);
                let result = apply(opts, &mut taboo, &key, &args, in_block);
                self.taboo = taboo;
                match result {
                    Ok(notes) => {
                        for n in notes {
                            match n {
                                Note::Info(s) => self.info(s),
                                Note::Warn(s) => self.warn(format!("{short}:{lineno} {s}")),
                            }
                        }
                    }
                    Err(Problem::Unknown) => self.warn(format!(
                        "{short}:{lineno} unknown option '{key}' -- ignoring line"
                    )),
                    Err(Problem::Bad(s)) => {
                        self.error(format!("{short}:{lineno} {s}"));
                        if let Some(b) = block.as_mut() {
                            b.bad = true;
                        }
                    }
                }
                continue;
            }

            if block.is_some() {
                self.error(format!(
                    "{short}:{lineno} unexpected log filename inside a log file definition"
                ));
                if let Some(b) = block.as_mut() {
                    b.bad = true;
                }
                continue;
            }
            // The start of a log file block.
            match find_open_brace(t) {
                Some(pos) => {
                    block = Some(self.open_block(t[..pos].trim(), lineno));
                    let after = t[pos + 1..].trim();
                    if let Some(a) = after.strip_prefix('}') {
                        if let Some(b) = block.take() {
                            self.close_block(b, &short, lineno);
                        }
                        if !a.trim().is_empty() {
                            self.warn(format!(
                                "{short}:{lineno} unexpected text after }} -- ignoring"
                            ));
                        }
                    } else if !after.is_empty() {
                        // A directive on the same line as the brace.
                        let remainder = after.to_string();
                        self.inline_directive(block.as_mut(), &short, lineno, &remainder);
                    }
                }
                None => names = Some((t.to_string(), lineno)),
            }
        }
        if names.is_some() {
            self.error(format!("{short}: log file names without a block"));
        }
        if let Some(b) = block {
            self.error(format!(
                "{short}: missing }} for the block at line {}",
                b.line
            ));
            self.close_block(b, &short, lines.len());
        }
    }

    /// A directive written after the `{` on the same line.
    fn inline_directive(&mut self, block: Option<&mut Block>, short: &str, lineno: usize, t: &str) {
        let Some(b) = block else { return };
        let (key, args) = split_directive(t);
        let mut taboo = std::mem::take(&mut self.taboo);
        let result = apply(&mut b.opts, &mut taboo, &key, &args, true);
        self.taboo = taboo;
        match result {
            Ok(_) => {}
            Err(Problem::Unknown) => self.warn(format!(
                "{short}:{lineno} unknown option '{key}' -- ignoring line"
            )),
            Err(Problem::Bad(s)) => {
                b.bad = true;
                self.error(format!("{short}:{lineno} {s}"));
            }
        }
    }

    fn open_block(&mut self, pattern: &str, line: usize) -> Block {
        Block {
            pattern: pattern.to_string(),
            opts: self.globals.clone(),
            line,
            bad: false,
        }
    }

    fn close_block(&mut self, b: Block, short: &str, lineno: usize) {
        if b.bad {
            self.error(format!("found error in {}, skipping", b.pattern));
            return;
        }
        let words = split_words(&b.pattern);
        if words.is_empty() {
            self.error(format!("{short}:{} no log file names before {{", b.line));
            return;
        }
        let mut files = Vec::new();
        for w in &words {
            let p = self.expand_home(w);
            files.extend(expand_glob(&p));
        }
        if let Some(dir) = &b.opts.olddir {
            let base = words
                .first()
                .map(|w| self.expand_home(w))
                .and_then(|p| p.parent().map(Path::to_path_buf))
                .unwrap_or_default();
            let od = base.join(self.expand_home(dir));
            if b.opts.create_olddir.is_none() {
                match fs::metadata(&od) {
                    Ok(md) if md.is_dir() => {}
                    Ok(_) => {
                        self.error(format!(
                            "{short}:{lineno} olddir {} is not a directory",
                            od.display()
                        ));
                        return;
                    }
                    Err(e) => {
                        self.error(format!(
                            "{short}:{lineno} error verifying olddir path {}: {}",
                            od.display(),
                            errstr(&e)
                        ));
                        return;
                    }
                }
            }
        }
        let mut kept = Vec::new();
        for f in files {
            if let Some(&ignore) = self.seen.get(&f) {
                // The block that has the file already decides.
                if ignore {
                    continue;
                }
                // logrotate stops at the first duplicate and the block is
                // left with no files.
                self.error(format!(
                    "{short}:{} duplicate log entry for {}",
                    b.line,
                    f.display()
                ));
                kept.clear();
                break;
            }
            kept.push(f);
        }
        for f in &kept {
            self.seen.insert(f.clone(), b.opts.ignore_duplicates);
        }
        self.cfg.entries.push(LogEntry {
            pattern: b.pattern,
            files: kept,
            opts: b.opts,
            source: short.to_string(),
            line: b.line,
        });
    }

    fn expand_home(&self, p: &str) -> PathBuf {
        if let Some(rest) = p.strip_prefix("~/")
            && let Some(h) = &self.home
        {
            return h.join(rest);
        }
        if p == "~"
            && let Some(h) = &self.home
        {
            return h.clone();
        }
        PathBuf::from(p)
    }
}

/// Expands a pattern to the files it matches. Directories are left out. A
/// pattern that matches nothing is kept as it is, so the missing log is
/// reported (or skipped with `missingok`) when it is rotated.
pub fn expand_glob(pattern: &Path) -> Vec<PathBuf> {
    let s = pattern.to_string_lossy();
    if !s.contains(['*', '?', '[']) {
        if fs::symlink_metadata(pattern).is_ok_and(|m| m.is_dir()) {
            return Vec::new();
        }
        return vec![pattern.to_path_buf()];
    }
    let opts = glob::MatchOptions {
        case_sensitive: true,
        require_literal_separator: true,
        require_literal_leading_dot: true,
    };
    let Ok(paths) = glob::glob_with(&s, opts) else {
        return vec![pattern.to_path_buf()];
    };
    let all: Vec<PathBuf> = paths.flatten().collect();
    if all.is_empty() {
        return vec![pattern.to_path_buf()];
    }
    let mut out: Vec<PathBuf> = all
        .into_iter()
        .filter(|p| !fs::symlink_metadata(p).map(|m| m.is_dir()).unwrap_or(false))
        .collect();
    out.sort();
    out
}

/// fnmatch(3) without flags.
pub fn fnmatch(pattern: &str, name: &str) -> bool {
    glob::Pattern::new(pattern)
        .map(|p| p.matches(name))
        .unwrap_or(false)
}

fn errstr(e: &std::io::Error) -> String {
    match e.raw_os_error() {
        Some(code) => {
            // SAFETY: strerror returns a pointer to a static string.
            let s = unsafe { std::ffi::CStr::from_ptr(libc::strerror(code)) };
            s.to_string_lossy().into_owned()
        }
        None => e.to_string(),
    }
}

/// The text of an OS error the way the C library words it.
pub fn strerror(e: &std::io::Error) -> String {
    errstr(e)
}

fn is_script(key: &str) -> bool {
    matches!(
        key,
        "prerotate" | "postrotate" | "firstaction" | "lastaction" | "preremove"
    )
}

/// Position of the first `{` outside quotes.
fn find_open_brace(s: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (i, c) in s.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match (quote, c) {
            (Some('\''), '\'') => quote = None,
            (Some('\''), _) => {}
            (_, '\\') => escaped = true,
            (Some('"'), '"') => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '{') => return Some(i),
            _ => {}
        }
    }
    None
}

/// Splits a line into words with shell quoting: '...', "..." and \.
pub fn split_words(s: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut in_word = false;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                in_word = true;
                for c in chars.by_ref() {
                    if c == '\'' {
                        break;
                    }
                    cur.push(c);
                }
            }
            '"' => {
                in_word = true;
                while let Some(c) = chars.next() {
                    match c {
                        '"' => break,
                        '\\' => {
                            if let Some(&n) = chars.peek()
                                && matches!(n, '"' | '\\' | '$' | '`')
                            {
                                cur.push(n);
                                chars.next();
                                continue;
                            }
                            cur.push('\\');
                        }
                        _ => cur.push(c),
                    }
                }
            }
            '\\' => {
                in_word = true;
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            }
            c if c.is_whitespace() => {
                if in_word {
                    words.push(std::mem::take(&mut cur));
                    in_word = false;
                }
            }
            c => {
                in_word = true;
                cur.push(c);
            }
        }
    }
    if in_word {
        words.push(cur);
    }
    words
}

/// Splits `key [=] values...`.
fn split_directive(t: &str) -> (String, Vec<String>) {
    let end = t
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(t.len());
    let key = t[..end].to_ascii_lowercase();
    let mut rest = t[end..].trim_start();
    if let Some(r) = rest.strip_prefix('=') {
        rest = r.trim_start();
    }
    (key, split_words(rest))
}

enum Note {
    Info(String),
    Warn(String),
}

enum Problem {
    Unknown,
    Bad(String),
}

/// Parses a number the way strtoul(3) with base 0 does: decimal, 0x hex or
/// leading-zero octal, and nothing after it.
pub fn parse_number(s: &str) -> Option<u64> {
    if let Some(h) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        u64::from_str_radix(h, 16).ok()
    } else if s.len() > 1 && s.starts_with('0') {
        u64::from_str_radix(&s[1..], 8).ok()
    } else {
        s.parse().ok()
    }
}

/// Parses a size: a number with an optional k, M or G suffix.
pub fn parse_size(s: &str) -> Option<u64> {
    let (num, mult) = match s.chars().last()? {
        'k' | 'K' => (&s[..s.len() - 1], 1024u64),
        'M' | 'm' => (&s[..s.len() - 1], 1024 * 1024),
        'G' | 'g' => (&s[..s.len() - 1], 1024 * 1024 * 1024),
        _ => (s, 1),
    };
    if num.is_empty() {
        return None;
    }
    let n: u64 = if mult == 1 {
        parse_number(num)?
    } else {
        // Sizes with a unit may have a fraction, e.g. 1.5M.
        let f: f64 = num.parse().ok()?;
        if f.is_nan() || f < 0.0 {
            return None;
        }
        return Some((f * mult as f64) as u64);
    };
    Some(n)
}

fn parse_mode(s: &str) -> Option<u32> {
    if !s.chars().all(|c| c.is_digit(8)) || s.len() > 4 {
        return None;
    }
    u32::from_str_radix(s, 8).ok()
}

fn parse_create(args: &[String], what: &str) -> Result<CreateSpec, Problem> {
    let mut spec = CreateSpec::default();
    let mut it = args.iter().peekable();
    if let Some(first) = it.peek()
        && first.chars().all(|c| c.is_ascii_digit())
    {
        spec.mode = Some(
            parse_mode(first)
                .ok_or_else(|| Problem::Bad(format!("unknown unix mode {first} for {what}")))?,
        );
        it.next();
    }
    spec.owner = it.next().cloned();
    spec.group = it.next().cloned();
    if it.next().is_some() {
        return Err(Problem::Bad(format!("extra arguments for {what}")));
    }
    Ok(spec)
}

fn default_ext(cmd: &str) -> Option<&'static str> {
    let base = Path::new(cmd)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    Some(match base.as_str() {
        "gzip" | "pigz" => ".gz",
        "bzip2" | "pbzip2" | "lbzip2" => ".bz2",
        "xz" | "pxz" => ".xz",
        "zstd" | "pzstd" => ".zst",
        "lz4" => ".lz4",
        "lzip" | "plzip" => ".lz",
        "lzma" => ".lzma",
        "compress" => ".Z",
        _ => return None,
    })
}

fn one<'a>(key: &str, args: &'a [String]) -> Result<&'a str, Problem> {
    match args.first() {
        Some(a) => Ok(a),
        None => Err(Problem::Bad(format!("{key} needs an argument"))),
    }
}

/// Applies one directive to `opts`.
fn apply(
    opts: &mut Options,
    taboo: &mut Vec<String>,
    key: &str,
    args: &[String],
    in_block: bool,
) -> Result<Vec<Note>, Problem> {
    let mut notes = Vec::new();
    let size_arg = |args: &[String]| -> Result<u64, Problem> {
        let a = one(key, args)?;
        parse_size(a).ok_or_else(|| Problem::Bad(format!("unknown unit '{a}'")))
    };
    match key {
        "hourly" => opts.criterion = Criterion::Hourly,
        "daily" => opts.criterion = Criterion::Daily,
        "weekly" => {
            let day = match args.first() {
                None => 0,
                Some(a) => match a.parse::<u32>() {
                    Ok(d) if d <= 7 => d,
                    _ => return Err(Problem::Bad(format!("bad weekly directive '{a}'"))),
                },
            };
            opts.criterion = Criterion::Weekly(day);
        }
        "monthly" => opts.criterion = Criterion::Monthly,
        "yearly" => opts.criterion = Criterion::Yearly,
        "size" => {
            opts.size = size_arg(args)?;
            opts.criterion = Criterion::Size;
        }
        "minsize" => opts.min_size = Some(size_arg(args)?),
        "maxsize" => opts.max_size = Some(size_arg(args)?),
        "rotate" => {
            let a = one(key, args)?;
            let n: i64 = match a.strip_prefix('-') {
                Some(r) => parse_number(r).map(|v| -(v as i64)),
                None => parse_number(a).map(|v| v as i64),
            }
            .filter(|n| *n >= -1)
            .ok_or_else(|| Problem::Bad(format!("bad rotation count '{a}'")))?;
            opts.rotate = n;
        }
        "start" => {
            let a = one(key, args)?;
            opts.start =
                parse_number(a).ok_or_else(|| Problem::Bad(format!("bad start count '{a}'")))?;
        }
        "maxage" | "minage" => {
            let a = one(key, args)?;
            let n = parse_number(a).ok_or_else(|| Problem::Bad(format!("bad {key} '{a}'")))?;
            if key == "maxage" {
                opts.max_age = Some(n);
            } else {
                opts.min_age = Some(n);
            }
        }
        "missingok" => opts.missing_ok = true,
        "nomissingok" => opts.missing_ok = false,
        "ifempty" => opts.if_empty = true,
        "notifempty" => opts.if_empty = false,
        "compress" => opts.compress = true,
        "nocompress" => opts.compress = false,
        "delaycompress" => opts.delay_compress = true,
        "nodelaycompress" => opts.delay_compress = false,
        "compresscmd" => {
            let cmd = one(key, args)?.to_string();
            notes.push(Note::Info(format!("compress_prog is now {cmd}")));
            if let Some(ext) = default_ext(&cmd)
                && ext != opts.compress_ext
            {
                opts.compress_ext = ext.to_string();
                notes.push(Note::Info(format!("compress_ext was changed to {ext}")));
            }
            opts.compress_options = String::new();
            opts.compress_cmd = cmd;
        }
        "uncompresscmd" => opts.uncompress_cmd = one(key, args)?.to_string(),
        "compressext" => opts.compress_ext = one(key, args)?.to_string(),
        "compressoptions" => opts.compress_options = args.join(" "),
        "copy" => opts.copy = true,
        "nocopy" => opts.copy = false,
        "copytruncate" => {
            opts.copy_truncate = true;
            opts.rename_copy = false;
        }
        "nocopytruncate" => opts.copy_truncate = false,
        "renamecopy" => {
            opts.rename_copy = true;
            opts.copy_truncate = false;
        }
        "norenamecopy" => opts.rename_copy = false,
        "create" => opts.create = Some(parse_create(args, "create")?),
        "nocreate" => opts.create = None,
        "createolddir" => {
            let mut spec = parse_create(args, "createolddir")?;
            spec.mode.get_or_insert(0o755);
            opts.create_olddir = Some(spec);
        }
        "nocreateolddir" => opts.create_olddir = None,
        "olddir" => {
            let dir = one(key, args)?.to_string();
            notes.push(Note::Info(format!("olddir is now {dir}")));
            opts.olddir = Some(dir);
        }
        "noolddir" => opts.olddir = None,
        "dateext" => opts.dateext = true,
        "nodateext" => opts.dateext = false,
        "dateformat" => {
            let f = one(key, args)?;
            if let Some(bad) = bad_date_spec(f) {
                return Err(Problem::Bad(format!(
                    "bad dateformat '{f}': %{bad} is not allowed"
                )));
            }
            opts.date_format = Some(f.to_string());
        }
        "dateyesterday" => opts.date_yesterday = true,
        "datehourago" => opts.date_hour_ago = true,
        "extension" => opts.extension = Some(one(key, args)?.to_string()),
        "addextension" => opts.add_extension = Some(one(key, args)?.to_string()),
        "shred" => opts.shred = true,
        "noshred" => opts.shred = false,
        "shredcycles" => {
            let a = one(key, args)?;
            let n = parse_number(a)
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(|| Problem::Bad(format!("bad shred cycles '{a}'")))?;
            opts.shred_cycles = Some(n);
        }
        "su" => {
            let user = one(key, args)?.to_string();
            if args.len() > 2 {
                return Err(Problem::Bad("extra arguments for su".into()));
            }
            opts.su = Some((user, args.get(1).cloned()));
        }
        "sharedscripts" => opts.shared_scripts = true,
        "nosharedscripts" => opts.shared_scripts = false,
        "mail" => {
            opts.mail = Some(one(key, args)?.to_string());
            notes.push(Note::Warn(
                "mail is not supported; old logs are removed without mailing them".into(),
            ));
        }
        "nomail" => opts.mail = None,
        "mailfirst" => opts.mail_first = true,
        "maillast" => opts.mail_first = false,
        "allowhardlink" => opts.allow_hardlink = true,
        "noallowhardlink" => opts.allow_hardlink = false,
        "ignoreduplicates" => opts.ignore_duplicates = true,
        "tabooext" | "taboopat" => {
            if in_block {
                return Err(Problem::Bad(format!(
                    "{key} not allowed inside a log file definition"
                )));
            }
            let mut items: Vec<String> = args
                .iter()
                .flat_map(|a| a.split(','))
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from)
                .collect();
            let add = match items.first() {
                Some(f) if f == "+" => {
                    items.remove(0);
                    true
                }
                Some(f) if f.starts_with('+') => {
                    items[0] = f[1..].to_string();
                    true
                }
                _ => false,
            };
            if !add {
                taboo.clear();
            }
            for it in items {
                taboo.push(if key == "tabooext" {
                    format!("*{it}")
                } else {
                    it
                });
            }
        }
        _ => return Err(Problem::Unknown),
    }
    Ok(notes)
}

/// The first specifier in a `dateformat` that logrotate does not allow.
fn bad_date_spec(f: &str) -> Option<char> {
    let mut chars = f.chars();
    while let Some(c) = chars.next() {
        if c == '%' {
            match chars.next() {
                Some('Y' | 'm' | 'd' | 'H' | 'M' | 'S' | 'V' | 's' | 'z' | '%') => {}
                Some(o) => return Some(o),
                None => return Some('%'),
            }
        }
    }
    None
}

/// Parses config text into a [`Config`], as if it were one file.
pub fn parse(name: &str, text: &str) -> Config {
    let mut r = Reader::new();
    r.parse_str(name, text);
    r.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn errors(c: &Config) -> Vec<String> {
        c.messages
            .iter()
            .filter(|m| m.level == Level::Error)
            .map(|m| m.text.clone())
            .collect()
    }

    fn warnings(c: &Config) -> Vec<String> {
        c.messages
            .iter()
            .filter(|m| m.level == Level::Warning)
            .map(|m| m.text.clone())
            .collect()
    }

    #[test]
    fn globals_and_blocks() {
        let c = parse(
            "test.conf",
            "# comment\nweekly\nrotate 4\ncreate\n\n/tmp/x.log {\n  daily\n  rotate 7\n}\n/tmp/y.log {\n}\n",
        );
        assert!(!c.has_errors(), "{:?}", c.messages);
        assert_eq!(c.entries.len(), 2);
        let x = &c.entries[0].opts;
        assert_eq!(x.criterion, Criterion::Daily);
        assert_eq!(x.rotate, 7);
        assert_eq!(x.create, Some(CreateSpec::default()));
        let y = &c.entries[1].opts;
        assert_eq!(y.criterion, Criterion::Weekly(0));
        assert_eq!(y.rotate, 4);
        assert_eq!(c.entries[1].line, 10);
    }

    #[test]
    fn defaults() {
        let o = Options::default();
        assert_eq!(o.criterion, Criterion::Size);
        assert_eq!(o.size, 1048576);
        assert_eq!(o.rotate, 0);
        assert!(o.if_empty);
        assert_eq!(o.date_format(), "-%Y%m%d");
        assert_eq!(o.ext(), "");
    }

    #[test]
    fn quoting_and_multiple_patterns() {
        let c = parse(
            "q",
            "\"/tmp/a b.log\" '/tmp/c.log' /tmp/d\\ e.log /tmp/f.log {\n}\n",
        );
        let files: Vec<_> = c.entries[0]
            .files
            .iter()
            .map(|p| p.display().to_string())
            .collect();
        assert_eq!(
            files,
            ["/tmp/a b.log", "/tmp/c.log", "/tmp/d e.log", "/tmp/f.log"]
        );
        assert_eq!(
            c.entries[0].pattern,
            "\"/tmp/a b.log\" '/tmp/c.log' /tmp/d\\ e.log /tmp/f.log"
        );
    }

    #[test]
    fn brace_on_next_line_and_empty_block() {
        let c = parse(
            "b",
            "/tmp/boot.log\n{\n  missingok\n}\n/tmp/z.log {}\n/tmp/a\n/tmp/b {\n}\n/tmp/c\n/tmp/d\n{\n}\n",
        );
        assert_eq!(c.entries[2].pattern, "/tmp/a\n/tmp/b");
        assert_eq!(c.entries[2].files.len(), 2);
        assert_eq!(c.entries[3].pattern, "/tmp/c\n/tmp/d");
        assert_eq!(c.entries.len(), 4);
        assert!(c.entries[0].opts.missing_ok);
        assert_eq!(c.entries[0].pattern, "/tmp/boot.log");
        assert_eq!(c.entries[1].pattern, "/tmp/z.log");
    }

    #[test]
    fn directive_after_brace() {
        let c = parse("b", "/tmp/a.log { rotate 3\n}\n");
        assert_eq!(c.entries[0].opts.rotate, 3);
    }

    #[test]
    fn indented_closing_brace() {
        let c = parse("b", "/tmp/a.log {\n     rotate 12\n     }\n");
        assert_eq!(c.entries.len(), 1);
        assert_eq!(c.entries[0].opts.rotate, 12);
    }

    #[test]
    fn scripts() {
        let c = parse(
            "s",
            "/tmp/a.log {\n  sharedscripts\n  postrotate\n    kill -HUP 1 \\\n      || true\n  endscript\n  prerotate\n  echo pre\n  endscript\n  firstaction\n  endscript\n  lastaction\n  echo last\n  endscript\n  preremove\n  echo rm\n  endscript\n}\n",
        );
        let o = &c.entries[0].opts;
        assert!(o.shared_scripts);
        assert_eq!(
            o.postrotate.as_deref(),
            Some("    kill -HUP 1 \\\n      || true")
        );
        assert_eq!(o.prerotate.as_deref(), Some("  echo pre"));
        assert_eq!(o.firstaction.as_deref(), Some(""));
        assert_eq!(o.lastaction.as_deref(), Some("  echo last"));
        assert_eq!(o.preremove.as_deref(), Some("  echo rm"));
    }

    #[test]
    fn script_errors() {
        let c = parse("s", "postrotate\necho\nendscript\n");
        assert_eq!(errors(&c).len(), 1);
        let c = parse("s", "/tmp/a {\npostrotate\necho\n}\n");
        assert_eq!(
            errors(&c),
            ["s:prerotate, postrotate or preremove without endscript"]
        );
        assert!(c.entries.is_empty());
        let c = parse("s", "endscript\n");
        assert!(c.has_errors());
    }

    #[test]
    fn values_with_equals() {
        let c = parse("e", "/tmp/a {\n rotate = 5\n size=10k\n}\n");
        assert_eq!(c.entries[0].opts.rotate, 5);
        assert_eq!(c.entries[0].opts.size, 10240);
    }

    #[test]
    fn sizes() {
        assert_eq!(parse_size("100"), Some(100));
        assert_eq!(parse_size("100k"), Some(102400));
        assert_eq!(parse_size("100K"), Some(102400));
        assert_eq!(parse_size("2M"), Some(2 * 1024 * 1024));
        assert_eq!(parse_size("1G"), Some(1024 * 1024 * 1024));
        assert_eq!(parse_size("1.5M"), Some(1572864));
        assert_eq!(parse_size("0x10"), Some(16));
        assert_eq!(parse_size("010"), Some(8));
        assert_eq!(parse_size("k"), None);
        assert_eq!(parse_size("10x"), None);
        assert_eq!(parse_size(""), None);
        assert_eq!(parse_size("-1k"), None);
    }

    #[test]
    fn size_and_time_criteria_last_wins() {
        let c = parse(
            "s",
            "/tmp/a {\n daily\n size 1M\n}\n/tmp/b {\n size 1M\n weekly 3\n}\n",
        );
        assert_eq!(c.entries[0].opts.criterion, Criterion::Size);
        assert_eq!(c.entries[1].opts.criterion, Criterion::Weekly(3));
        assert_eq!(c.entries[1].opts.size, 1048576);
    }

    #[test]
    fn frequencies() {
        let c = parse(
            "f",
            "/tmp/a {\nhourly\n}\n/tmp/b {\nmonthly\n}\n/tmp/c {\nyearly\n}\n/tmp/d {\nweekly 7\n}\n",
        );
        let crit: Vec<_> = c.entries.iter().map(|e| e.opts.criterion).collect();
        assert_eq!(
            crit,
            [
                Criterion::Hourly,
                Criterion::Monthly,
                Criterion::Yearly,
                Criterion::Weekly(7)
            ]
        );
        assert_eq!(c.entries[0].opts.date_format(), "-%Y%m%d%H");
        let c = parse("f", "/tmp/a {\nweekly 8\n}\n");
        assert!(c.has_errors());
    }

    #[test]
    fn bad_values_skip_the_block() {
        let c = parse(
            "c4",
            "/tmp/x.log {\n daily\n rotate abc\n}\n/tmp/y.log {\n}\n",
        );
        assert_eq!(
            errors(&c),
            [
                "c4:3 bad rotation count 'abc'",
                "found error in /tmp/x.log, skipping"
            ]
        );
        assert_eq!(c.entries.len(), 1);
        for bad in [
            "size",
            "size abc",
            "start x",
            "maxage x",
            "create 999",
            "create 0644 a b c",
            "shredcycles x",
            "dateformat -%Y%j",
            "su a b c",
            "rotate -2",
        ] {
            let c = parse("b", &format!("/tmp/a {{\n{bad}\n}}\n"));
            assert!(c.has_errors(), "{bad}");
            assert!(c.entries.is_empty(), "{bad}");
        }
    }

    #[test]
    fn unknown_option_warns() {
        let c = parse("c2", "bogus 3\n/tmp/x.log {\n daily\n frob\n}\n");
        assert_eq!(
            warnings(&c),
            [
                "c2:1 unknown option 'bogus' -- ignoring line",
                "c2:4 unknown option 'frob' -- ignoring line"
            ]
        );
        assert!(!c.has_errors());
        assert_eq!(c.entries.len(), 1);
    }

    #[test]
    fn mail_warns() {
        let c = parse("m", "/tmp/x.log {\n mail root@localhost\n mailfirst\n}\n");
        assert_eq!(warnings(&c).len(), 1);
        assert_eq!(c.entries[0].opts.mail.as_deref(), Some("root@localhost"));
        assert!(c.entries[0].opts.mail_first);
        let c = parse("m", "/tmp/x.log {\n nomail\n maillast\n}\n");
        assert!(warnings(&c).is_empty());
    }

    #[test]
    fn duplicates() {
        let c = parse("c5", "/tmp/x.log {\n daily\n}\n/tmp/x.log {\n weekly\n}\n");
        assert_eq!(errors(&c), ["c5:4 duplicate log entry for /tmp/x.log"]);
        let c = parse(
            "c5",
            "/tmp/x.log {\n ignoreduplicates\n}\n/tmp/x.log /tmp/y.log {\n}\n",
        );
        assert!(!c.has_errors());
        assert_eq!(c.entries[1].files, [PathBuf::from("/tmp/y.log")]);
        let c = parse(
            "c5",
            "/tmp/x.log {\n}\n/tmp/w.log /tmp/x.log /tmp/y.log {\n}\n",
        );
        assert!(c.has_errors());
        assert!(c.entries[1].files.is_empty());
    }

    #[test]
    fn create_variants() {
        let c = parse(
            "c",
            "/tmp/a {\ncreate 0640 root adm\n}\n/tmp/b {\ncreate root adm\n}\n/tmp/c {\ncreate 600\n}\n/tmp/d {\ncreate\nnocreate\n}\n",
        );
        assert_eq!(
            c.entries[0].opts.create,
            Some(CreateSpec {
                mode: Some(0o640),
                owner: Some("root".into()),
                group: Some("adm".into())
            })
        );
        assert_eq!(
            c.entries[1].opts.create,
            Some(CreateSpec {
                mode: None,
                owner: Some("root".into()),
                group: Some("adm".into())
            })
        );
        assert_eq!(c.entries[2].opts.create.as_ref().unwrap().mode, Some(0o600));
        assert_eq!(c.entries[3].opts.create, None);
    }

    #[test]
    fn compression_directives() {
        let c = parse(
            "c",
            "compress\ncompresscmd /usr/bin/xz\n/tmp/a {\n delaycompress\n}\n/tmp/b {\n compresscmd bzip2\n compressext .bzip\n compressoptions -9 -q\n uncompresscmd bunzip2\n nodelaycompress\n}\n/tmp/c {\n compresscmd mytool\n nocompress\n}\n",
        );
        let a = &c.entries[0].opts;
        assert!(a.compress && a.delay_compress);
        assert_eq!(a.compress_cmd, "/usr/bin/xz");
        assert_eq!(a.compress_ext, ".xz");
        assert_eq!(a.compress_options, "");
        assert_eq!(a.ext(), ".xz");
        let b = &c.entries[1].opts;
        assert_eq!(b.compress_ext, ".bzip");
        assert_eq!(b.compress_options, "-9 -q");
        assert_eq!(b.uncompress_cmd, "bunzip2");
        assert!(!b.delay_compress);
        let cc = &c.entries[2].opts;
        assert_eq!(cc.compress_ext, ".xz");
        assert_eq!(cc.ext(), "");
        assert!(
            c.messages
                .iter()
                .any(|m| m.text == "compress_ext was changed to .bz2")
        );
    }

    #[test]
    fn copy_and_rename_directives() {
        let c = parse(
            "c",
            "/tmp/a {\ncopy\ncopytruncate\n}\n/tmp/b {\ncopytruncate\nrenamecopy\nnocopy\n}\n/tmp/c {\nrenamecopy\ncopytruncate\nnocopytruncate\nnorenamecopy\n}\n",
        );
        let a = &c.entries[0].opts;
        assert!(a.copy && a.copy_truncate);
        let b = &c.entries[1].opts;
        assert!(!b.copy_truncate && b.rename_copy && !b.copy);
        let cc = &c.entries[2].opts;
        assert!(!cc.copy_truncate && !cc.rename_copy);
    }

    #[test]
    fn date_directives() {
        let c = parse(
            "d",
            "/tmp/a {\ndateext\ndateformat -%Y-%m-%d_%s\ndateyesterday\ndatehourago\nextension .log\naddextension .txt\nstart 0\n}\n/tmp/b {\ndateext\nnodateext\n}\n",
        );
        let a = &c.entries[0].opts;
        assert!(a.dateext && a.date_yesterday && a.date_hour_ago);
        assert_eq!(a.date_format(), "-%Y-%m-%d_%s");
        assert_eq!(a.extension.as_deref(), Some(".log"));
        assert_eq!(a.add_extension.as_deref(), Some(".txt"));
        assert_eq!(a.start, 0);
        assert!(!c.entries[1].opts.dateext);
    }

    #[test]
    fn misc_directives() {
        let c = parse(
            "m",
            "/tmp/a {\nmissingok\nnotifempty\nshred\nshredcycles 3\nsu www-data adm\nminage 2\nmaxage 30\nminsize 1k\nmaxsize 1M\nallowhardlink\ncreateolddir 0700 root\nolddir /tmp\nnoolddir\nrotate -1\n}\n/tmp/b {\nnomissingok\nifempty\nnoshred\nsu nobody\nnoallowhardlink\ncreateolddir\nnocreateolddir\nnosharedscripts\n}\n",
        );
        assert!(!c.has_errors(), "{:?}", c.messages);
        let a = &c.entries[0].opts;
        assert!(a.missing_ok && !a.if_empty && a.shred && a.allow_hardlink);
        assert_eq!(a.shred_cycles, Some(3));
        assert_eq!(a.su, Some(("www-data".into(), Some("adm".into()))));
        assert_eq!((a.min_age, a.max_age), (Some(2), Some(30)));
        assert_eq!((a.min_size, a.max_size), (Some(1024), Some(1048576)));
        assert_eq!(a.create_olddir.as_ref().unwrap().mode, Some(0o700));
        assert_eq!(a.olddir, None);
        assert_eq!(a.rotate, -1);
        let b = &c.entries[1].opts;
        assert!(!b.missing_ok && b.if_empty && !b.shred && !b.allow_hardlink);
        assert_eq!(b.su, Some(("nobody".into(), None)));
        assert_eq!(b.create_olddir, None);
    }

    #[test]
    fn taboo_lists() {
        let mut r = Reader::new();
        r.parse_str("t", "tabooext + .foo, .bar\ntaboopat +*.x\n");
        assert!(r.taboo.contains(&"*.foo".to_string()));
        assert!(r.taboo.contains(&"*.bar".to_string()));
        assert!(r.taboo.contains(&"*.x".to_string()));
        assert!(r.taboo.contains(&"*.dpkg-old".to_string()));
        r.parse_str("t", "tabooext .only\n");
        assert_eq!(r.taboo, ["*.only"]);
        r.parse_str("t", "taboopat a* b*\n");
        assert_eq!(r.taboo, ["a*", "b*"]);
        r.parse_str("t", "/tmp/a {\ntabooext .x\n}\n");
        assert!(r.finish().has_errors());
    }

    #[test]
    fn numbers() {
        assert_eq!(parse_number("10"), Some(10));
        assert_eq!(parse_number("0x1f"), Some(31));
        assert_eq!(parse_number("017"), Some(15));
        assert_eq!(parse_number("0"), Some(0));
        assert_eq!(parse_number("08"), None);
        assert_eq!(parse_number("1a"), None);
    }

    #[test]
    fn word_splitting() {
        assert_eq!(
            split_words("a 'b c' \"d \\\" e\" f\\ g"),
            ["a", "b c", "d \" e", "f g"]
        );
        assert_eq!(split_words("\"a\\nb\""), ["a\\nb"]);
        assert_eq!(split_words("  "), Vec::<String>::new());
        assert_eq!(split_words("''"), [""]);
        assert_eq!(find_open_brace("'a{' \"b{\" c\\{ {"), Some(14));
        assert_eq!(find_open_brace("a"), None);
    }

    #[test]
    fn stray_braces_and_text() {
        let c = parse("x", "}\n");
        assert!(c.has_errors());
        let c = parse("x", "/tmp/a {\n/tmp/b\n}\n");
        assert!(c.has_errors());
        let c = parse("x", "/tmp/a {\n} trailing\n");
        assert_eq!(warnings(&c).len(), 1);
        let c = parse("x", "/tmp/a {} junk\n");
        assert_eq!(warnings(&c).len(), 1);
        let c = parse("x", "/tmp/a\n");
        assert!(c.has_errors());
        let c = parse("x", "{\n}\n");
        assert!(c.has_errors());
    }

    #[test]
    fn missing_close_brace_still_uses_block() {
        let c = parse("c3", "/tmp/x.log {\n daily\n");
        assert!(c.has_errors());
        assert_eq!(c.entries.len(), 1);
    }

    #[test]
    fn home_expansion() {
        let mut r = Reader::new().with_home(Some("/home/u".into()));
        r.parse_str("h", "~/log/*.nomatch {}\n~ {}\n");
        let c = r.finish();
        assert_eq!(c.entries[0].files, [PathBuf::from("/home/u/log/*.nomatch")]);
        assert_eq!(c.entries[1].files, [PathBuf::from("/home/u")]);
    }

    #[test]
    fn include_in_block_is_an_error() {
        let c = parse("i", "/tmp/a {\ninclude /etc\n}\n");
        assert!(c.has_errors());
        assert!(c.entries.is_empty());
        let c = parse("i", "include\n");
        assert!(c.has_errors());
    }

    #[test]
    fn fnmatch_patterns() {
        assert!(fnmatch("*.dpkg-old", "foo.dpkg-old"));
        assert!(fnmatch("*.rhn-cfg-tmp-*", "a.rhn-cfg-tmp-123"));
        assert!(fnmatch("*~", "a~"));
        assert!(!fnmatch("*.bak", "bak"));
        assert!(!fnmatch("[", "x"));
    }

    #[test]
    fn crlf_lines() {
        let c = parse("w", "/tmp/a {\r\n rotate 2\r\n}\r\n");
        assert_eq!(c.entries[0].opts.rotate, 2);
    }
}
