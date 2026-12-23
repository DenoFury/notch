//! Data behind the widgets. Nothing is fetched or measured unless the widget is on screen.
use super::net::{enc, get_json};
use super::reminders::now;
use crate::app::{background, State};
use serde_json::{json, Value};
use std::collections::HashMap;

/// (key, title), in the order the "add" menu lists them. Keys are the same as in 2.5.x.
pub const ALL: [(&str, &str); 20] = [
    ("weather", "Weather"),
    ("system", "System"),
    ("progress", "Progress"),
    ("world", "World clock"),
    ("prices", "Prices"),
    ("todo", "To-do"),
    ("currency", "Exchange rates"),
    ("sun", "Sun and moon"),
    ("air", "Air quality"),
    ("countdown", "Countdown"),
    ("today", "Today's events"),
    ("note", "Note"),
    ("calc", "Calculator"),
    ("photos", "Photos"),
    ("batteries", "Batteries"),
    ("screentime", "Time at the PC"),
    ("ping", "Ping"),
    ("uptime", "Websites up or down"),
    ("phone", "Send to phone"),
    ("web", "Web shortcuts"),
];

/// How many places a widget takes in a row.
pub fn span(key: &str) -> usize {
    if key == "note" { 2 } else { 1 }
}

/// Is there something to choose for it in the settings window?
pub fn has_settings(key: &str) -> bool {
    matches!(key, "weather" | "sun" | "air" | "world" | "prices" | "currency" | "countdown" | "today" | "photos" | "ping" | "uptime" | "web")
}

/// The settings page it is on.
pub fn page(key: &str) -> &'static str {
    if matches!(key, "weather" | "sun" | "air") { "General" } else { "Widgets" }
}

/// Is it on the island or the desktop?
pub fn used(st: &State, key: &str) -> bool {
    chosen(st).contains(&key) || on_desktop(st).contains(&key)
}

/// The web shortcuts: (name, address). Two to start with, as in 2.5.
pub fn sites(st: &State) -> Vec<(String, String)> {
    let v: Vec<(String, String)> = st.cfg.get("web_pins").as_array().map(|a| a.iter().filter_map(|p| Some((p["name"].as_str()?.to_string(), p["url"].as_str()?.to_string()))).collect()).unwrap_or_default();
    if v.is_empty() {
        return vec![("YouTube Music".into(), "https://music.youtube.com/".into()), ("YouTube".into(), "https://www.youtube.com/".into())];
    }
    v.into_iter().filter(|p| p.1.starts_with("https://") || p.1.starts_with("http://")).take(4).collect()
}

/// Open a site in a small window of its own under the island (Edge can do that), or in the browser.
pub fn open_site(url: &str, below: windows::Win32::Foundation::POINT, scale: f32) {
    let edge = ["ProgramFiles(x86)", "ProgramFiles"].iter().filter_map(|v| std::env::var_os(v)).map(|d| std::path::PathBuf::from(d).join(r"Microsoft\Edge\Application\msedge.exe")).find(|p| p.is_file());
    let (w, h) = (900, 560);
    let left = (below.x as f32 / scale) as i32 - w / 2;
    let ok = edge.is_some_and(|e| {
        std::process::Command::new(e)
            .arg(format!("--app={url}"))
            .arg(format!("--window-size={w},{h}"))
            .arg(format!("--window-position={left},{}", (below.y as f32 / scale) as i32))
            .spawn()
            .is_ok()
    });
    if !ok {
        crate::util::open(url);
    }
}

/// The chosen widgets this version can show.
pub fn chosen(st: &State) -> Vec<&'static str> {
    list(st).iter().filter_map(|k| ALL.iter().find(|a| a.0 == k).map(|a| a.0)).collect()
}

/// Those on the desktop.
pub fn on_desktop(st: &State) -> Vec<&'static str> {
    strings(st, "desktop_widgets", 50).iter().filter_map(|k| ALL.iter().find(|a| a.0 == k).map(|a| a.0)).collect()
}

/// Put a widget on the desktop, or take it off.
pub fn pin(st: &mut State, key: &str, on: bool) {
    let mut l = strings(st, "desktop_widgets", 50);
    l.retain(|k| k != key);
    if on {
        l.push(key.into());
    }
    st.cfg.set("desktop_widgets", json!(l));
}

