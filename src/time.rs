//! Calendar time, the clock the rotation decisions read, and the small
//! strftime subset that `dateformat` allows.

use std::time::{SystemTime, UNIX_EPOCH};

/// A broken-down local time, like `struct tm` but with a 1-based month.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tm {
    pub year: i32,
    /// 1 to 12.
    pub mon: u32,
    /// 1 to 31.
    pub mday: u32,
    pub hour: u32,
    pub min: u32,
    pub sec: u32,
    /// 0 is Sunday.
    pub wday: u32,
    /// 0 is January 1st.
    pub yday: u32,
    /// Seconds east of UTC.
    pub gmtoff: i64,
}

impl Tm {
    /// A civil date and time; the weekday and day of the year are derived.
    pub fn new(year: i32, mon: u32, mday: u32, hour: u32, min: u32, sec: u32) -> Tm {
        let days = days_from_civil(year, mon, mday);
        let jan1 = days_from_civil(year, 1, 1);
        Tm {
            year,
            mon,
            mday,
            hour,
            min,
            sec,
            wday: weekday(days),
            yday: (days - jan1) as u32,
            gmtoff: 0,
        }
    }

    /// Days since 1970-01-01 of this date, ignoring the time of day.
    pub fn day_number(&self) -> i64 {
        days_from_civil(self.year, self.mon, self.mday)
    }

    /// The same day at the start of the hour.
    pub fn truncate_hour(&self) -> Tm {
        Tm {
            min: 0,
            sec: 0,
            ..*self
        }
    }
}

/// Where "now" comes from, and how epoch seconds map to local time. The
/// system clock uses the C library; tests use [`FixedClock`].
pub trait Clock {
    fn now(&self) -> i64;
    fn local(&self, t: i64) -> Tm;
}

/// The real clock and time zone.
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0)
    }

    fn local(&self, t: i64) -> Tm {
        // SAFETY: localtime_r only writes to the struct we hand it.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        let tt = t as libc::time_t;
        let ok = unsafe { !libc::localtime_r(&tt, &mut tm).is_null() };
        if !ok {
            return utc(t, 0);
        }
        Tm {
            year: tm.tm_year + 1900,
            mon: (tm.tm_mon + 1) as u32,
            mday: tm.tm_mday as u32,
            hour: tm.tm_hour as u32,
            min: tm.tm_min as u32,
            sec: tm.tm_sec as u32,
            wday: tm.tm_wday as u32,
            yday: tm.tm_yday as u32,
            #[allow(clippy::unnecessary_cast)] // c_long is i32 on 32-bit targets
            gmtoff: tm.tm_gmtoff as i64,
        }
    }
}

/// A clock stopped at one instant, in a zone with a fixed offset from UTC.
#[derive(Clone, Copy, Debug)]
pub struct FixedClock {
    pub now: i64,
    pub offset: i64,
}

impl FixedClock {
    /// A clock showing the given UTC date and time.
    pub fn at(year: i32, mon: u32, mday: u32, hour: u32, min: u32, sec: u32) -> FixedClock {
        let now = days_from_civil(year, mon, mday) * 86400
            + i64::from(hour) * 3600
            + i64::from(min) * 60
            + i64::from(sec);
        FixedClock { now, offset: 0 }
    }
}

impl Clock for FixedClock {
    fn now(&self) -> i64 {
        self.now
    }

    fn local(&self, t: i64) -> Tm {
        utc(t, self.offset)
    }
}

fn utc(t: i64, offset: i64) -> Tm {
    let local = t + offset;
    let days = local.div_euclid(86400);
    let secs = local.rem_euclid(86400);
    let (year, mon, mday) = civil_from_days(days);
    let mut tm = Tm::new(
        year,
        mon,
        mday,
        (secs / 3600) as u32,
        (secs % 3600 / 60) as u32,
        (secs % 60) as u32,
    );
    tm.gmtoff = offset;
    tm
}

/// Days since 1970-01-01 of a proleptic Gregorian date.
pub fn days_from_civil(year: i32, mon: u32, mday: u32) -> i64 {
    let y = i64::from(year) - i64::from(mon <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(mon);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(mday) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// The date of a day number from [`days_from_civil`].
pub fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y as i32, m, d)
}

fn weekday(days: i64) -> u32 {
    // 1970-01-01 was a Thursday.
    (days + 4).rem_euclid(7) as u32
}

