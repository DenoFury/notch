//! The Widgets tab: a grid of small tiles, four across.
use super::tabs::{days_in_month, Ctx};
use super::Hit;
use crate::app::State;
use crate::services::weather;
use crate::services::widgets::*;
use crate::ui::{icons, Align, Canvas, Color, Hits, Rect};

const ROW: f32 = 102.0; // tile + gap
const RED: Color = Color::hex(0xff6b62);
const GREEN: Color = Color::hex(0x30d158);

/// Where everything goes, as (widget, column, row): four to a row, wide ones move on to the next row
/// when they don't fit. Ends with the "add" tile while there is anything left to add.
fn cells(st: &State) -> Vec<(Option<&'static str>, usize, usize)> {
    let keys = chosen(st);
    let more = keys.len() < ALL.len();
    let (mut col, mut row) = (0, 0);
    let mut out = Vec::new();
    for k in keys.into_iter().map(Some).chain(more.then_some(None)) {
        let n = k.map(span).unwrap_or(1);
        if col + n > 4 {
            (col, row) = (0, row + 1);
        }
        out.push((k, col, row));
        col += n;
    }
    out
}

pub fn scroll_max(st: &State, h: f32) -> f32 {
    (cells(st).last().map(|c| c.2 + 1).unwrap_or(0) as f32 * ROW - 8.0 - h).max(0.0)
}

/// Only the part inside the scrolled view can be clicked.
fn add_hit(hits: &mut Hits<Hit>, view: Rect, r: Rect, h: Hit) {
    let (top, bottom) = (r.y.max(view.y), r.bottom().min(view.bottom()));
    if bottom > top {
        hits.add(Rect::new(r.x, top, r.w, bottom - top), h);
    }
}

pub fn draw(c: &mut Canvas, ctx: &Ctx, a: Rect, hits: &mut Hits<Hit>) {
    let st = ctx.st;
    let w = (a.w - 24.0) / 4.0;
    c.clip(a.x, a.y, a.w, a.h);
    for (i, (key, col, row)) in cells(st).into_iter().enumerate() {
        let n = key.map(span).unwrap_or(1) as f32;
        let r = Rect::new(a.x + col as f32 * (w + 8.0), a.y + row as f32 * ROW - ctx.scroll.0, n * w + (n - 1.0) * 8.0, ROW - 8.0);
        if r.bottom() < a.y || r.y > a.bottom() {
            continue;
        }
        let Some(key) = key else {
            let hov = ctx.hov(Hit::WidgetAdd);
            c.stroke(r.x + 0.5, r.y + 0.5, r.w - 1.0, r.h - 1.0, 14.0, 1.0, ctx.fg().alpha(if hov { 0.35 } else { 0.14 }));
            c.icon(icons::PLUS, r.x + r.w / 2.0 - 8.0, r.y + 26.0, 16.0, ctx.sub());
            c.text("Add a widget", r.x, r.y + 48.0, r.w, 18.0, 11.0, 600, Align::Center, ctx.sub());
            add_hit(hits, a, r, Hit::WidgetAdd);
            continue;
        };
        let tint = if key == "weather" { Color::hex(0x3b6fc4).alpha(0.22) } else { ctx.fg().alpha(0.08) };
        c.fill(r.x, r.y, r.w, r.h, 14.0, tint);
        add_hit(hits, a, r, Hit::Widget(i));
        tile(c, ctx, key, Rect::new(r.x + 12.0, r.y + 9.0, r.w - 24.0, r.h - 18.0), r, a, hits);
    }
    c.pop_clip();
}

fn title(c: &Canvas, ctx: &Ctx, r: Rect, s: &str) {
    c.text(s, r.x, r.y, r.w, 15.0, 11.0, 600, Align::Left, ctx.sub());
}

