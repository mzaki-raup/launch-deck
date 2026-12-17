//! Durations as written in `config.toml` and `jobs.toml`: a whole number and
//! a unit (`"90s"`, `"10m"`, `"2h"`, `"1d"`), or `"0"` (docs/specs/jobs.md §4.5).

use std::time::Duration;

/// Parses a duration, or says what's wrong with it.
pub fn parse(text: &str) -> Result<Duration, String> {
    let t = text.trim();
    if t == "0" {
        return Ok(Duration::ZERO);
    }
    let split = t.find(|c: char| !c.is_ascii_digit()).unwrap_or(t.len());
    let (number, unit) = t.split_at(split);
    let bad = || {
        format!(
            "\"{text}\" isn't a duration; write a whole number and a unit, like \"90s\", \"10m\", \"2h\" or \"1d\", or \"0\""
        )
    };
    let n: u64 = number.parse().map_err(|_| bad())?;
    let seconds = match unit {
        "s" => Some(n),
        "m" => n.checked_mul(60),
        "h" => n.checked_mul(3600),
        "d" => n.checked_mul(86_400),
        _ => return Err(bad()),
    };
    seconds.map(Duration::from_secs).ok_or_else(bad)
}

/// A duration as it would be written: the largest unit that divides it
/// (`"10m"`, `"90s"`), whole seconds at the least.
pub fn show(duration: Duration) -> String {
    let seconds = duration.as_secs();
    for (unit, size) in [("d", 86_400), ("h", 3600), ("m", 60)] {
        if seconds >= size && seconds.is_multiple_of(size) {
            return format!("{}{unit}", seconds / size);
        }
    }
    format!("{seconds}s")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn show_writes_what_parse_reads() {
        for text in ["0s", "45s", "90s", "10m", "2h", "36h", "1d"] {
            assert_eq!(show(parse(text).expect(text)), text);
        }
        assert_eq!(show(Duration::from_millis(2500)), "2s");
    }

    #[test]
    fn every_unit_and_zero() {
        assert_eq!(parse("90s"), Ok(Duration::from_secs(90)));
        assert_eq!(parse("10m"), Ok(Duration::from_secs(600)));
        assert_eq!(parse("2h"), Ok(Duration::from_secs(7200)));
        assert_eq!(parse("1d"), Ok(Duration::from_secs(86_400)));
        assert_eq!(parse("0"), Ok(Duration::ZERO));
    }

    #[test]
    fn malformed_durations_say_how_to_write_one() {
        for bad in [
            "",
            "10",
            "m",
            "1.5h",
            "10 m",
            "-5s",
            "5w",
            "99999999999999999999d",
        ] {
            let err = parse(bad).expect_err(bad);
            assert!(err.contains("\"90s\""), "{bad}: {err}");
        }
    }
}
