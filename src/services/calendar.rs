//! Today's and tomorrow's events from an iCal (.ics) address.
use crate::app::{background, App, State};
use chrono::{Datelike, Duration, Local, NaiveDate, NaiveDateTime, TimeZone, Utc};
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub start: NaiveDateTime,
    pub end: NaiveDateTime,
    pub all_day: bool,
    pub title: String,
}

#[derive(Default)]
struct Raw {
    start: Option<(NaiveDateTime, bool)>,
    end: Option<NaiveDateTime>,
    length: Option<Duration>,
    title: String,
    rule: String,
    uid: String,
    except: Vec<NaiveDate>,
    /// Replaces one day of a repeating event.
    instead: Option<NaiveDate>,
    off: bool,
}

/// Wall-clock time in a zone, as seconds since 1970.
fn zone_seconds(zone: &str, t: NaiveDateTime) -> Option<i64> {
    use chrono::Timelike;
    let c = windows::Globalization::Calendar::new().ok()?;
    c.ChangeClock(&"24HourClock".into()).ok()?;
    c.ChangeCalendarSystem(&"GregorianCalendar".into()).ok()?;
    c.ChangeTimeZone(&zone.into()).ok()?;
    c.SetDay(1).ok()?; // or the 31st could make setting the month fail
    c.SetYear(t.year()).ok()?;
    c.SetMonth(t.month() as i32).ok()?;
    c.SetDay(t.day() as i32).ok()?;
    c.SetHour(t.hour() as i32).ok()?;
    c.SetMinute(t.minute() as i32).ok()?;
    c.SetSecond(t.second() as i32).ok()?;
    c.SetNanosecond(0).ok()?;
    Some(c.GetDateTime().ok()?.universal_time / 10_000_000 - 11_644_473_600)
}

/// A DTSTART-like value in local time, and whether it is a whole day.
fn when(params: &str, v: &str) -> Option<(NaiveDateTime, bool)> {
    if v.len() == 8 {
        return Some((NaiveDate::parse_from_str(v, "%Y%m%d").ok()?.and_hms_opt(0, 0, 0)?, true));
    }
    let t = NaiveDateTime::parse_from_str(v.get(..15)?, "%Y%m%dT%H%M%S").ok()?;
    if v.ends_with('Z') {
        return Some((Utc.from_utc_datetime(&t).with_timezone(&Local).naive_local(), false));
    }
    let zone = params.split(';').find_map(|p| p.strip_prefix("TZID=")).map(|z| z.trim_matches('"'));
    let secs = zone.and_then(|z| zone_seconds(z, t));
    Some((secs.and_then(|s| Local.timestamp_opt(s, 0).single()).map(|d| d.naive_local()).unwrap_or(t), false))
}

/// "PT1H30M", "P1D"
fn length(v: &str) -> Option<Duration> {
    let (mut n, mut secs) = (0i64, 0i64);
    for c in v.chars() {
        match c {
            '0'..='9' => n = n.checked_mul(10)?.checked_add(c as i64 - 48)?,
            'W' => (secs, n) = (secs + n * 604_800, 0),
            'D' => (secs, n) = (secs + n * 86_400, 0),
            'H' => (secs, n) = (secs + n * 3600, 0),
            'M' => (secs, n) = (secs + n * 60, 0),
            'S' => (secs, n) = (secs + n, 0),
            _ => {}
        }
    }
    Duration::try_seconds(secs)
}

fn plain(s: &str) -> String {
    let t = s.replace("\\n", " ").replace("\\N", " ").replace("\\,", ",").replace("\\;", ";").replace("\\\\", "\\");
    t.chars().filter(|c| !c.is_control()).take(120).collect::<String>().trim().to_string()
}