/// Line `n` under the title: a label on the left, a value on the right.
fn pair(c: &Canvas, ctx: &Ctx, r: Rect, n: usize, l: &str, v: &str, col: Color) {
    let y = r.y + 19.0 + n as f32 * 19.0;
    let vw = c.measure(v, 12.0, 600) + 1.0;
    c.text(l, r.x, y, r.w - vw - 6.0, 18.0, 12.0, 500, Align::Left, ctx.fg());
    c.text(v, r.right() - vw, y, vw, 18.0, 12.0, 600, Align::Right, col);
}

fn note(c: &Canvas, ctx: &Ctx, r: Rect, w: f32, s: &str) {
    c.text_wrap(s, r.x, r.y + 20.0, w, 50.0, 12.0, 400, Align::Left, ctx.sub());
}

fn hour(st: &State, h: u32) -> String {
    if st.cfg.bool("clock_24h") { format!("{h}:00") } else { format!("{}{}", (h + 11) % 12 + 1, if h < 12 { "am" } else { "pm" }) }
}

fn clock(st: &State, h: u32, m: u32) -> String {
    if st.cfg.bool("clock_24h") { format!("{h:02}:{m:02}") } else { format!("{}:{m:02} {}", (h + 11) % 12 + 1, if h < 12 { "am" } else { "pm" }) }
}

fn city_hint(st: &State) -> &'static str {
    if st.cfg.str("city").trim().is_empty() { "Add your city in settings" } else { "Loading…" }
}

