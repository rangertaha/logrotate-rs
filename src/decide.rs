//! Whether a log is due for rotation, from its size, its age, the time of
//! the last rotation and the current time.

use crate::config::{Criterion, Options};
use crate::time::Tm;

/// What the decision was based on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Rotate,
    /// Not due; the reason in logrotate's words.
    Skip(&'static str),
}

/// The facts about one log the decision needs.
#[derive(Clone, Copy, Debug)]
pub struct Facts {
    pub size: u64,
    /// Modification time, epoch seconds.
    pub mtime: i64,
    /// Last rotation, from the state file.
    pub last: Tm,
    pub now: Tm,
    pub now_epoch: i64,
    pub force: bool,
}

/// Whether the time criterion alone says the log is due.
pub fn time_due(criterion: Criterion, last: &Tm, now: &Tm) -> bool {
    let days = now.day_number() - last.day_number();
    match criterion {
        Criterion::Hourly => days != 0 || now.hour != last.hour,
        Criterion::Daily => days != 0,
        Criterion::Weekly(weekday) => {
            if days >= 7 {
                return true;
            }
            if weekday == 7 || days < 1 {
                return false;
            }
            // Due if the configured weekday fell in (last, now].
            i64::from((now.wday + 7 - weekday) % 7) < days
        }
        Criterion::Monthly => now.year != last.year || now.mon != last.mon,
        Criterion::Yearly => now.year != last.year,
        Criterion::Size => false,
    }
}