fn is_leap(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

/// ISO 8601 week number (strftime's %V).
pub fn iso_week(tm: &Tm) -> u32 {
    let wday = (tm.wday + 6) % 7; // Monday is 0
    let yday = tm.yday as i64;
    let week = (yday - wday as i64 + 10) / 7;
    if week < 1 {
        // The last week of the previous year.
        let prev = tm.year - 1;
        let prev_days = if is_leap(prev) { 366 } else { 365 };
        let jan1 = Tm::new(prev, 1, 1, 0, 0, 0);
        let dec31 = Tm {
            yday: prev_days - 1,
            wday: (jan1.wday + prev_days - 1) % 7,
            ..jan1
        };
        return iso_week(&dec31);
    }
    if week == 53 {
        // Week 53 only exists if Dec 31 falls on a Thursday or later in the
        // week, counted from Monday.
        let days_in_year = if is_leap(tm.year) { 366 } else { 365 };
        let dec31_wday = (wday as i64 + (days_in_year - 1 - yday)) % 7;
        if dec31_wday < 3 {
            return 1;
        }
    }
    week as u32
}

/// Expands the `dateformat` specifiers %Y %m %d %H %M %S %V %s %z and %%.
/// Anything else is copied as is.
pub fn format_date(fmt: &str, tm: &Tm, epoch: i64) -> String {
    let mut out = String::new();
    let mut chars = fmt.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('Y') => out.push_str(&format!("{:04}", tm.year)),
            Some('m') => out.push_str(&format!("{:02}", tm.mon)),
            Some('d') => out.push_str(&format!("{:02}", tm.mday)),
            Some('H') => out.push_str(&format!("{:02}", tm.hour)),
            Some('M') => out.push_str(&format!("{:02}", tm.min)),
            Some('S') => out.push_str(&format!("{:02}", tm.sec)),
            Some('V') => out.push_str(&format!("{:02}", iso_week(tm))),
            Some('s') => out.push_str(&epoch.to_string()),
            Some('z') => {
                let sign = if tm.gmtoff < 0 { '-' } else { '+' };
                let off = tm.gmtoff.abs();
                out.push_str(&format!("{sign}{:02}{:02}", off / 3600, off % 3600 / 60));
            }
            Some('%') => out.push('%'),
            Some(other) => {
                out.push('%');
                out.push(other);
            }
            None => out.push('%'),
        }
    }
    out
}

/// A glob pattern matching any expansion of `fmt`, used to find older
/// dated copies of a log.
pub fn date_glob(fmt: &str) -> String {
    let digits = |n: usize| "[0-9]".repeat(n);
    let mut out = String::new();
    let mut chars = fmt.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push_str(&glob_escape(&c.to_string()));
            continue;
        }
        match chars.next() {
            Some('Y') => out.push_str(&digits(4)),
            Some('m' | 'd' | 'H' | 'M' | 'S' | 'V') => out.push_str(&digits(2)),
            Some('s') => out.push_str(&digits(10)),
            Some('z') => {
                out.push_str("[+-]");
                out.push_str(&digits(4));
            }
            Some('%') => out.push('%'),
            Some(other) => {
                out.push('%');
                out.push_str(&glob_escape(&other.to_string()));
            }
            None => out.push('%'),
        }
    }
    out
}

/// Escapes the glob metacharacters in a literal path part.
pub fn glob_escape(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '*' | '?' | '[' | ']' => {
                out.push('[');
                out.push(c);
                out.push(']');
            }
            _ => out.push(c),
        }
    }
    out
}

/// The state file's time format: `2026-12-15-8:0:0`, no zero padding.
pub fn format_state(tm: &Tm) -> String {
    format!(
        "{}-{}-{}-{}:{}:{}",
        tm.year, tm.mon, tm.mday, tm.hour, tm.min, tm.sec
    )
}