/// One widget inside `r`; `outer` is all of its tile. Also used on the desktop.
pub fn tile(c: &mut Canvas, ctx: &Ctx, key: &str, r: Rect, outer: Rect, view: Rect, hits: &mut Hits<Hit>) {
    let st = ctx.st;
    let (fg, sub) = (ctx.fg(), ctx.sub());
    let t = crate::util::now_local();
    match key {
        "weather" => match st.weather.as_ref().filter(|w| w.error.is_empty()) {
            Some(w) => {
                let big = format!("{}°", w.temp);
                let bw = c.measure(&big, 26.0, 700) + 10.0;
                c.text(&big, r.x, r.y - 2.0, bw, 34.0, 26.0, 700, Align::Left, fg);
                c.text(weather::label(w.code), r.x + bw, r.y, r.w - bw, 16.0, 12.0, 600, Align::Left, fg);
                c.text(&format!("H {}°  L {}°", w.high, w.low), r.x + bw, r.y + 16.0, r.w - bw, 14.0, 10.5, 500, Align::Left, sub);
                let n = w.hours.len().clamp(1, 4) as f32;
                for (i, (h, d)) in w.hours.iter().take(4).enumerate() {
                    let x = r.x + i as f32 * r.w / n;
                    c.text(&hour(st, *h), x, r.y + 41.0, r.w / n, 14.0, 10.0, 500, Align::Left, sub);
                    c.text(&format!("{d}°"), x, r.y + 56.0, r.w / n, 17.0, 12.0, 600, Align::Left, fg);
                }
            }
            None => {
                title(c, ctx, r, "Weather");
                note(c, ctx, r, r.w, st.weather.as_ref().map(|w| w.error.as_str()).unwrap_or(city_hint(st)));
            }
        },
        "system" => {
            title(c, ctx, r, "System");
            let s = &st.sys;
            let half = r.w / 2.0;
            for (i, (l, v)) in [("CPU", s.cpu), ("RAM", s.ram), ("Disk", s.disk)].into_iter().enumerate() {
                let y = r.y + 19.0 + i as f32 * 19.0;
                c.text(l, r.x, y, 32.0, 18.0, 11.0, 500, Align::Left, sub);
                c.text(&format!("{v:.0}%"), r.x + 32.0, y, half - 32.0, 18.0, 12.0, 600, Align::Left, fg);
            }
            c.text(&format!("↓ {}", speed(s.down)), r.x + half - 6.0, r.y + 19.0, half + 6.0, 18.0, 12.0, 600, Align::Left, fg);
            c.text(&format!("↑ {}", speed(s.up)), r.x + half - 6.0, r.y + 38.0, half + 6.0, 18.0, 12.0, 500, Align::Left, sub);
        }
        "progress" => {
            title(c, ctx, r, "Day");
            let mins = t.hour as u32 * 60 + t.minute as u32;
            let day = mins as f32 / 1440.0;
            let left = 1440 - mins;
            c.text(&format!("{} h {} m left", left / 60, left % 60), r.x, r.y + 16.0, r.w, 20.0, 15.0, 700, Align::Left, fg);
            c.fill(r.x, r.y + 42.0, r.w, 5.0, 2.5, fg.alpha(0.16));
            c.fill(r.x, r.y + 42.0, r.w * day, 5.0, 2.5, st.accent());
            let before: u32 = (1..t.month).map(|m| days_in_month(t.year, m) as u32).sum();
            let year = if days_in_month(t.year, 2) == 29 { 366.0 } else { 365.0 };
            let week = ((t.weekday as f32 + 6.0) % 7.0 + day) / 7.0; // Monday first
            let month = (t.day as f32 - 1.0 + day) / days_in_month(t.year, t.month) as f32;
            let y = (before as f32 + t.day as f32 - 1.0 + day) / year;
            for (i, (l, v)) in [("Week", week), ("Month", month), ("Year", y)].into_iter().enumerate() {
                c.text(&format!("{l} {:.0}%", v * 100.0), r.x, r.y + 56.0, r.w, 16.0, 10.0, 500, [Align::Left, Align::Center, Align::Right][i], sub);
            }
        }
        "world" => {
            title(c, ctx, r, "World clock");
            for (i, e) in strings(st, "world_clocks", 3).iter().enumerate() {
                let (city, zone) = e.split_once('|').unwrap_or((e, e));
                match zone_time(zone.trim()) {
                    Some((h, m, d)) => {
                        // another date there: +1 or -1 day
                        let ahead = d != t.day as u32 && h < t.hour as u32;
                        let day = if d == t.day as u32 { "" } else if ahead { "+1  " } else { "-1  " };
                        pair(c, ctx, r, i, city.trim(), &format!("{day}{}", clock(st, h, m)), fg);
                    }
                    None => pair(c, ctx, r, i, city.trim(), "unknown zone", sub),
                }
            }
        }
        "prices" => {
            title(c, ctx, r, "Prices");
            let syms = strings(st, "tickers", 4);
            let lh = if syms.len() > 3 { 15.0 } else { 19.0 };
            for (i, s) in syms.iter().enumerate() {
                let y = r.y + 17.0 + i as f32 * lh;
                c.text(s.trim_end_matches("-USD").trim_end_matches("=X"), r.x, y, 56.0, lh, 11.0, 600, Align::Left, fg);
                match st.widgets.quotes.get(s) {
                    Some(q) => {
                        c.text(&number(q.price, if q.price < 10.0 { 4 } else { 2 }), r.x + 50.0, y, r.w - 98.0, lh, 11.0, 500, Align::Right, fg);
                        c.text(&format!("{:+.1}%", q.change), r.right() - 44.0, y, 44.0, lh, 11.0, 600, Align::Right, if q.change < 0.0 { RED } else { GREEN });
                    }
                    None => c.text("…", r.x, y, r.w, lh, 11.0, 500, Align::Right, sub),
                }
            }
        }
        "todo" => {
            let left = st.todo.items.iter().filter(|i| !i.1).count();
            title(c, ctx, r, &if left > 0 { format!("To-do · {left}") } else { "To-do".into() });
            let typing = ctx.todo_field.focused;
            if !typing {
                let b = Rect::new(r.right() - 16.0, r.y - 3.0, 20.0, 20.0);
                c.icon(icons::PLUS, b.x + 3.0, b.y + 3.0, 14.0, if ctx.hov(Hit::TodoField) { fg } else { sub });
                add_hit(hits, view, b, Hit::TodoField);
            }
            for (row, i) in st.todo.order().into_iter().take(if typing { 2 } else { 3 }).enumerate() {
                let (text, done) = &st.todo.items[i];
                let y = r.y + 19.0 + row as f32 * 19.0 - if typing { 2.0 } else { 0.0 };
                if *done {
                    c.circle(r.x + 6.0, y + 9.0, 6.0, st.accent());
                    c.icon(icons::CHECK, r.x + 2.0, y + 5.0, 8.0, Color::BLACK);
                } else {
                    c.ring(r.x + 6.0, y + 9.0, 5.5, 1.3, if ctx.hov(Hit::TodoToggle(i)) { fg } else { sub });
                }
                c.text(text, r.x + 19.0, y, r.w - 19.0, 18.0, 12.0, 500, Align::Left, if *done { sub } else { fg });
                add_hit(hits, view, Rect::new(r.x - 4.0, y, r.w + 8.0, 19.0), Hit::TodoToggle(i));
            }
            if typing {
                let f = Rect::new(r.x - 6.0, r.bottom() - 20.0, r.w + 12.0, 25.0);
                ctx.todo_field.draw(c, f.x, f.y, f.w, f.h, "New task, then Enter", fg, sub, fg.alpha(0.1));
                add_hit(hits, view, f, Hit::TodoField);
            } else if st.todo.items.is_empty() {
                c.text("Nothing to do", r.x, r.y + 19.0, r.w, 18.0, 12.0, 400, Align::Left, sub);
            }
        }
        "currency" => {
            title(c, ctx, r, &format!("1 {} =", base(st)));
            for (i, (k, v)) in st.widgets.rates.iter().enumerate() {
                pair(c, ctx, r, i, k, &number(*v, if *v < 10.0 { 4 } else { 2 }), fg);
            }
            if st.widgets.rates.is_empty() {
                note(c, ctx, r, r.w, "Loading…");
            }
        }
        "sun" => {
            title(c, ctx, r, "Sun and moon");
            match st.weather.as_ref().filter(|w| !w.sunrise.is_empty()) {
                Some(w) => {
                    c.text(&format!("↑ {}", w.sunrise), r.x, r.y + 22.0, r.w * 0.6, 20.0, 14.0, 700, Align::Left, fg);
                    c.text(&format!("↓ {}", w.sunset), r.x, r.y + 44.0, r.w * 0.6, 20.0, 14.0, 600, Align::Left, sub);
                }
                None => note(c, ctx, r, r.w * 0.55, city_hint(st)),
            }
            let ph = moon(crate::services::reminders::now());
            draw_moon(c, r.right() - 24.0, r.y + 30.0, 19.0, ph as f32, ctx.light());
            c.text(moon_name(ph), r.x + r.w * 0.4, r.bottom() - 15.0, r.w * 0.6, 14.0, 10.0, 500, Align::Right, sub);
        }
        "air" => {
            title(c, ctx, r, "Air quality");
            match st.widgets.air {
                Some(a) => {
                    let (l, col) = match a.aqi {
                        x if x <= 20.0 => ("Good", 0x30d158),
                        x if x <= 40.0 => ("Fair", 0xa3d930),
                        x if x <= 60.0 => ("Moderate", 0xffd60a),
                        x if x <= 80.0 => ("Poor", 0xff9f0a),
                        x if x <= 100.0 => ("Very poor", 0xff453a),
                        _ => ("Extremely poor", 0xbf5af2),
                    };
                    let big = format!("{:.0}", a.aqi);
                    let bw = c.measure(&big, 24.0, 700) + 9.0;
                    c.text(&big, r.x, r.y + 17.0, bw, 32.0, 24.0, 700, Align::Left, fg);
                    c.text(l, r.x + bw, r.y + 20.0, r.w - bw, 28.0, 12.0, 700, Align::Left, Color::hex(col));
                    c.text(&format!("PM2.5 {:.0} · PM10 {:.0} · UV {:.0}", a.pm25, a.pm10, a.uv), r.x, r.y + 57.0, r.w, 16.0, 10.0, 500, Align::Left, sub);
                }
                None => note(c, ctx, r, r.w, city_hint(st)),
            }
        }
        "countdown" => {
            let name = st.cfg.str("countdown_title");
            title(c, ctx, r, if name.is_empty() { "Countdown" } else { name });
            match date(st.cfg.str("countdown_date")) {
                Some(d) => {
                    let s = (d - chrono::Local::now().naive_local()).num_seconds();
                    let big = match s {
                        s if s <= 0 => "It's here!".to_string(),
                        s if s >= 86400 => format!("{} day{}", s / 86400, if s / 86400 == 1 { "" } else { "s" }),
                        s => format!("{} h {} m", s / 3600, s % 3600 / 60),
                    };
                    c.text(&big, r.x, r.y + 18.0, r.w, 30.0, 21.0, 700, Align::Left, fg);
                    c.text(&d.format("%d %b %Y").to_string(), r.x, r.y + 56.0, r.w, 16.0, 11.0, 500, Align::Left, sub);
                }
                None => note(c, ctx, r, r.w, "Set a date in settings"),
            }
        }
        "today" => {
            title(c, ctx, r, "Today");
            let now = chrono::Local::now().naive_local();
            let next: Vec<_> = st.events.iter().flatten().filter(|e| e.end > now).take(3).collect();
            for (i, e) in next.iter().enumerate() {
                let y = r.y + 19.0 + i as f32 * 19.0;
                let at = event_time(st, e, now);
                let tw = c.measure(&at, 11.0, 700) + 7.0;
                c.text(&at, r.x, y, tw, 18.0, 11.0, 700, Align::Left, if at == "Now" { st.accent() } else { Color::hex(0x5b8cff) });
                c.text(&e.title, r.x + tw, y, r.w - tw, 18.0, 12.0, 500, Align::Left, fg);
            }
            if next.is_empty() {
                note(c, ctx, r, r.w, if !st.has_calendar() { "Add your calendar's link in settings" } else if st.no_calendar { "The calendar's link doesn't work" } else if st.events.is_none() { "Loading…" } else { "Nothing today or tomorrow" });
            }
        }
        "note" => {
            title(c, ctx, r, "Note");
            let b = Rect::new(r.x, r.y + 18.0, r.w, r.h - 16.0);
            st.pads.note.draw(c, b, "Write something down…", fg, sub);
            add_hit(hits, view, b, Hit::Note);
        }
        "calc" => {
            title(c, ctx, r, "Calculator");
            let f = Rect::new(r.x - 4.0, r.y + 18.0, r.w + 8.0, 27.0);
            st.pads.calc.draw(c, f.x, f.y, f.w, f.h, "15% of 80", fg, sub, fg.alpha(if ctx.hov(Hit::Calc) { 0.13 } else { 0.09 }));
            add_hit(hits, view, f, Hit::Calc);
            match st.pads.result() {
                Some(v) => c.text(&format!("= {v}"), r.x, r.y + 49.0, r.w, 24.0, 16.0, 700, Align::Left, fg),
                None => c.text(if st.pads.calc.text.is_empty() { "Enter copies the result" } else { "…" }, r.x, r.y + 51.0, r.w, 18.0, 11.0, 500, Align::Left, sub),
            }
        }
        "photos" => match &st.widgets.photo {
            Some(p) => c.image(p, outer.x, outer.y, outer.w, outer.h, 14.0, 1.0),
            None => {
                title(c, ctx, r, "Photos");
                note(c, ctx, r, r.w, if st.cfg.str("photos_dir").is_empty() { "Choose a folder in settings" } else if st.widgets.no_photos { "No pictures in that folder" } else { "Loading…" });
            }
        },
        "batteries" => {
            title(c, ctx, r, "Batteries");
            let mut all: Vec<(String, u8)> = st.sys.battery.map(|b| ("This PC".to_string(), b.0)).into_iter().collect();
            all.extend(st.widgets.batteries.iter().flatten().cloned());
            for (i, (n, p)) in all.iter().take(3).enumerate() {
                pair(c, ctx, r, i, n, &format!("{p}%"), if *p <= 20 { RED } else { GREEN });
            }
            if all.is_empty() {
                note(c, ctx, r, r.w, if st.widgets.batteries.is_none() { "Looking…" } else { "No Bluetooth device reports its battery" });
            }
        }
        "screentime" => {
            title(c, ctx, r, "At the PC today");
            let (active, full) = st.usage.today();
            let t = |s: u64| if s >= 3600 { format!("{} h {} m", s / 3600, s % 3600 / 60) } else { format!("{} m", s / 60) };
            c.text(&t(active), r.x, r.y + 18.0, r.w, 30.0, 21.0, 700, Align::Left, fg);
            c.text(&format!("{} in full screen", t(full)), r.x, r.y + 56.0, r.w, 16.0, 11.0, 500, Align::Left, sub);
        }
        "ping" => {
            title(c, ctx, r, &format!("Ping · {}", st.cfg.str("ping_host")));
            match st.widgets.ping {
                Some(p) => {
                    let (big, col) = match p.ms {
                        Some((ms, _)) => (format!("{ms:.0} ms"), if ms < 60.0 { GREEN } else if ms < 150.0 { Color::hex(0xffd60a) } else { RED }),
                        None => ("No answer".to_string(), RED),
                    };
                    let bw = c.measure(&big, 21.0, 700);
                    c.text(&big, r.x, r.y + 18.0, r.w, 30.0, 21.0, 700, Align::Left, fg);
                    c.circle(r.x + bw + 12.0, r.y + 34.0, 4.0, col);
                    let more = p.ms.map(|m| format!("Jitter {:.0} ms · loss {}%", m.1, p.loss)).unwrap_or("Is the address right?".into());
                    c.text(&more, r.x, r.y + 56.0, r.w, 16.0, 11.0, 500, Align::Left, sub);
                }
                None => note(c, ctx, r, r.w, "Measuring…"),
            }
        }
        "uptime" => {
            title(c, ctx, r, "Websites");
            let sites = strings(st, "uptime_urls", 3);
            for (i, u) in sites.iter().enumerate() {
                let host = u.split_once("://").map(|p| p.1).unwrap_or(u).trim_start_matches("www.").trim_end_matches('/');
                match st.alerts.sites.get(u) {
                    Some((true, ms)) => pair(c, ctx, r, i, host, &format!("{ms:.0} ms"), GREEN),
                    Some((false, _)) => pair(c, ctx, r, i, host, "down", RED),
                    None => pair(c, ctx, r, i, host, "…", sub),
                }
            }
            if sites.is_empty() {
                note(c, ctx, r, r.w, "Add websites to watch in settings");
            }
        }
        "phone" => {
            let hov = ctx.hov(Hit::Phone);
            match &st.phone {
                Some(p) => {
                    // whole pixels per square, or a phone's camera has trouble reading it
                    let (n, dark) = (&p.code.0, &p.code.1);
                    let k = c.scale();
                    let m = (((outer.h - 7.0) * k) / (n + 4) as f32).floor() / k;
                    let side = m * (n + 4) as f32;
                    let (x, y) = (((outer.x + 4.0) * k).round() / k, ((outer.y + (outer.h - side) / 2.0) * k).round() / k);
                    c.fill(x, y, side, side, 6.0, Color::WHITE);
                    for row in 0..*n {
                        let mut col = 0;
                        while col < *n {
                            let from = col;
                            while col < *n && dark[row * n + col] {
                                col += 1;
                            }
                            if col > from {
                                c.fill(x + (from + 2) as f32 * m, y + (row + 2) as f32 * m, (col - from) as f32 * m, m, 0.0, Color::BLACK);
                            }
                            col += 1;
                        }
                    }
                    let tx = x + side + 10.0;
                    let tw = outer.right() - tx - 8.0;
                    c.text("Scan me", tx, r.y + 4.0, tw, 18.0, 12.0, 700, Align::Left, fg);
                    c.text_wrap("On the same Wi‑Fi. Click to stop.", tx, r.y + 24.0, tw, 50.0, 10.5, 400, Align::Left, sub);
                }
                None => {
                    title(c, ctx, r, "Send to phone");
                    c.icon(icons::PHONE, r.x, r.y + 26.0, 26.0, if hov { fg } else { st.accent() });
                    c.text_wrap("Click for a code to scan with your phone", r.x + 38.0, r.y + 24.0, r.w - 38.0, 50.0, 11.0, 500, Align::Left, if hov { fg } else { sub });
                }
            }
            add_hit(hits, view, outer, Hit::Phone);
        }
        "web" => {
            title(c, ctx, r, "Web");
            let all = sites(st);
            let lh = if all.len() > 3 { 15.0 } else { 19.0 };
            for (i, (name, _)) in all.iter().enumerate() {
                let y = r.y + 17.0 + i as f32 * lh;
                let hov = ctx.hov(Hit::Web(i));
                c.icon(icons::GLOBE, r.x, y + lh / 2.0 - 6.0, 12.0, if hov { fg } else { st.accent() });
                c.text(name, r.x + 19.0, y, r.w - 19.0, lh, 12.0, if hov { 600 } else { 500 }, Align::Left, fg);
                add_hit(hits, view, Rect::new(r.x - 4.0, y, r.w + 8.0, lh), Hit::Web(i));
            }
        }
        _ => {}
    }
}

