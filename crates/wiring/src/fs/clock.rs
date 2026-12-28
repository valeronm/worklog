use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Datelike as _, Local, SecondsFormat, TimeDelta};

use worklog_domain::ports::Clock;
use worklog_domain::version::Stamp;

pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Stamp {
        stamp_at(SystemTime::now()).expect("the clock is set within the years 0 to 9999")
    }
}

/// `time` at the local offset, and nothing for one outside the years 0 to 9999, which a
/// stamp does not hold.
pub(super) fn stamp_at(time: SystemTime) -> Option<Stamp> {
    let since = match time.duration_since(UNIX_EPOCH) {
        Ok(after) => TimeDelta::from_std(after).ok()?,
        Err(before) => -TimeDelta::from_std(before.duration()).ok()?,
    };
    let utc = DateTime::UNIX_EPOCH.checked_add_signed(since)?;
    // Checked before the local offset is looked up, which chrono does not promise to find
    // for a time this far out.
    if !(0..=9999).contains(&utc.year()) {
        return None;
    }
    let text = utc
        .with_timezone(&Local)
        .to_rfc3339_opts(SecondsFormat::Micros, false);
    Stamp::parse(&text).ok()
}

/// The year 10000 is the first a stamp does not hold.
#[cfg(test)]
pub(super) const HOURS_TO_YEAR_10000: u64 = 70_389_528;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn now_is_today_at_the_local_offset() {
        let local = || {
            let now = Local::now();
            (
                now.format("%Y-%m-%d").to_string(),
                now.format("%:z").to_string(),
            )
        };
        let before = local();
        let now = SystemClock.now();
        let after = local();
        let text = now.to_string();
        let offset = text[text.len() - 6..].to_owned();
        assert!([before, after].contains(&(now.day(), offset)), "{now}");
    }

    #[test]
    fn a_time_outside_the_years_a_stamp_holds_gives_none() {
        use std::time::Duration;

        // The hours from the year 0 to the epoch.
        let before = 17_268_672;
        let after = HOURS_TO_YEAR_10000;
        let since = |hours| UNIX_EPOCH + Duration::from_hours(hours);
        let until = |hours| UNIX_EPOCH - Duration::from_hours(hours);
        assert_eq!(stamp_at(since(after)), None);
        assert_eq!(stamp_at(until(before + 1)), None);
        let farthest = Duration::from_secs(i64::MAX.unsigned_abs());
        assert_eq!(stamp_at(UNIX_EPOCH + farthest), None);
        // Two days inside the range on either side, since the local offset moves the year.
        let last = stamp_at(since(after - 48)).unwrap().to_string();
        assert!(last.starts_with("9999-12-"), "{last}");
        let first = stamp_at(until(before - 48)).unwrap().to_string();
        assert!(first.starts_with("0000-01-0"), "{first}");
        let earlier = stamp_at(UNIX_EPOCH - Duration::from_millis(1500)).unwrap();
        assert_eq!(earlier.instant(), -1_500_000_000);
    }
}