fn list(st: &State) -> Vec<String> {
    st.cfg.get("widgets").as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default()
}

pub fn add(st: &mut State, key: &str) {
    let mut l = list(st);
    if !l.iter().any(|k| k == key) {
        l.push(key.into());
        st.cfg.set("widgets", json!(l));
    }
}

pub fn remove(st: &mut State, key: &str) {
    let mut l = list(st);
    l.retain(|k| k != key);
    st.cfg.set("widgets", json!(l));
}

/// Swap with the neighbour before it.
pub fn earlier(st: &mut State, key: &str) {
    let shown = chosen(st);
    let mut l = list(st);
    let Some(prev) = shown.iter().position(|k| *k == key).and_then(|i| i.checked_sub(1)).map(|i| shown[i]) else { return };
    if let (Some(a), Some(b)) = (l.iter().position(|k| k == key), l.iter().position(|k| k == prev)) {
        l.swap(a, b);
        st.cfg.set("widgets", json!(l));
    }
}

#[derive(Clone, Copy, Default)]
pub struct Quote {
    pub price: f64,
    pub change: f64, // percent since the previous close
}

#[derive(Clone, Copy, Default)]
pub struct Air {
    pub aqi: f64,
    pub pm25: f64,
    pub pm10: f64,
    pub uv: f64,
}

#[derive(Default)]
pub struct Data {
    pub quotes: HashMap<String, Quote>,
    pub rates: Vec<(String, f64)>,
    pub air: Option<Air>,
    pub ping: Option<super::devices::Ping>,
    pub batteries: Option<Vec<(String, u8)>>,
    pub photo: Option<crate::ui::Image>,
    /// The folder can't be read or holds no pictures.
    pub no_photos: bool,
    /// Goes up when something arrives.
    pub rev: u32,
    /// When each feed may be asked again.
    next: HashMap<&'static str, f64>,
}

impl Data {
    /// Settings changed: fetch everything again when it is next seen.
    pub fn again(&mut self) {
        self.next.clear();
        self.rates.clear();
        self.ping = None;
        self.rev += 1;
    }
}

/// A random picture from a folder, small.
fn photo(dir: &str) -> Option<super::img::Pixels> {
    let mut all: Vec<_> = std::fs::read_dir(dir.replace('/', "\\")) // the shell knows no other
        .ok()?
        .flatten()
        .take(5000)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| ["jpg", "jpeg", "png", "webp", "bmp", "gif", "heic", "avif"].contains(&x.to_string_lossy().to_lowercase().as_str())))
        .collect();
    // a file that can't be read is skipped, a few times
    for _ in 0..4 {
        if all.is_empty() {
            return None;
        }
        let p = all.swap_remove(crate::util::random(0, all.len() as u32) as usize);
        if let Some(px) = super::img::file_thumb(&p.to_string_lossy(), 640) {
            let k = (640.0 / px.w as f32).min(1.0);
            return super::img::resize(&px, (px.w as f32 * k) as u32, ((px.h as f32 * k) as u32).max(1));
        }
    }
    None
}

pub fn strings(st: &State, key: &str, max: usize) -> Vec<String> {
    st.cfg.get(key).as_array().map(|a| a.iter().filter_map(|v| v.as_str()).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).take(max).collect()).unwrap_or_default()
}

pub fn base(st: &State) -> String {
    let b = st.cfg.str("currency_base").trim().to_uppercase();
    if b.is_empty() { "EUR".into() } else { b }
}

pub fn quote(symbol: &str) -> Option<Quote> {
    let d = get_json(&format!("https://query1.finance.yahoo.com/v8/finance/chart/{}?range=1d&interval=15m", enc(symbol)));
    let d = d.map_err(|e| crate::log::write(&format!("prices {symbol}: {e}"))).ok()?;
    let m = &d["chart"]["result"][0]["meta"];
    let price = m["regularMarketPrice"].as_f64()?;
    let prev = m["chartPreviousClose"].as_f64().or(m["previousClose"].as_f64()).filter(|p| *p != 0.0);
    Some(Quote { price, change: prev.map(|p| (price / p - 1.0) * 100.0).unwrap_or(0.0) })
}