/// "2027-07-01", with or without a time.
pub fn date(s: &str) -> Option<chrono::NaiveDateTime> {
    use chrono::{NaiveDate, NaiveDateTime};
    let s = s.trim().replace('T', " ");
    ["%Y-%m-%d %H:%M", "%Y-%m-%d %H:%M:%S"].iter().find_map(|f| NaiveDateTime::parse_from_str(&s, f).ok()).or_else(|| NaiveDate::parse_from_str(&s, "%Y-%m-%d").ok()?.and_hms_opt(0, 0, 0))
}

/// When an event is, short: "Now", "18:00", "Tomorrow".
pub fn event_time(st: &State, e: &crate::services::calendar::Event, now: chrono::NaiveDateTime) -> String {
    use chrono::Timelike;
    let today = e.start.date() <= now.date();
    match (today, e.all_day) {
        (true, true) => "All day".into(),
        (true, false) if e.start <= now => "Now".into(),
        (true, false) => clock(st, e.start.hour(), e.start.minute()),
        (false, true) => "Tomorrow".into(),
        (false, false) => format!("Tmrw {}", clock(st, e.start.hour(), e.start.minute())),
    }
}

/// The lit part is bounded by the disc's edge and an ellipse that narrows towards the quarters.
fn draw_moon(c: &Canvas, x: f32, y: f32, r: f32, ph: f32, light: bool) {
    c.circle(x, y, r, Color::hex(0x3c3c44));
    let k = (ph * std::f32::consts::TAU).cos(); // 1 new, -1 full
    let side = if ph < 0.5 { 1.0 } else { -1.0 }; // waxing: lit on the right
    let n = 24;
    let at = |i: i32| -std::f32::consts::FRAC_PI_2 + std::f32::consts::PI * i as f32 / n as f32;
    let mut p: Vec<(f32, f32)> = (0..=n).map(|i| (x + side * r * at(i).cos(), y + r * at(i).sin())).collect();
    p.extend((0..=n).rev().map(|i| (x + side * k * r * at(i).cos(), y + r * at(i).sin())));
    c.poly(&p, Color::hex(if light { 0xe3b341 } else { 0xf0ecdc }));
}
