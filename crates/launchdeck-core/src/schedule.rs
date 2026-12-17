//! Schedule expressions and their due times (DESIGN §4.2;
//! docs/specs/scheduler.md §4): `every`, `daily`, `weekly`, `monthly` and
//! five-field cron (ADR-029). Parsing and "the next due time after T in time
//! zone Z" are pure functions; the scheduler thread is in `scheduler.rs`.

use std::time::Duration;

use jiff::civil::{Date, DateTime};
use jiff::tz::{AmbiguousOffset, TimeZone};
use jiff::{SignedDuration, Timestamp};

use crate::duration;

/// The shortest `every` interval (docs/specs/scheduler.md §4.2).
pub const MIN_EVERY: Duration = Duration::from_secs(60);

/// `every` is counted from midnight, so it must be shorter than a day
/// (question 33).
pub const MAX_EVERY: Duration = Duration::from_secs(86_400);

/// How far ahead a due time is looked for. 29 February can be eight years
/// away (2096 to 2104).
const SEARCH_DAYS: u32 = 3000;

const FORMS: &str = "write one of: \"every 15m\", \"daily at 09:00, 18:30\", \"weekly mon-fri at 07:00\", \"monthly 1, last at 06:00\" or \"cron 30 23 * * 1-5\"";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Schedule {
    /// Counted from local midnight, in elapsed time.
    Every(Duration),
    Daily(Vec<TimeOfDay>),
    Weekly {
        /// Bit 0 is Monday.
        days: u8,
        times: Vec<TimeOfDay>,
    },
    Monthly {
        days: Vec<MonthDay>,
        times: Vec<TimeOfDay>,
    },
    Cron(Cron),
}

/// A 24-hour clock time. Lists of them are sorted, with no repeats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct TimeOfDay {
    pub hour: u8,
    pub minute: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum MonthDay {
    Day(u8),
    Last,
}

/// A five-field cron expression, already expanded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cron {
    /// Every hour and minute the expression names, in order.
    times: Vec<TimeOfDay>,
    /// Bit `d` is day `d` of the month.
    days: u32,
    /// Bit `m` is month `m`.
    months: u16,
    /// Bit 0 is Sunday.
    weekdays: u8,
    any_day: bool,
    any_weekday: bool,
}

impl Schedule {
    /// Parses an expression, or says what's wrong with it and how to write
    /// one.
    pub fn parse(text: &str) -> Result<Self, String> {
        let lower = text.trim().to_ascii_lowercase();
        let (form, rest) = lower
            .split_once(char::is_whitespace)
            .map_or((lower.as_str(), ""), |(f, r)| (f, r.trim()));
        match form {
            "every" => {
                let interval = duration::parse(rest)?;
                if interval < MIN_EVERY {
                    return Err(format!(
                        "\"{}\" is too often; the shortest interval is \"every 1m\"",
                        text.trim()
                    ));
                }
                if interval >= MAX_EVERY {
                    // Counted from midnight, a day or more would be due at
                    // every midnight whatever its length (question 33).
                    return Err(format!(
                        "\"{}\" is a day or longer; the longest interval is \"every 23h\", and \"daily at 00:00\" runs once a day",
                        text.trim()
                    ));
                }
                Ok(Self::Every(interval))
            }
            "daily" => {
                let times = rest
                    .strip_prefix("at")
                    .filter(|t| t.is_empty() || t.starts_with(char::is_whitespace))
                    .ok_or_else(|| "a daily schedule is \"daily at 09:00\"".to_string())?;
                Ok(Self::Daily(parse_times(times)?))
            }
            "weekly" => {
                let (days, times) = split_at_keyword(rest).ok_or_else(|| {
                    "a weekly schedule is \"weekly mon-fri at 07:00\"".to_string()
                })?;
                Ok(Self::Weekly {
                    days: parse_weekdays(days)?,
                    times: parse_times(times)?,
                })
            }
            "monthly" => {
                let (days, times) = split_at_keyword(rest).ok_or_else(|| {
                    "a monthly schedule is \"monthly 1, 15 at 06:00\"".to_string()
                })?;
                Ok(Self::Monthly {
                    days: parse_month_days(days)?,
                    times: parse_times(times)?,
                })
            }
            "cron" => Ok(Self::Cron(Cron::parse(rest)?)),
            _ => Err(format!("\"{}\" isn't a schedule; {FORMS}", text.trim())),
        }
    }