fn rates(base: &str, to: &[String]) -> Option<Vec<(String, f64)>> {
    let d = get_json(&format!("https://api.frankfurter.app/latest?from={}&to={}", enc(base), enc(&to.join(","))));
    let d = d.map_err(|e| crate::log::write(&format!("rates: {e}"))).ok()?;
    let r = d["rates"].as_object()?;
    Some(to.iter().filter_map(|k| Some((k.clone(), r.get(k)?.as_f64()?))).collect())
}

fn air(lat: f64, lon: f64) -> Option<Air> {
    let d = get_json(&format!("https://air-quality-api.open-meteo.com/v1/air-quality?latitude={lat}&longitude={lon}&current=european_aqi,pm2_5,pm10,uv_index")).ok()?;
    let n = |k: &str| d["current"][k].as_f64().unwrap_or(0.0);
    d["current"]["european_aqi"].as_f64()?;
    Some(Air { aqi: n("european_aqi"), pm25: n("pm2_5"), pm10: n("pm10"), uv: n("uv_index") })
}

/// A failed fetch is tried again after a minute.
fn retry(a: &mut crate::app::App, key: &'static str) {
    a.st.widgets.next.insert(key, now() + 60.0);
}

/// Called while widgets can be seen: refresh whatever `shown` needs and has gone stale.
pub fn feed(st: &mut State, shown: &[&str]) {
    let t = now();
    let due = |st: &mut State, key: &'static str, every: f64| {
        let go = shown.contains(&key) && st.widgets.next.get(key).is_none_or(|n| *n <= t);
        if go {
            st.widgets.next.insert(key, t + every);
        }
        go
    };
    if due(st, "prices", 120.0) {
        let syms = strings(st, "tickers", 4);
        background(
            move || syms.into_iter().map(|s| (quote(&s), s)).collect::<Vec<_>>(),
            |a, got| {
                for (q, s) in got {
                    match q {
                        Some(q) => {
                            a.st.widgets.quotes.insert(s, q);
                        }
                        None => retry(a, "prices"),
                    }
                }
                a.st.widgets.rev += 1;
                    a.island.paint(&a.st);
            },
        );
    }
    if due(st, "currency", 3600.0) {
        let b = base(st);
        let to: Vec<String> = strings(st, "currencies", 3).into_iter().map(|c| c.to_uppercase()).filter(|c| *c != b).collect();
        if !to.is_empty() {
            background(
                move || rates(&b, &to),
                |a, r| {
                    match r {
                        Some(r) => a.st.widgets.rates = r,
                        None => retry(a, "currency"),
                    }
                    a.st.widgets.rev += 1;
                    a.island.paint(&a.st);
                },
            );
        }
    }
    if due(st, "ping", 30.0) {
        let host = st.cfg.str("ping_host").trim().to_string();
        background(
            move || super::devices::ping(&host),
            |a, p| {
                a.st.widgets.ping = Some(p);
                a.st.widgets.rev += 1;
                a.island.paint(&a.st);
            },
        );
    }
    if due(st, "batteries", 300.0) {
        background(super::devices::batteries, |a, b| {
            a.st.widgets.batteries = Some(b);
            a.st.widgets.rev += 1;
            a.island.paint(&a.st);
        });
    }
    if !st.cfg.str("photos_dir").is_empty() && due(st, "photos", 12.0) {
        let dir = st.cfg.str("photos_dir").to_string();
        background(
            move || {
                super::controls::com();
                photo(&dir)
            },
            |a, p| {
                a.st.widgets.no_photos = p.is_none();
                a.st.widgets.photo = p.and_then(|p| crate::ui::Image::from_bgra(&p.px, p.w, p.h));
                a.st.widgets.rev += 1;
                a.island.paint(&a.st);
            },
        );
    }
    if let Some((lat, lon)) = st.weather.as_ref().and_then(|w| w.at) {
        if due(st, "air", 1800.0) {
            background(
                move || air(lat, lon),
                |a, r| {
                    match r {
                        Some(r) => a.st.widgets.air = Some(r),
                        None => retry(a, "air"),
                    }
                    a.st.widgets.rev += 1;
                    a.island.paint(&a.st);
                },
            );
        }
    }
}

// ------------------------------------------------------------------ to-do (`todo.json`, as in 2.5.x)

pub struct Todo {
    pub items: Vec<(String, bool)>,
    /// Goes up with every change.
    pub rev: u32,
}