/// Decides one log.
pub fn decide(opts: &Options, f: &Facts) -> Decision {
    if f.size == 0 && !opts.if_empty {
        return Decision::Skip("log is empty");
    }
    if f.force {
        return Decision::Rotate;
    }
    let due = match opts.criterion {
        Criterion::Size => {
            if f.size >= opts.size {
                true
            } else {
                return Decision::Skip("log size is below the 'size' threshold");
            }
        }
        c => {
            if time_due(c, &f.last, &f.now) {
                if let Some(min) = opts.min_size
                    && f.size < min
                {
                    return Decision::Skip("log size is below the 'minsize' threshold");
                }
                true
            } else if let Some(max) = opts.max_size
                && f.size >= max
            {
                true
            } else {
                return Decision::Skip("log has already been rotated");
            }
        }
    };
    if due
        && let Some(days) = opts.min_age
        && f.now_epoch - f.mtime < days as i64 * 86400
    {
        return Decision::Skip("log is too young");
    }
    Decision::Rotate
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(y: i32, m: u32, d: u32, h: u32) -> Tm {
        Tm::new(y, m, d, h, 30, 0)
    }

    fn facts(size: u64, last: Tm, now: Tm) -> Facts {
        Facts {
            size,
            mtime: 0,
            last,
            now,
            now_epoch: 0,
            force: false,
        }
    }

    fn opts(c: Criterion) -> Options {
        Options {
            criterion: c,
            ..Options::default()
        }
    }

    #[test]
    fn hourly() {
        let o = opts(Criterion::Hourly);
        let now = at(2026, 12, 15, 9);
        assert_eq!(
            decide(&o, &facts(1, at(2026, 12, 15, 9), now)),
            Decision::Skip("log has already been rotated")
        );
        assert_eq!(
            decide(&o, &facts(1, at(2026, 12, 15, 8), now)),
            Decision::Rotate
        );
        assert_eq!(
            decide(&o, &facts(1, at(2026, 12, 14, 9), now)),
            Decision::Rotate
        );
    }

    #[test]
    fn daily() {
        let o = opts(Criterion::Daily);
        let now = at(2026, 12, 15, 0);
        assert_eq!(
            decide(&o, &facts(1, at(2026, 12, 15, 0), now)),
            Decision::Skip("log has already been rotated")
        );
        assert_eq!(
            decide(&o, &facts(1, at(2026, 12, 14, 23), now)),
            Decision::Rotate
        );
        // Same day of year, different year.
        assert_eq!(
            decide(&o, &facts(1, at(2025, 12, 15, 0), now)),
            Decision::Rotate
        );
    }

    #[test]
    fn weekly_on_sunday() {
        let o = opts(Criterion::Weekly(0));
        // 2026-12-13 is a Sunday, 2026-12-12 a Saturday.
        let sun = at(2026, 12, 13, 6);
        assert_eq!(sun.wday, 0);
        assert_eq!(
            decide(&o, &facts(1, at(2026, 12, 12, 6), sun)),
            Decision::Rotate
        );
        let mon = at(2026, 12, 14, 6);
        assert_eq!(
            decide(&o, &facts(1, sun, mon)),
            Decision::Skip("log has already been rotated")
        );
        // Saturday to Monday crosses a Sunday.
        assert_eq!(
            decide(&o, &facts(1, at(2026, 12, 12, 6), mon)),
            Decision::Rotate
        );
        // Monday to the next Saturday does not.
        let sat = at(2026, 12, 19, 6);
        assert_eq!(
            decide(&o, &facts(1, mon, sat)),
            Decision::Skip("log has already been rotated")
        );
        // A week or more always rotates.
        assert_eq!(
            decide(&o, &facts(1, mon, at(2026, 12, 21, 6))),
            Decision::Rotate
        );
    }

    #[test]
    fn weekly_other_days() {
        // Wednesday is 3. From Monday 14th to Wednesday 16th.
        let o = opts(Criterion::Weekly(3));
        assert_eq!(
            decide(&o, &facts(1, at(2026, 12, 14, 0), at(2026, 12, 16, 0))),
            Decision::Rotate
        );
        assert_eq!(
            decide(&o, &facts(1, at(2026, 12, 14, 0), at(2026, 12, 15, 0))),
            Decision::Skip("log has already been rotated")
        );
        // weekly 7 means every 7 days.
        let o = opts(Criterion::Weekly(7));
        assert_eq!(
            decide(&o, &facts(1, at(2026, 12, 9, 23), at(2026, 12, 15, 0))),
            Decision::Skip("log has already been rotated")
        );
        assert_eq!(
            decide(&o, &facts(1, at(2026, 12, 8, 23), at(2026, 12, 15, 0))),
            Decision::Rotate
        );
    }

    #[test]
    fn monthly_and_yearly() {
        let m = opts(Criterion::Monthly);
        let y = opts(Criterion::Yearly);
        let now = at(2026, 12, 1, 0);
        assert_eq!(
            decide(&m, &facts(1, at(2026, 11, 30, 0), now)),
            Decision::Rotate
        );
        assert_eq!(
            decide(&m, &facts(1, at(2026, 12, 1, 0), at(2026, 12, 31, 0))),
            Decision::Skip("log has already been rotated")
        );
        assert_eq!(
            decide(&m, &facts(1, at(2025, 12, 1, 0), now)),
            Decision::Rotate
        );
        assert_eq!(
            decide(&y, &facts(1, at(2026, 1, 1, 0), now)),
            Decision::Skip("log has already been rotated")
        );
        assert_eq!(
            decide(&y, &facts(1, at(2025, 12, 31, 0), at(2026, 1, 1, 0))),
            Decision::Rotate
        );
    }

    #[test]
    fn size_criterion() {
        let mut o = opts(Criterion::Size);
        o.size = 100;
        let t = at(2026, 12, 15, 0);
        assert_eq!(decide(&o, &facts(100, t, t)), Decision::Rotate);
        assert_eq!(
            decide(&o, &facts(99, t, t)),
            Decision::Skip("log size is below the 'size' threshold")
        );
    }

    #[test]
    fn minsize_and_maxsize() {
        let mut o = opts(Criterion::Daily);
        o.min_size = Some(1000);
        o.max_size = Some(5000);
        let now = at(2026, 12, 15, 0);
        let yesterday = at(2026, 12, 14, 0);
        assert_eq!(
            decide(&o, &facts(999, yesterday, now)),
            Decision::Skip("log size is below the 'minsize' threshold")
        );
        assert_eq!(decide(&o, &facts(1000, yesterday, now)), Decision::Rotate);
        assert_eq!(
            decide(&o, &facts(4999, now, now)),
            Decision::Skip("log has already been rotated")
        );
        assert_eq!(decide(&o, &facts(5000, now, now)), Decision::Rotate);
    }

    #[test]
    fn empty_and_force() {
        let mut o = opts(Criterion::Daily);
        let t = at(2026, 12, 15, 0);
        let mut f = facts(0, t, t);
        f.force = true;
        assert_eq!(decide(&o, &f), Decision::Rotate);
        o.if_empty = false;
        assert_eq!(decide(&o, &f), Decision::Skip("log is empty"));
    }

    #[test]
    fn minage() {
        let mut o = opts(Criterion::Daily);
        o.min_age = Some(2);
        let mut f = facts(10, at(2026, 12, 1, 0), at(2026, 12, 15, 0));
        f.now_epoch = 10 * 86400;
        f.mtime = 9 * 86400;
        assert_eq!(decide(&o, &f), Decision::Skip("log is too young"));
        f.mtime = 7 * 86400;
        assert_eq!(decide(&o, &f), Decision::Rotate);
    }

    #[test]
    fn size_never_time_due() {
        let t = at(2026, 12, 15, 0);
        assert!(!time_due(Criterion::Size, &at(2000, 1, 1, 0), &t));
    }
}