    /// The first due time strictly after `after`, on the clock of `tz`.
    /// `None` only if nothing is due within about eight years.
    ///
    /// A clock time that doesn't exist on a day (the clocks went forward
    /// over it) is due at the moment they went forward, and one that happens
    /// twice is due the first time (docs/specs/scheduler.md §4.5).
    pub fn next_after(&self, after: Timestamp, tz: &TimeZone) -> Option<Timestamp> {
        let mut date = after.to_zoned_datetime(tz.clone()).datetime().date();
        if let Self::Every(interval) = self {
            return every_after(*interval, after, date, tz);
        }
        for _ in 0..SEARCH_DAYS {
            if self.is_due_on(date) {
                for time in self.times() {
                    let at = date.at(time.hour as i8, time.minute as i8, 0, 0);
                    let due = instant(at, tz)?;
                    if due > after {
                        return Some(due);
                    }
                }
            }
            date = date.tomorrow().ok()?;
        }
        None
    }

    /// The months (1–12) a `monthly` schedule never runs in, because none of
    /// its days exists in them even in a leap year. Empty for other forms.
    pub fn months_skipped(&self) -> Vec<u8> {
        let Self::Monthly { days, .. } = self else {
            return Vec::new();
        };
        let earliest = days
            .iter()
            .map(|d| match d {
                MonthDay::Day(d) => *d,
                MonthDay::Last => 0,
            })
            .min()
            .unwrap_or(0);
        (1..=12).filter(|m| earliest > longest(*m)).collect()
    }

    fn times(&self) -> &[TimeOfDay] {
        match self {
            Self::Every(_) => &[],
            Self::Daily(times) | Self::Weekly { times, .. } | Self::Monthly { times, .. } => times,
            Self::Cron(cron) => &cron.times,
        }
    }

    fn is_due_on(&self, date: Date) -> bool {
        match self {
            Self::Every(_) | Self::Daily(_) => true,
            Self::Weekly { days, .. } => bit(*days, date.weekday().to_monday_zero_offset()),
            Self::Monthly { days, .. } => days.iter().any(|d| match d {
                MonthDay::Day(d) => i16::from(*d) == i16::from(date.day()),
                MonthDay::Last => date.day() == date.days_in_month(),
            }),
            Self::Cron(cron) => cron.is_due_on(date),
        }
    }
}

