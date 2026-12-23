//! Reminders: `reminders.json` (same as 2.5.x: `[{when: unix seconds, what}]`).
use chrono::{Duration, Local, NaiveTime, TimeZone};
use serde_json::{json, Value};

#[derive(Clone, Debug, PartialEq)]
pub struct Reminder {
    pub when: f64,
    pub what: String,
}

pub struct Reminders {
    pub items: Vec<Reminder>,
}

fn file() -> std::path::PathBuf {
    crate::config::data_dir().join("reminders.json")
}

pub fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

impl Reminders {
    pub fn load() -> Reminders {
        let items = std::fs::read(file())
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default()
            .iter()
            .filter_map(|r| Some(Reminder { when: r.get("when")?.as_f64()?, what: r.get("what")?.as_str()?.to_string() }))
            .collect();
        Reminders { items }
    }

    fn save(&mut self) {
        self.items.sort_by(|a, b| a.when.total_cmp(&b.when));
        let v: Vec<Value> = self.items.iter().map(|r| json!({"when": r.when, "what": r.what})).collect();
        if std::fs::write(file(), serde_json::to_vec(&v).unwrap_or_default()).is_err() {
            crate::log::write("reminders: could not save");
        }
    }

    pub fn add(&mut self, text: &str) -> Reminder {
        let (when, what) = parse(text, Local::now());
        let r = Reminder { when, what };
        self.items.push(r.clone());
        self.save();
        r
    }

    pub fn remove(&mut self, r: &Reminder) {
        self.items.retain(|x| x != r);
        self.save();
    }

    pub fn snooze(&mut self, r: &Reminder, minutes: f64) {
        self.items.push(Reminder { when: now() + minutes * 60.0, what: r.what.clone() });
        self.save();
    }

    /// Reminders whose time has come (removed from the list).
    pub fn take_due(&mut self) -> Vec<Reminder> {
        let t = now();
        let (due, rest): (Vec<_>, Vec<_>) = self.items.drain(..).partition(|r| r.when <= t);
        self.items = rest;
        if !due.is_empty() {
            self.save();
        }
        due
    }

    /// Milliseconds until the next one (capped, so sleep/clock changes are caught).
    pub fn next_ms(&self) -> Option<u32> {
        self.items.first().map(|r| (((r.when - now()) * 1000.0).max(500.0)).min(600_000.0) as u32)
    }
}

/// "20m tea", "1h30m call", "19:30 call mum", "7pm gym", "tomorrow 9:00 stand-up", "milk" (in 1 hour).
pub fn parse(text: &str, now: chrono::DateTime<Local>) -> (f64, String) {
    let mut s = text.trim();
    let lower = s.to_ascii_lowercase();
    let mut tomorrow = false;
    for p in ["tomorrow ", "tmr "] {
        if lower.starts_with(p) {
            tomorrow = true;
            s = s[p.len()..].trim_start();
            break;
        }
    }
    let mut when: Option<chrono::DateTime<Local>> = None;
    // relative: "in 1h30m", "20m", "45 min"
    if !tomorrow {
        let t = s.strip_prefix("in ").unwrap_or(s);
        let (mut h, mut m, mut i, mut any) = (0i64, 0i64, 0usize, false);
        let b = t.as_bytes();
        loop {
            let st = i;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            if i == st {
                break;
            }
            let n: i64 = t[st..i].parse().unwrap_or(0);
            while i < b.len() && b[i] == b' ' {
                i += 1;
            }
            let rest = t[i..].to_ascii_lowercase();
            if rest.starts_with('h') {
                h = n;
                i += 1;
                any = true;
            } else if rest.starts_with("min") {
                m = n;
                i += 3;
                any = true;
            } else if rest.starts_with('m') {
                m = n;
                i += 1;
                any = true;
            } else {
                i = st;
                break;
            }
            if i < b.len() && b[i].is_ascii_alphabetic() {
                // "2months": not a time
                any = false;
                break;
            }
        }
        if any {
            when = Some(now + Duration::hours(h) + Duration::minutes(m));
            s = t[i..].trim_start();
        }
    }
    // clock time: "19:30", "at 7pm", "9:05am"
    if when.is_none() {
        let t = s.strip_prefix("at ").unwrap_or(s);
        let end = t.find(' ').unwrap_or(t.len());
        let word = t[..end].to_ascii_lowercase();
        let (num, ap) = if let Some(n) = word.strip_suffix("pm") {
            (n, Some(true))
        } else if let Some(n) = word.strip_suffix("am") {
            (n, Some(false))
        } else {
            (word.as_str(), None)
        };
        let (hh, mm) = match num.split_once(':') {
            Some((a, b)) => (a.parse::<u32>().ok(), b.parse::<u32>().ok()),
            None if ap.is_some() => (num.parse::<u32>().ok(), Some(0)),
            None => (None, None),
        };
        if let (Some(mut hh), Some(mm)) = (hh, mm) {
            if ap == Some(true) && hh < 12 {
                hh += 12;
            }
            if ap == Some(false) && hh == 12 {
                hh = 0;
            }
            if let Some(nt) = NaiveTime::from_hms_opt(hh, mm, 0) {
                let mut d = now.date_naive().and_time(nt);
                if tomorrow || Local.from_local_datetime(&d).single().map(|x| x <= now).unwrap_or(false) {
                    d += Duration::days(1);
                }
                when = Local.from_local_datetime(&d).earliest();
                s = t[end..].trim_start();
            }
        }
    }
    let when = when.unwrap_or_else(|| if tomorrow { now + Duration::days(1) + Duration::hours(1) } else { now + Duration::hours(1) });
    let what = if s.trim().is_empty() { "Reminder".to_string() } else { s.trim().to_string() };
    (when.timestamp() as f64, what)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn phrases() {
        let now = Local.with_ymd_and_hms(2026, 12, 23, 16, 0, 0).unwrap();
        let t = |s: &str| {
            let (w, what) = parse(s, now);
            (Local.timestamp_opt(w as i64, 0).unwrap().format("%d %H:%M").to_string(), what)
        };
        assert_eq!(t("20m tea"), ("23 16:20".into(), "tea".into()));
        assert_eq!(t("1h30m call"), ("23 17:30".into(), "call".into()));
        assert_eq!(t("19:30 call mum"), ("23 19:30".into(), "call mum".into()));
        assert_eq!(t("9:00 stand-up"), ("24 09:00".into(), "stand-up".into()));
        assert_eq!(t("tomorrow 9:00 stand-up"), ("24 09:00".into(), "stand-up".into()));
        assert_eq!(t("7pm gym"), ("23 19:00".into(), "gym".into()));
        assert_eq!(t("milk"), ("23 17:00".into(), "milk".into()));
        assert_eq!(t("in 45 min stretch"), ("23 16:45".into(), "stretch".into()));
    }
}