impl Todo {
    fn file() -> std::path::PathBuf {
        crate::config::data_dir().join("todo.json")
    }
    pub fn load() -> Todo {
        let items = std::fs::read(Self::file())
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default()
            .iter()
            .filter_map(|i| Some((i["t"].as_str()?.to_string(), i["done"].as_bool().unwrap_or(false))))
            .collect();
        Todo { items, rev: 0 }
    }
    fn save(&mut self) {
        self.rev += 1;
        let v: Vec<Value> = self.items.iter().map(|(t, d)| json!({"t": t, "done": d})).collect();
        let (f, tmp) = (Self::file(), Self::file().with_extension("json.tmp"));
        if std::fs::write(&tmp, serde_json::to_vec(&v).unwrap_or_default()).and_then(|_| std::fs::rename(&tmp, &f)).is_err() {
            crate::log::write("to-do: could not save");
        }
    }
    pub fn add(&mut self, t: &str) {
        let t = t.trim();
        if !t.is_empty() {
            self.items.push((t.to_string(), false));
            self.save();
        }
    }
    pub fn toggle(&mut self, i: usize) {
        if let Some(x) = self.items.get_mut(i) {
            x.1 = !x.1;
            self.save();
        }
    }
    pub fn clear_done(&mut self) {
        self.items.retain(|x| !x.1);
        self.save();
    }
    /// Unfinished first, each in the order added.
    pub fn order(&self) -> Vec<usize> {
        let mut v: Vec<usize> = (0..self.items.len()).collect();
        v.sort_by_key(|i| self.items[*i].1);
        v
    }
}

// ------------------------------------------------------------------ small sums

/// Time in a zone like "America/New_York": (hour, minute, day of the month).
pub fn zone_time(zone: &str) -> Option<(u32, u32, u32)> {
    let c = windows::Globalization::Calendar::new().ok()?;
    c.ChangeClock(&windows_core::HSTRING::from("24HourClock")).ok()?;
    c.ChangeTimeZone(&windows_core::HSTRING::from(zone)).ok()?;
    Some((c.Hour().ok()? as u32, c.Minute().ok()? as u32, c.Day().ok()? as u32))
}

/// 0 new moon, 0.5 full, from a known new moon (good to a few hours).
pub fn moon(t: f64) -> f64 {
    ((t - 947_182_440.0) / 86400.0).rem_euclid(29.530588853) / 29.530588853
}

pub fn moon_name(ph: f64) -> &'static str {
    ["New moon", "Waxing crescent", "First quarter", "Waxing gibbous", "Full moon", "Waning gibbous", "Last quarter", "Waning crescent"][(ph * 8.0 + 0.5) as usize % 8]
}

pub fn number(v: f64, dec: usize) -> String {
    let dec = if v.abs() >= 1000.0 { 0 } else { dec };
    let s = format!("{:.dec$}", v.abs());
    let (whole, frac) = s.split_once('.').map(|(a, b)| (a, format!(".{b}"))).unwrap_or((&s, String::new()));
    let mut out = String::new();
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    format!("{}{out}{frac}", if v < 0.0 { "-" } else { "" })
}

pub fn speed(b: f64) -> String {
    if b >= 1048576.0 { format!("{:.1} MB/s", b / 1048576.0) } else { format!("{:.0} KB/s", b / 1024.0) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sums() {
        assert_eq!(number(58199.4, 2), "58,199");
        assert_eq!(number(1234567.0, 2), "1,234,567");
        assert_eq!(number(348.256, 2), "348.26");
        assert_eq!(number(-1.0841, 4), "-1.0841");
        // the reference new moon, then a half and a quarter of a cycle later
        let (t0, month) = (947_182_440.0, 29.530588853 * 86400.0);
        assert_eq!(moon_name(moon(t0 + 60.0)), "New moon");
        assert_eq!(moon_name(moon(t0 + month * 330.5)), "Full moon");
        assert_eq!(moon_name(moon(t0 + month * 330.25)), "First quarter");
        assert_eq!(speed(2.0 * 1048576.0), "2.0 MB/s");
        crate::services::controls::com(); // the app has this on every thread that asks for a time zone
        let (ny, tokyo) = (zone_time("America/New_York").unwrap(), zone_time("Asia/Tokyo").unwrap());
        assert!([13, 14].contains(&((tokyo.0 + 24 - ny.0) % 24)), "Tokyo is 13 or 14 h ahead of New York");
        assert!(zone_time("Not/AZone").is_none());
    }
}