impl Cron {
    fn parse(text: &str) -> Result<Self, String> {
        const EXAMPLE: &str = "a cron schedule has five fields (minute, hour, day of month, month, day of week), like \"cron 30 23 * * 1-5\"";
        let inner = text.trim();
        let inner = inner
            .strip_prefix('"')
            .and_then(|t| t.strip_suffix('"'))
            .unwrap_or(inner);
        if inner.starts_with('@') {
            return Err(format!(
                "shortcuts like \"{inner}\" aren't supported; {EXAMPLE}"
            ));
        }
        // Names hold `w` (wed) and `l` (jul), so only a lone letter counts.
        let lone_letter = inner
            .split(|c: char| !c.is_ascii_alphabetic())
            .any(|word| word == "l" || word == "w");
        if lone_letter || inner.contains(['#', '?']) {
            return Err(format!(
                "\"L\", \"W\", \"#\" and \"?\" aren't supported in a cron schedule; {EXAMPLE}"
            ));
        }
        let fields: Vec<&str> = inner.split_whitespace().collect();
        if fields.len() == 6 {
            return Err(format!("a seconds field isn't supported; {EXAMPLE}"));
        }
        let [minute, hour, day, month, weekday] = fields[..] else {
            return Err(EXAMPLE.to_string());
        };
        let minutes = field(minute, "minute", 0, 59, &[])?;
        let hours = field(hour, "hour", 0, 23, &[])?;
        let days = field(day, "day of month", 1, 31, &[])?;
        let months = field(month, "month", 1, 12, &MONTHS)?;
        let mut weekdays = field(weekday, "day of week", 0, 7, &WEEKDAYS_FROM_SUNDAY)?;
        if weekdays & (1 << 7) != 0 {
            weekdays = (weekdays & !(1 << 7)) | 1; // 7 is Sunday too
        }
        let cron = Self {
            times: (0..24u8)
                .filter(|h| hours & (1 << h) != 0)
                .flat_map(|hour| {
                    (0..60u8)
                        .filter(move |m| minutes & (1 << m) != 0)
                        .map(move |minute| TimeOfDay { hour, minute })
                })
                .collect(),
            days: days as u32,
            months: months as u16,
            weekdays: weekdays as u8,
            any_day: day.starts_with('*'),
            any_weekday: weekday.starts_with('*'),
        };
        let some_day_exists = (1..=12u8)
            .filter(|m| cron.months & (1 << m) != 0)
            .any(|m| (1..=longest(m)).any(|d| cron.days & (1 << d) != 0));
        if !cron.any_day && cron.any_weekday && !some_day_exists {
            return Err(format!(
                "\"{inner}\" is never due: none of its days exists in its months"
            ));
        }
        Ok(cron)
    }

    /// Standard cron: when day of month and day of week are both restricted,
    /// a day matching either is due.
    fn is_due_on(&self, date: Date) -> bool {
        if !bit(self.months, date.month()) {
            return false;
        }
        let day = bit(self.days, date.day());
        let weekday = bit(self.weekdays, date.weekday().to_sunday_zero_offset());
        match (self.any_day, self.any_weekday) {
            (true, true) => true,
            (true, false) => weekday,
            (false, true) => day,
            (false, false) => day || weekday,
        }
    }
}

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];
const WEEKDAYS_FROM_SUNDAY: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];
const WEEKDAYS_FROM_MONDAY: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];
const WEEKDAY_NAMES: [&str; 7] = [
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
];

fn bit(mask: impl Into<u64>, index: i8) -> bool {
    (0..64).contains(&index) && mask.into() & (1u64 << index) != 0
}