/// Does something that started on `first` and repeats by `rule` happen on `day`?
fn repeats(rule: &str, first: NaiveDate, day: NaiveDate) -> bool {
    let get = |k: &str| rule.split(';').find_map(|p| p.strip_prefix(k)?.strip_prefix('='));
    if day < first {
        return false;
    }
    if day == first {
        return true;
    }
    let every = get("INTERVAL").and_then(|v| v.parse::<i64>().ok()).unwrap_or(1).max(1);
    if get("UNTIL").and_then(|u| NaiveDate::parse_from_str(u.get(..8)?, "%Y%m%d").ok()).is_some_and(|u| day > u) {
        return false;
    }
    let days = (day - first).num_days();
    let count = get("COUNT").and_then(|v| v.parse::<i64>().ok()).unwrap_or(i64::MAX);
    const NAMES: [&str; 7] = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];
    let name = NAMES[day.weekday().num_days_from_monday() as usize];
    let by: Vec<&str> = get("BYDAY").map(|b| b.split(',').collect()).unwrap_or_default();
    match get("FREQ") {
        Some("DAILY") => days % every == 0 && days / every < count && (by.is_empty() || by.contains(&name)),
        Some("WEEKLY") => {
            let monday = |d: NaiveDate| d - Duration::days(d.weekday().num_days_from_monday() as i64);
            let weeks = (monday(day) - monday(first)).num_days() / 7;
            let on = if by.is_empty() { day.weekday() == first.weekday() } else { by.contains(&name) };
            on && weeks % every == 0 && weeks / every * by.len().max(1) as i64 <= count.saturating_sub(1)
        }
        Some("MONTHLY") => {
            let months = (day.year() - first.year()) as i64 * 12 + day.month() as i64 - first.month() as i64;
            // "2TU" is the second Tuesday, "-1FR" the last Friday
            let on = match by.first().map(|b| b.split_at(b.len().saturating_sub(2))) {
                Some((n, d)) if !n.is_empty() => {
                    let n: i64 = n.parse().unwrap_or(0);
                    d == name && if n > 0 { (day.day() as i64 - 1) / 7 + 1 == n } else { (day + Duration::days(-7 * n)).month() != day.month() && (day + Duration::days(7 * (-n - 1))).month() == day.month() }
                }
                _ => day.day() == first.day(),
            };
            on && months % every == 0 && months / every < count
        }
        Some("YEARLY") => {
            let years = (day.year() - first.year()) as i64;
            (day.month(), day.day()) == (first.month(), first.day()) && years % every == 0 && years / every < count
        }
        _ => false,
    }
}

/// What happens on `today` and the day after, in order.
pub fn parse(text: &str, today: NaiveDate) -> Vec<Event> {
    let text = text.replace("\r\n", "\n").replace("\n ", "").replace("\n\t", "");
    let mut all: Vec<Raw> = Vec::new();
    let mut now: Option<Raw> = None;
    let mut inner = 0; // alarms inside an event have their own fields
    for line in text.lines() {
        match line {
            "BEGIN:VEVENT" => (now, inner) = (Some(Raw::default()), 0),
            "END:VEVENT" => all.extend(now.take()),
            l if l.starts_with("BEGIN:") => inner += 1,
            l if l.starts_with("END:") => inner -= 1,
            _ => {}
        }
        let Some(e) = now.as_mut().filter(|_| inner == 0) else { continue };
        let Some((k, v)) = line.split_once(':') else { continue };
        let (name, params) = k.split_once(';').unwrap_or((k, ""));
        // a time zone in quotes may hold a colon; nothing we read does
        match name.to_ascii_uppercase().as_str() {
            "DTSTART" => e.start = when(params, v.trim()),
            "DTEND" => e.end = when(params, v.trim()).map(|w| w.0),
            "DURATION" => e.length = length(v),
            "SUMMARY" => e.title = plain(v),
            "RRULE" => e.rule = v.trim().to_uppercase(),
            "UID" => e.uid = v.to_string(),
            "EXDATE" => e.except.extend(v.split(',').filter_map(|d| when(params, d.trim())).map(|w| w.0.date())),
            "RECURRENCE-ID" => e.instead = when(params, v.trim()).map(|w| w.0.date()),
            "STATUS" => e.off = v.trim().eq_ignore_ascii_case("CANCELLED"),
            _ => {}
        }
    }
    let moved: HashSet<(String, NaiveDate)> = all.iter().filter_map(|e| Some((e.uid.clone(), e.instead?))).collect();
    let mut out = Vec::new();
    for e in &all {
        let Some((start, all_day)) = e.start.filter(|_| !e.off) else { continue };
        let long = e.end.map(|x| x - start).or(e.length).filter(|d| *d > Duration::zero()).unwrap_or(if all_day { Duration::days(1) } else { Duration::minutes(30) });
        let first = start.date();
        for day in [today, today + Duration::days(1)] {
            let on = if e.rule.is_empty() {
                // one that takes several days shows on each of them
                first == day || (first < day && start + long > day.and_hms_opt(0, 0, 0).unwrap_or_default())
            } else {
                repeats(&e.rule, first, day) && !e.except.contains(&day) && !moved.contains(&(e.uid.clone(), day))
            };
            if !on {
                continue;
            }
            let start = if e.rule.is_empty() { start } else { day.and_time(start.time()) };
            out.push((day, Event { start, end: start + long, all_day, title: if e.title.is_empty() { "(no title)".into() } else { e.title.clone() } }));
        }
    }
    out.sort_by_key(|(d, e)| (*d, !e.all_day, e.start));
    // several days: only listed once
    let mut seen = HashSet::new();
    out.into_iter().map(|o| o.1).filter(|e| seen.insert((e.start, e.title.clone()))).collect()
}