/// Parses `Y-M-D` or `Y-M-D-H:M:S` from the state file.
pub fn parse_state(s: &str) -> Option<Tm> {
    let mut parts = s.splitn(4, '-');
    let year: i32 = parts.next()?.parse().ok()?;
    let mon: u32 = parts.next()?.parse().ok()?;
    let mday: u32 = parts.next()?.parse().ok()?;
    let (hour, min, sec) = match parts.next() {
        None => (0, 0, 0),
        Some(t) => {
            let mut hms = t.split(':');
            let h = hms.next()?.parse().ok()?;
            let m = hms.next()?.parse().ok()?;
            let s = hms.next()?.parse().ok()?;
            if hms.next().is_some() {
                return None;
            }
            (h, m, s)
        }
    };
    if !(1..=12).contains(&mon) || !(1..=31).contains(&mday) || hour > 23 || min > 59 || sec > 60 {
        return None;
    }
    Some(Tm::new(year, mon, mday, hour, min, sec))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_round_trip() {
        for days in [-1000, 0, 1, 365, 10957, 20000, 20437, 30000] {
            let (y, m, d) = civil_from_days(days);
            assert_eq!(days_from_civil(y, m, d), days);
        }
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(civil_from_days(20437), (2025, 12, 15));
        assert_eq!(days_from_civil(2026, 1, 1), 20454);
    }

    #[test]
    fn weekdays() {
        // 2026-12-15 is a Tuesday.
        let tm = Tm::new(2026, 12, 15, 0, 0, 0);
        assert_eq!(tm.wday, 2);
        assert_eq!(tm.yday, 348);
        assert_eq!(Tm::new(2026, 1, 1, 0, 0, 0).yday, 0);
    }

    #[test]
    fn fixed_clock() {
        let c = FixedClock::at(2026, 12, 15, 8, 43, 7);
        let tm = c.local(c.now());
        assert_eq!((tm.year, tm.mon, tm.mday), (2026, 12, 15));
        assert_eq!((tm.hour, tm.min, tm.sec), (8, 43, 7));
        let east = FixedClock {
            offset: 3600 * 20,
            ..c
        };
        assert_eq!(east.local(east.now()).mday, 16);
    }

    #[test]
    fn system_clock_is_sane() {
        let c = SystemClock;
        let tm = c.local(c.now());
        assert!(tm.year >= 2024);
        assert!((1..=12).contains(&tm.mon));
    }

    #[test]
    fn iso_weeks() {
        assert_eq!(iso_week(&Tm::new(2026, 12, 15, 0, 0, 0)), 51);
        assert_eq!(iso_week(&Tm::new(2021, 1, 1, 0, 0, 0)), 53);
        assert_eq!(iso_week(&Tm::new(2024, 12, 30, 0, 0, 0)), 1);
        assert_eq!(iso_week(&Tm::new(2026, 1, 1, 0, 0, 0)), 1);
        assert_eq!(iso_week(&Tm::new(2020, 12, 31, 0, 0, 0)), 53);
        assert_eq!(iso_week(&Tm::new(2023, 1, 1, 0, 0, 0)), 52);
    }

    #[test]
    fn formats() {
        let tm = Tm::new(2026, 3, 5, 7, 8, 9);
        assert_eq!(format_date("-%Y%m%d", &tm, 0), "-20260305");
        assert_eq!(format_date("-%Y%m%d%H", &tm, 0), "-2026030507");
        assert_eq!(format_date("_%H:%M:%S", &tm, 0), "_07:08:09");
        assert_eq!(format_date("-%s", &tm, 1234567890), "-1234567890");
        assert_eq!(format_date("%z%%%q%", &tm, 0), "+0000%%q%");
        let mut west = tm;
        west.gmtoff = -5 * 3600 - 1800;
        assert_eq!(format_date("%z", &west, 0), "-0530");
        assert_eq!(format_date("w%V", &tm, 0), "w10");
    }

    #[test]
    fn globs() {
        assert_eq!(
            date_glob("-%Y%m%d"),
            "-[0-9][0-9][0-9][0-9][0-9][0-9][0-9][0-9]"
        );
        assert_eq!(date_glob("%z"), "[+-][0-9][0-9][0-9][0-9]");
        assert_eq!(date_glob("[%%]%q"), "[[]%[]]%q");
        assert_eq!(date_glob("%s").len(), 50);
        assert_eq!(glob_escape("a*b?"), "a[*]b[?]");
    }

    #[test]
    fn state_times() {
        let tm = parse_state("2026-12-15-8:0:0").unwrap();
        assert_eq!(format_state(&tm), "2026-12-15-8:0:0");
        let tm = parse_state("2026-1-2").unwrap();
        assert_eq!(format_state(&tm), "2026-1-2-0:0:0");
        assert!(parse_state("2026-13-2").is_none());
        assert!(parse_state("2026-1").is_none());
        assert!(parse_state("2026-1-2-3:4").is_none());
        assert!(parse_state("2026-1-2-3:4:5:6").is_none());
        assert!(parse_state("x-1-2").is_none());
        let t = Tm::new(2026, 12, 15, 8, 43, 7).truncate_hour();
        assert_eq!(format_state(&t), "2026-12-15-8:0:0");
    }
}