/// The most days month `m` ever has.
fn longest(month: u8) -> u8 {
    match month {
        2 => 29,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Splits `<days> at <times>`.
fn split_at_keyword(text: &str) -> Option<(&str, &str)> {
    match text.find(" at ") {
        Some(i) => Some((&text[..i], &text[i + 4..])),
        None => text.strip_suffix(" at").map(|days| (days, "")),
    }
}

fn parse_times(text: &str) -> Result<Vec<TimeOfDay>, String> {
    let bad = |item: &str| {
        format!(
            "\"{item}\" isn't a time; write 24-hour times like \"09:00\" or \"18:30\", with commas between several"
        )
    };
    let mut times = Vec::new();
    for item in text.split(',').map(str::trim) {
        let (hour, minute) = item.split_once(':').ok_or_else(|| bad(item))?;
        let digits = |t: &str, most: usize| {
            (1..=most).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_digit())
        };
        if !digits(hour, 2) || minute.len() != 2 || !digits(minute, 2) {
            return Err(bad(item));
        }
        let hour: u8 = hour.parse().map_err(|_| bad(item))?;
        let minute: u8 = minute.parse().map_err(|_| bad(item))?;
        if hour > 23 || minute > 59 {
            return Err(bad(item));
        }
        times.push(TimeOfDay { hour, minute });
    }
    times.sort_unstable();
    times.dedup();
    Ok(times)
}

fn parse_weekdays(text: &str) -> Result<u8, String> {
    let bad = |item: &str| {
        format!(
            "\"{item}\" isn't a weekday; write days like \"mon\", \"mon,wed,fri\" or \"mon-fri\""
        )
    };
    let day = |name: &str| {
        WEEKDAYS_FROM_MONDAY
            .iter()
            .position(|d| *d == name)
            .or_else(|| WEEKDAY_NAMES.iter().position(|d| *d == name))
    };
    let mut days = 0u8;
    for item in text.split(',').map(str::trim) {
        match item.split_once('-') {
            None => days |= 1 << day(item).ok_or_else(|| bad(item))?,
            Some((from, to)) => {
                let from = day(from.trim()).ok_or_else(|| bad(item))?;
                let to = day(to.trim()).ok_or_else(|| bad(item))?;
                // "fri-mon" wraps round the weekend.
                let mut d = from;
                loop {
                    days |= 1 << d;
                    if d == to {
                        break;
                    }
                    d = (d + 1) % 7;
                }
            }
        }
    }
    Ok(days)
}

fn parse_month_days(text: &str) -> Result<Vec<MonthDay>, String> {
    let mut days = Vec::new();
    for item in text.split(',').map(str::trim) {
        days.push(match item {
            "last" => MonthDay::Last,
            _ => match item.parse::<u8>() {
                Ok(d @ 1..=31) if item.bytes().all(|b| b.is_ascii_digit()) => MonthDay::Day(d),
                _ => {
                    return Err(format!(
                        "\"{item}\" isn't a day of the month; write 1 to 31 or \"last\", with commas between several"
                    ));
                }
            },
        });
    }
    days.sort_unstable();
    days.dedup();
    Ok(days)
}

/// One cron field as a bit mask: `*`, numbers, names, lists, ranges, steps.
fn field(text: &str, what: &str, min: u8, max: u8, names: &[&str]) -> Result<u64, String> {
    let bad = || {
        format!(
            "\"{text}\" isn't a cron {what}; it takes {min} to {max}, \"*\", lists (1,15), ranges (1-5) and steps (*/10)"
        )
    };
    let value = |t: &str| -> Option<u8> {
        if let Some(i) = names.iter().position(|n| *n == t) {
            // Months count from 1 (jan), weekdays from 0 (sun).
            return Some(i as u8 + if names.len() == 12 { 1 } else { 0 });
        }
        if t.is_empty() || !t.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        t.parse().ok().filter(|v| (min..=max).contains(v))
    };
    let mut mask = 0u64;
    for part in text.split(',') {
        let (range, step) = match part.split_once('/') {
            None => (part, 1),
            Some((range, step)) => (
                range,
                step.parse::<u8>().ok().filter(|s| *s > 0).ok_or_else(bad)?,
            ),
        };
        let (from, to) = if range == "*" {
            (min, max)
        } else if let Some((from, to)) = range.split_once('-') {
            (value(from).ok_or_else(bad)?, value(to).ok_or_else(bad)?)
        } else {
            let from = value(range).ok_or_else(bad)?;
            // "5/15" is 5, 20, 35, …
            (from, if part.contains('/') { max } else { from })
        };
        if from > to {
            return Err(bad());
        }
        for v in (from..=to).step_by(step.into()) {
            mask |= 1u64 << v;
        }
    }
    Ok(mask)
}

/// The instant a clock time names. In a gap it is the moment the clocks went
/// forward; a repeated time is its first occurrence.
fn instant(at: DateTime, tz: &TimeZone) -> Option<Timestamp> {
    let ambiguous = tz.to_ambiguous_timestamp(at);
    if !matches!(ambiguous.offset(), AmbiguousOffset::Gap { .. }) {
        return ambiguous.earlier().ok();
    }
    // `later` reads the time on the old clock, which lands after the jump
    // by as much as `at` is into the gap.
    let later = ambiguous.later().ok()?;
    let just_after = later.checked_add(SignedDuration::from_secs(1)).ok()?;
    let jump = tz
        .preceding(just_after)
        .next()
        .map(|t| t.timestamp())
        .filter(|t| later.duration_since(*t) <= SignedDuration::from_hours(24));
    Some(jump.unwrap_or(later))
}

fn every_after(
    interval: Duration,
    after: Timestamp,
    date: Date,
    tz: &TimeZone,
) -> Option<Timestamp> {
    let midnight = instant(date.at(0, 0, 0, 0), tz)?;
    let next_midnight = instant(date.tomorrow().ok()?.at(0, 0, 0, 0), tz)?;
    let step = i64::try_from(interval.as_secs()).ok()?.max(1);
    let elapsed = after.as_second() - midnight.as_second();
    if elapsed < 0 {
        return Some(midnight);
    }
    let slot = Timestamp::from_second(midnight.as_second() + (elapsed / step + 1) * step).ok()?;
    // The count starts again at midnight. Where a clock change puts the next
    // midnight at or before `after`, the slot itself is the next time.
    Some(if next_midnight > after {
        slot.min(next_midnight)
    } else {
        slot
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ts(text: &str) -> Timestamp {
        text.parse().expect("a timestamp")
    }

    fn new_york() -> TimeZone {
        TimeZone::get("America/New_York").expect("the time zone database has New York")
    }

    fn schedule(text: &str) -> Schedule {
        Schedule::parse(text).unwrap_or_else(|e| panic!("{text}: {e}"))
    }

    /// The due times after `from`, as UTC text.
    fn due(text: &str, from: &str, tz: &TimeZone, count: usize) -> Vec<String> {
        let s = schedule(text);
        let mut at = ts(from);
        (0..count)
            .map(|_| {
                at = s.next_after(at, tz).expect("a due time");
                at.to_string()
            })
            .collect()
    }

    fn t(hour: u8, minute: u8) -> TimeOfDay {
        TimeOfDay { hour, minute }
    }

    #[test]
    fn every_form_parses() {
        assert_eq!(
            schedule("every 15m"),
            Schedule::Every(Duration::from_secs(900))
        );
        assert_eq!(
            schedule("Daily at 18:30, 9:00, 09:00"),
            Schedule::Daily(vec![t(9, 0), t(18, 30)])
        );
        assert_eq!(
            schedule("weekly mon-fri at 07:00"),
            Schedule::Weekly {
                days: 0b001_1111,
                times: vec![t(7, 0)]
            }
        );
        assert_eq!(
            schedule("weekly Saturday, sun at 10:00,22:00"),
            Schedule::Weekly {
                days: 0b110_0000,
                times: vec![t(10, 0), t(22, 0)]
            }
        );
        assert_eq!(
            schedule("weekly fri-mon at 08:00"),
            Schedule::Weekly {
                days: 0b111_0001,
                times: vec![t(8, 0)]
            }
        );
        assert_eq!(
            schedule("monthly last, 15, 1 at 06:00"),
            Schedule::Monthly {
                days: vec![MonthDay::Day(1), MonthDay::Day(15), MonthDay::Last],
                times: vec![t(6, 0)]
            }
        );
        assert_eq!(
            schedule("cron \"30 23 * * 1-5\""),
            schedule("cron 30 23 * * mon-fri")
        );
    }

    #[test]
    fn mistakes_say_how_to_write_it() {
        for (bad, hint) in [
            ("", "write one of"),
            ("hourly", "write one of"),
            ("every", "\"90s\""),
            ("every 30s", "shortest interval"),
            ("every 0", "shortest interval"),
            ("every 1d", "a day or longer"),
            ("every 24h", "a day or longer"),
            ("every 2d", "a day or longer"),
            ("daily at09:00", "daily at 09:00"),
            ("daily 09:00", "daily at 09:00"),
            ("daily at", "isn't a time"),
            ("daily at 9", "isn't a time"),
            ("daily at 24:00", "isn't a time"),
            ("daily at 09:60", "isn't a time"),
            ("daily at 09:5", "isn't a time"),
            ("daily at 09:00,", "isn't a time"),
            ("weekly at 07:00", "weekly mon-fri at 07:00"),
            ("weekly mon", "weekly mon-fri at 07:00"),
            ("weekly mom at 07:00", "isn't a weekday"),
            ("monthly 0 at 06:00", "isn't a day of the month"),
            ("monthly 32 at 06:00", "isn't a day of the month"),
            ("monthly first at 06:00", "isn't a day of the month"),
            ("cron", "five fields"),
            ("cron * * * *", "five fields"),
            ("cron 0 0 * * * *", "seconds field"),
            ("cron @daily", "shortcuts"),
            ("cron 0 0 L * *", "aren't supported"),
            ("cron 0 0 15W * *", "aren't supported"),
            ("cron 0 0 * * 1#2", "aren't supported"),
            ("cron 0 0 ? * 1", "aren't supported"),
            ("cron 60 * * * *", "isn't a cron minute"),
            ("cron * 24 * * *", "isn't a cron hour"),
            ("cron * * 0 * *", "isn't a cron day of month"),
            ("cron * * * 13 *", "isn't a cron month"),
            ("cron * * * * 8", "isn't a cron day of week"),
            ("cron */0 * * * *", "isn't a cron minute"),
            ("cron 5-1 * * * *", "isn't a cron minute"),
            ("cron 1,,2 * * * *", "isn't a cron minute"),
            ("cron 0 0 31 2 *", "never due"),
            ("cron 0 0 30,31 feb *", "never due"),
        ] {
            let error = Schedule::parse(bad).expect_err(bad);
            assert!(error.contains(hint), "{bad}: {error}");
        }
    }

    #[test]
    fn cron_field_forms() {
        let utc = TimeZone::UTC;
        assert_eq!(
            due("cron */20 6 * * *", "2026-01-01T00:00:00Z", &utc, 4),
            [
                "2026-01-01T06:00:00Z",
                "2026-01-01T06:20:00Z",
                "2026-01-01T06:40:00Z",
                "2026-01-02T06:00:00Z"
            ]
        );
        assert_eq!(
            due("cron 5/25 0 1 jan,jul *", "2026-01-01T00:30:00Z", &utc, 3),
            [
                "2026-01-01T00:55:00Z",
                "2026-07-01T00:05:00Z",
                "2026-07-01T00:30:00Z"
            ]
        );
        assert_eq!(
            due("cron 0 9-17/4 * * *", "2026-01-01T10:00:00Z", &utc, 3),
            [
                "2026-01-01T13:00:00Z",
                "2026-01-01T17:00:00Z",
                "2026-01-02T09:00:00Z"
            ]
        );
        // 0 and 7 are both Sunday; 2026-01-04 is one.
        for sunday in ["cron 0 0 * * 0", "cron 0 0 * * 7", "cron 0 0 * * SUN"] {
            assert_eq!(
                due(sunday, "2026-01-01T00:00:00Z", &utc, 2),
                ["2026-01-04T00:00:00Z", "2026-01-11T00:00:00Z"],
                "{sunday}"
            );
        }
        // "jul" and "wed" hold the letters L and W.
        schedule("cron 0 0 * jul wed");
    }

    #[test]
    fn cron_day_of_month_or_day_of_week() {
        // The 15th (a Sunday), or any Friday: 2026-02-06 is a Friday.
        assert_eq!(
            due(
                "cron 0 12 15 * fri",
                "2026-02-01T00:00:00Z",
                &TimeZone::UTC,
                4
            ),
            [
                "2026-02-06T12:00:00Z",
                "2026-02-13T12:00:00Z",
                "2026-02-15T12:00:00Z",
                "2026-02-20T12:00:00Z"
            ]
        );
        // A step on the day field still means "any day" for this rule.
        assert_eq!(
            due(
                "cron 0 12 */1 * fri",
                "2026-02-01T00:00:00Z",
                &TimeZone::UTC,
                2
            ),
            ["2026-02-06T12:00:00Z", "2026-02-13T12:00:00Z"]
        );
    }

    #[test]
    fn a_leap_day_is_found_years_ahead() {
        assert_eq!(
            due("cron 0 0 29 2 *", "2096-03-01T00:00:00Z", &TimeZone::UTC, 1),
            ["2104-02-29T00:00:00Z"]
        );
    }

    #[test]
    fn daily_and_weekly_times() {
        let utc = TimeZone::UTC;
        assert_eq!(
            due("daily at 09:00, 18:30", "2026-06-01T09:00:00Z", &utc, 3),
            [
                "2026-06-01T18:30:00Z",
                "2026-06-02T09:00:00Z",
                "2026-06-02T18:30:00Z"
            ]
        );
        // 2026-06-01 is a Monday.
        assert_eq!(
            due("weekly mon, thu at 07:00", "2026-06-01T07:00:00Z", &utc, 3),
            [
                "2026-06-04T07:00:00Z",
                "2026-06-08T07:00:00Z",
                "2026-06-11T07:00:00Z"
            ]
        );
    }

    #[test]
    fn schedules_follow_the_local_clock() {
        // 09:00 in New York is 14:00 UTC in winter and 13:00 in summer.
        let ny = new_york();
        assert_eq!(
            due("daily at 09:00", "2026-01-15T00:00:00Z", &ny, 1),
            ["2026-01-15T14:00:00Z"]
        );
        assert_eq!(
            due("daily at 09:00", "2026-07-15T00:00:00Z", &ny, 1),
            ["2026-07-15T13:00:00Z"]
        );
    }

    #[test]
    fn month_ends() {
        let utc = TimeZone::UTC;
        // The 31st skips February, April, June…
        assert_eq!(
            due("monthly 31 at 06:00", "2026-01-31T06:00:00Z", &utc, 3),
            [
                "2026-03-31T06:00:00Z",
                "2026-05-31T06:00:00Z",
                "2026-07-31T06:00:00Z"
            ]
        );
        assert_eq!(
            due("monthly last at 06:00", "2026-01-31T06:00:00Z", &utc, 3),
            [
                "2026-02-28T06:00:00Z",
                "2026-03-31T06:00:00Z",
                "2026-04-30T06:00:00Z"
            ]
        );
        assert_eq!(
            due("monthly last at 06:00", "2028-02-01T00:00:00Z", &utc, 1),
            ["2028-02-29T06:00:00Z"]
        );
        // "30, last" on the 30th of a 30-day month is one run, not two.
        assert_eq!(
            due("monthly 30, last at 06:00", "2026-04-01T00:00:00Z", &utc, 2),
            ["2026-04-30T06:00:00Z", "2026-05-30T06:00:00Z"]
        );
        assert_eq!(
            schedule("monthly 31 at 06:00").months_skipped(),
            [2, 4, 6, 9, 11]
        );
        assert_eq!(schedule("monthly 30 at 06:00").months_skipped(), [2]);
        assert_eq!(schedule("monthly 29 at 06:00").months_skipped(), [0u8; 0]);
        assert_eq!(
            schedule("monthly 31, last at 06:00").months_skipped(),
            [0u8; 0]
        );
    }

    #[test]
    fn a_time_the_clocks_skip_is_due_when_they_go_forward_once() {
        // New York, 2026-03-08: 02:00 EST becomes 03:00 EDT at 07:00 UTC.
        let ny = new_york();
        assert_eq!(
            due("daily at 02:30", "2026-03-07T12:00:00Z", &ny, 2),
            ["2026-03-08T07:00:00Z", "2026-03-09T06:30:00Z"]
        );
        // Three skipped times, the first exactly where the gap starts: one run.
        assert_eq!(
            due(
                "daily at 02:00, 02:15, 02:45",
                "2026-03-07T12:00:00Z",
                &ny,
                2
            ),
            ["2026-03-08T07:00:00Z", "2026-03-09T06:00:00Z"]
        );
        assert_eq!(
            due("cron */30 2 * * *", "2026-03-07T12:00:00Z", &ny, 2),
            ["2026-03-08T07:00:00Z", "2026-03-09T06:00:00Z"]
        );
        // Times either side of the gap are untouched.
        assert_eq!(
            due("daily at 01:59, 03:00", "2026-03-08T00:00:00Z", &ny, 2),
            ["2026-03-08T06:59:00Z", "2026-03-08T07:00:00Z"]
        );
    }

    #[test]
    fn a_time_the_clocks_repeat_is_due_the_first_time_only() {
        // New York, 2026-11-01: 02:00 EDT becomes 01:00 EST at 06:00 UTC.
        let ny = new_york();
        assert_eq!(
            due("daily at 01:30", "2026-10-31T12:00:00Z", &ny, 2),
            ["2026-11-01T05:30:00Z", "2026-11-02T06:30:00Z"]
        );
        assert_eq!(
            due("cron 30 * * * *", "2026-11-01T04:00:00Z", &ny, 3),
            [
                "2026-11-01T04:30:00Z",
                "2026-11-01T05:30:00Z",
                "2026-11-01T07:30:00Z"
            ]
        );
    }

    #[test]
    fn a_half_hour_clock_change() {
        // Lord Howe Island, 2026-10-04: 02:00 at +10:30 becomes 02:30 at +11,
        // at 15:30 UTC the day before.
        let lord_howe = TimeZone::get("Australia/Lord_Howe").expect("Lord Howe");
        assert_eq!(
            due(
                "daily at 02:15, 02:30",
                "2026-10-03T00:00:00Z",
                &lord_howe,
                3
            ),
            [
                "2026-10-03T15:30:00Z",
                "2026-10-04T15:15:00Z",
                "2026-10-04T15:30:00Z"
            ]
        );
    }

    #[test]
    fn every_counts_from_local_midnight() {
        let utc = TimeZone::UTC;
        assert_eq!(
            due("every 15m", "2026-06-01T10:07:30.5Z", &utc, 3),
            [
                "2026-06-01T10:15:00Z",
                "2026-06-01T10:30:00Z",
                "2026-06-01T10:45:00Z"
            ]
        );
        // On a slot exactly, the next one is a whole interval later.
        assert_eq!(
            due("every 6h", "2026-06-01T06:00:00Z", &utc, 1),
            ["2026-06-01T12:00:00Z"]
        );
        // 7 h doesn't divide a day: 21:00, then midnight again.
        assert_eq!(
            due("every 7h", "2026-06-01T14:00:00Z", &utc, 3),
            [
                "2026-06-01T21:00:00Z",
                "2026-06-02T00:00:00Z",
                "2026-06-02T07:00:00Z"
            ]
        );
        // Midnight in New York is 04:00 UTC in summer.
        assert_eq!(
            due("every 6h", "2026-07-15T00:00:00Z", &new_york(), 2),
            ["2026-07-15T04:00:00Z", "2026-07-15T10:00:00Z"]
        );
    }

    #[test]
    fn every_stays_evenly_spaced_when_the_clocks_change() {
        let ny = new_york();
        // The 25-hour day: a slot every 6 h of elapsed time from midnight
        // (04:00 UTC), then the next midnight (05:00 UTC, now EST).
        assert_eq!(
            due("every 6h", "2026-11-01T04:00:00Z", &ny, 5),
            [
                "2026-11-01T10:00:00Z",
                "2026-11-01T16:00:00Z",
                "2026-11-01T22:00:00Z",
                "2026-11-02T04:00:00Z",
                "2026-11-02T05:00:00Z"
            ]
        );
        // The 23-hour day.
        assert_eq!(
            due("every 6h", "2026-03-08T05:00:00Z", &ny, 4),
            [
                "2026-03-08T11:00:00Z",
                "2026-03-08T17:00:00Z",
                "2026-03-08T23:00:00Z",
                "2026-03-09T04:00:00Z"
            ]
        );
    }
}