impl State {
    pub fn has_calendar(&self) -> bool {
        !self.cfg.str("ics_url").trim().is_empty()
    }
    /// An event with a time that is on right now.
    pub fn in_event(&self) -> Option<&Event> {
        let now = Local::now().naive_local();
        self.events.as_ref()?.iter().find(|e| !e.all_day && e.start <= now && now < e.end)
    }
}

impl App {
    /// Download the calendar when something needs it: the Today widget, or Do Not Disturb.
    pub fn fetch_events(&mut self) {
        let url = self.st.cfg.str("ics_url").trim().replacen("webcal://", "https://", 1);
        if url.is_empty() {
            self.st.events = None;
            self.st.widgets.rev += 1;
            return;
        }
        background(
            move || {
                super::controls::com();
                let b = super::net::get(&url).map_err(|e| crate::log::write(&format!("calendar: {e}"))).ok()?;
                Some(parse(&String::from_utf8_lossy(&b), Local::now().date_naive()))
            },
            |a, e| {
                a.st.no_calendar = e.is_none() && a.st.events.is_none();
                a.st.widgets.rev += 1;
                if e.is_some() {
                    a.st.events = e; // or keep the last ones that arrived
                    a.st.schedule_dnd();
                }
                a.island.refresh(&mut a.st);
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }
    #[test]
    fn events_and_repeats() {
        crate::services::controls::com();
        // a Wednesday
        let ics = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:1\r\nDTSTART:20261223T093000\r\nDTEND:20261223T100000\r\nSUMMARY:Stand-up\\, team\r\nBEGIN:VALARM\r\nSUMMARY:no\r\nEND:VALARM\r\nEND:VEVENT\r\n\
            BEGIN:VEVENT\r\nUID:2\r\nDTSTART;VALUE=DATE:20261224\r\nSUMMARY:Christmas\r\n  Eve\r\nEND:VEVENT\r\n\
            BEGIN:VEVENT\r\nUID:3\r\nDTSTART:20260107T170000\r\nDURATION:PT1H30M\r\nRRULE:FREQ=WEEKLY;BYDAY=WE\r\nEXDATE:20261230T170000\r\nSUMMARY:Gym\r\nEND:VEVENT\r\n\
            BEGIN:VEVENT\r\nUID:4\r\nDTSTART:20261223T080000\r\nSTATUS:CANCELLED\r\nSUMMARY:Off\r\nEND:VEVENT\r\n\
            BEGIN:VEVENT\r\nUID:3\r\nRECURRENCE-ID:20270106T170000\r\nDTSTART:20270107T180000\r\nSUMMARY:Gym moved\r\nEND:VEVENT\r\nEND:VCALENDAR";
        let e = parse(ics, d("2026-12-23"));
        assert_eq!(e.iter().map(|e| e.title.as_str()).collect::<Vec<_>>(), ["Stand-up, team", "Gym", "Christmas Eve"]);
        assert_eq!((e[1].end - e[1].start).num_minutes(), 90);
        assert!(e[2].all_day);
        assert!(parse(ics, d("2026-12-30")).is_empty(), "an exception");
        assert_eq!(parse(ics, d("2027-01-06")).iter().map(|e| e.title.as_str()).collect::<Vec<_>>(), ["Gym moved"]);

        let r = |rule: &str, a: &str, b: &str| repeats(rule, d(a), d(b));
        assert!(r("FREQ=DAILY;INTERVAL=2", "2026-12-01", "2026-12-23") && !r("FREQ=DAILY;INTERVAL=2", "2026-12-01", "2026-12-24"));
        assert!(!r("FREQ=DAILY;COUNT=3", "2026-12-01", "2026-12-04") && r("FREQ=DAILY;COUNT=3", "2026-12-01", "2026-12-03"));
        assert!(!r("FREQ=WEEKLY;UNTIL=20261220T000000Z", "2026-12-02", "2026-12-23"));
        assert!(r("FREQ=MONTHLY;BYDAY=4WE", "2026-01-28", "2026-12-23") && !r("FREQ=MONTHLY;BYDAY=-1WE", "2026-01-28", "2026-12-23"));
        assert!(r("FREQ=MONTHLY;BYDAY=-1WE", "2026-01-28", "2026-12-30") && r("FREQ=YEARLY", "2000-12-23", "2026-12-23"));

        // 09:00 in New York is 14:00 UTC in winter
        let t = NaiveDateTime::parse_from_str("2026-12-23 09:00:00", "%Y-%m-%d %H:%M:%S").unwrap();
        assert_eq!(zone_seconds("America/New_York", t), Some(t.and_utc().timestamp() + 5 * 3600));
    }
}
