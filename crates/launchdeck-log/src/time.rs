//! The one timestamp formatter for log lines and crash-report names
//! (.claude/rules/ui.md, "One formatter"). UTC, so it needs no platform call
//! and no date crate; every stamp ends in `Z` to say so.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// A calendar instant in UTC.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UtcStamp {
    pub year: i64,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    pub millis: u32,
}

impl UtcStamp {
    pub fn now() -> Self {
        Self::from_system_time(SystemTime::now())
    }

    pub fn from_system_time(t: SystemTime) -> Self {
        let since = t.duration_since(UNIX_EPOCH).unwrap_or(Duration::ZERO);
        let secs = since.as_secs();
        let days = i64::try_from(secs / 86_400).unwrap_or(i64::MAX);
        let rem = secs % 86_400;
        let (year, month, day) = civil_from_days(days);
        Self {
            year,
            month,
            day,
            hour: (rem / 3600) as u32,
            minute: (rem % 3600 / 60) as u32,
            second: (rem % 60) as u32,
            millis: since.subsec_millis(),
        }
    }

    /// `2026-12-14T09:05:07.123Z`, for log lines.
    pub fn log_format(&self) -> String {
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
            self.year, self.month, self.day, self.hour, self.minute, self.second, self.millis
        )
    }

    /// `2026-12-14-090507Z`, for file names.
    pub fn file_format(&self) -> String {
        format!(
            "{:04}-{:02}-{:02}-{:02}{:02}{:02}Z",
            self.year, self.month, self.day, self.hour, self.minute, self.second
        )
    }
}

/// Days since 1970-01-01 to a proleptic Gregorian date (Howard Hinnant's
/// `civil_from_days`).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(secs: u64, millis: u64) -> UtcStamp {
        UtcStamp::from_system_time(
            UNIX_EPOCH + Duration::from_secs(secs) + Duration::from_millis(millis),
        )
    }

    #[test]
    fn known_instants() {
        assert_eq!(at(0, 0).log_format(), "1970-01-01T00:00:00.000Z");
        // 2000-02-29 (a leap day in a century leap year) 12:34:56.789
        assert_eq!(
            at(951_827_696, 789).log_format(),
            "2000-02-29T12:34:56.789Z"
        );
        // 2026-12-31 23:59:59
        assert_eq!(
            at(1_798_761_599, 0).log_format(),
            "2026-12-31T23:59:59.000Z"
        );
        assert_eq!(at(1_798_761_599, 0).file_format(), "2026-12-31-235959Z");
    }
}
