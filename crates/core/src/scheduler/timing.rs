//! Calendar decisions use local wall time. A stored local slot suppresses
//! duplicate launches in the repeated hour at the end of daylight saving.
use crate::config::{Schedule, Trigger};
use chrono::{DateTime, Datelike, Local, NaiveTime, TimeZone, Timelike};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Clock {
    pub last_start: Option<i64>,
    pub last_finish: Option<i64>,
    /// Persisted explicitly since a run may start and finish in one second.
    pub in_flight: bool,
    pub slot: Option<String>,
    pub retry_at: Option<i64>,
    pub failures: u32,
}

pub(super) fn allowed<T: TimeZone>(s: &Schedule, now: &DateTime<T>) -> bool {
    if !s
        .weekdays
        .contains(&(now.weekday().number_from_monday() as u8))
    {
        return false;
    }
    if s.quiet_start.is_empty() {
        return true;
    }
    let (Ok(start), Ok(end)) = (
        NaiveTime::parse_from_str(&s.quiet_start, "%H:%M"),
        NaiveTime::parse_from_str(&s.quiet_end, "%H:%M"),
    ) else {
        return false;
    };
    let t = now.time();
    if start < end {
        t < start || t >= end
    } else {
        t >= end && t < start
    }
}

pub(super) fn daily<T: TimeZone>(
    s: &Schedule,
    now: &DateTime<T>,
    last: Option<&str>,
) -> Option<String> {
    let current = format!("{:02}:{:02}", now.hour(), now.minute());
    let scheduled = s
        .times
        .iter()
        .filter(|v| *v <= &current && (s.catch_up || **v == current))
        .max()?;
    let slot = format!("{}T{}", now.date_naive(), scheduled);
    if last.is_some_and(|l| l >= slot.as_str()) {
        None
    } else {
        Some(slot)
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Change {
    pub first: i64,
    pub latest: i64,
}

impl Change {
    pub fn ready(self, s: &Schedule, now: i64) -> bool {
        now.saturating_sub(self.latest) >= s.debounce_secs as i64
            || now.saturating_sub(self.first) >= s.max_delay_secs as i64
    }
}

#[derive(Default)]
pub(super) struct Triggers {
    pub clock: Clock,
    pub change: Option<Change>,
    pub startup: bool,
    pub connected: bool,
    pub slot: Option<String>,
}

impl Triggers {
    pub fn due(&mut self, s: &Schedule, now: DateTime<Local>) -> Option<&'static str> {
        let time = now.timestamp();
        if let Some(when) = self.clock.retry_at {
            return (time >= when).then_some("Retry");
        }
        if self.startup {
            return Some("Startup");
        }
        if self.connected {
            return Some("Reconnected");
        }
        let elapsed = self
            .clock
            .last_finish
            .map_or(i64::MAX, |v| time.saturating_sub(v));
        match s.trigger {
            Trigger::Manual | Trigger::Connect => None,
            Trigger::Daily => {
                let slot = daily(s, &now, self.clock.slot.as_deref())?;
                self.slot = Some(slot);
                Some("Scheduled time")
            }
            Trigger::Interval => (elapsed >= s.interval_secs as i64).then_some("Interval"),
            Trigger::Realtime => {
                if self.change.is_some_and(|c| c.ready(s, time)) {
                    Some("Source changed")
                } else if elapsed >= s.rescan_secs as i64 {
                    Some("Safety rescan")
                } else {
                    None
                }
            }
        }
    }

    pub fn launched(&mut self, now: i64) {
        self.clock.in_flight = true;
        self.clock.last_start = Some(now);
        self.clock.retry_at = None;
        if let Some(slot) = self.slot.take() {
            self.clock.slot = Some(slot);
        }
        self.startup = false;
        self.connected = false;
        self.change = None;
    }

    pub fn finish(&mut self, s: &Schedule, now: i64, failed: bool) {
        self.clock.in_flight = false;
        self.clock.last_finish = Some(now);
        if failed {
            self.clock.failures = self.clock.failures.saturating_add(1);
            if s.retry_secs > 0 && self.clock.failures <= s.retries {
                self.clock.retry_at = Some(now.saturating_add(s.retry_secs as i64));
            } else {
                self.clock.failures = 0;
                self.clock.retry_at = None;
            }
        } else {
            self.clock.failures = 0;
            self.clock.retry_at = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    #[test]
    fn overnight_quiet_and_weekdays() {
        let s = Schedule {
            quiet_start: "22:30".into(),
            quiet_end: "06:00".into(),
            weekdays: vec![1],
            ..Schedule::default()
        };
        let on = |d, h, m| allowed(&s, &Utc.with_ymd_and_hms(2024, 1, d, h, m, 0).unwrap());
        assert!(!on(1, 0, 15));
        assert!(on(1, 6, 0));
        assert!(on(1, 22, 29));
        assert!(!on(1, 22, 30));
        assert!(!on(2, 12, 0));
    }
    #[test]
    fn calendar_coalesces_missed_slots_and_repeated_hour() {
        let mut s = Schedule {
            trigger: Trigger::Daily,
            times: vec!["00:15".into(), "01:30".into()],
            ..Schedule::default()
        };
        let now = Utc.with_ymd_and_hms(2025, 11, 2, 1, 50, 0).unwrap();
        let slot = daily(&s, &now, None).unwrap();
        assert_eq!(slot, "2025-11-02T01:30");
        assert!(daily(&s, &now, Some(&slot)).is_none());
        s.catch_up = false;
        assert!(daily(&s, &now, None).is_none());
    }
    #[test]
    fn retry_debounce_and_starvation_bound() {
        let s = Schedule {
            trigger: Trigger::Realtime,
            debounce_secs: 4,
            max_delay_secs: 9,
            retries: 1,
            retry_secs: 30,
            ..Schedule::default()
        };
        let c = Change {
            first: 10,
            latest: 17,
        };
        assert!(!c.ready(&s, 18));
        assert!(c.ready(&s, 19));
        let mut triggers = Triggers::default();
        triggers.finish(&s, 10, true);
        assert_eq!(triggers.clock.retry_at, Some(40));
        triggers.launched(40);
        triggers.finish(&s, 41, true);
        assert!(triggers.clock.retry_at.is_none());
    }
}
