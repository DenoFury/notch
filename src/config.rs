//! Settings: the same `settings.json` and keys as Notch 2.5.x, so an update keeps everything.
//! Unknown keys are kept untouched.
use serde_json::{json, Map, Value};
use std::path::PathBuf;

pub fn data_dir() -> PathBuf {
    let dir = std::env::var_os("NOTCH_DATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("Notch"));
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// Tests point this at made-up downloads, notifications and videos instead of the real ones.
pub fn test_path(name: &str) -> Option<PathBuf> {
    std::env::var_os("NOTCH_TEST").map(|d| PathBuf::from(d).join(name))
}

pub fn testing() -> bool {
    test_path("").is_some()
}

fn defaults() -> Value {
    json!({
        "shape": "island", "surface": "black", "accent": "green", "scale": 1.0, "top_margin": 8,
        "open_delay_ms": 120, "show_title_in_pill": true, "hide_in_fullscreen": true,
        "hide_from_capture": false, "position": "center", "island_screens": "main",
        "hud_style": "bar", "pet": "none",
        "launcher_slots": [null, null, null, null, null, null],
        "phone_clipboard": false, "web_pins": [], "record_mic": false, "quiet": false,
        "auto_update": "ask", "update_last_check": 0, "update_skip": "",
        "widgets": ["weather", "system", "progress", "world", "prices", "todo"],
        "desktop_widgets": [], "desktop_positions": {}, "desktop_locked": false,
        "world_clocks": ["New York|America/New_York", "London|Europe/London", "Tokyo|Asia/Tokyo"],
        "countdown_title": "", "countdown_date": "",
        "currency_base": "EUR", "currencies": ["USD", "GBP", "TRY"],
        "tickers": ["BTC-USD", "ETH-USD", "AAPL", "EURUSD=X"], "price_alerts": [], "uptime_urls": [],
        "ping_host": "1.1.1.1", "ics_url": "", "photos_dir": "",
        "day_clock": false, "day_clock_size": 96, "day_clock_color": "#ffffff",
        "wallpaper": false, "wallpaper_video": "", "wallpaper_screens": "main",
        "wallpaper_pause_covered": true, "wallpaper_pause_battery": true,
        "hud_volume": true, "hud_brightness": true, "hud_battery": true, "hud_locks": true,
        "notifications": true, "hud_privacy": true, "hud_audio_device": true, "hud_downloads": true,
        "notification_seconds": 5, "lyrics": true, "clipboard": true, "clipboard_keep": 50,
        "city": "", "fahrenheit": false, "focus_min": 25, "break_min": 5, "clock_24h": true,
        "taskbar": false, "taskbar_hide_windows": true, "taskbar_all_screens": true,
        "taskbar_own_apps": true, "taskbar_dock": true, "taskbar_dock_size": 1.4,
        "taskbar_previews": true, "taskbar_scale": 1.0, "taskbar_space": "autohide", "taskbar_pins": null,
        // new in 3.0
        "glow": true,
        "clipboard_images": true,
        "timer_presets": [5, 25, 50],
        "dnd": false,
        "dnd_schedule": true, "dnd_from": "23:00", "dnd_to": "07:30", "dnd_during_events": false,
        "own_tray": true,
        "tray_shown": {}
    })
}

/// Is this a setting we know?
#[cfg(test)]
pub fn has_default(k: &str) -> bool {
    defaults().get(k).is_some()
}

pub struct Config {
    data: Map<String, Value>,
    defaults: Map<String, Value>,
    path: PathBuf,
    /// Goes up with every change.
    pub rev: u32,
}

impl Config {
    pub fn load() -> Config {
        let path = data_dir().join("settings.json");
        let defaults = match defaults() {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        let data = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .and_then(|v| match v {
                Value::Object(m) => Some(m),
                _ => None,
            })
            .unwrap_or_default();
        Config { data, defaults, path, rev: 0 }
    }

    pub fn get(&self, k: &str) -> &Value {
        self.data.get(k).filter(|v| !v.is_null() || !self.defaults.contains_key(k)).or_else(|| self.defaults.get(k)).unwrap_or(&Value::Null)
    }
    pub fn str(&self, k: &str) -> &str {
        self.get(k).as_str().unwrap_or("")
    }
    pub fn bool(&self, k: &str) -> bool {
        self.get(k).as_bool().unwrap_or(false)
    }
    pub fn num(&self, k: &str) -> f64 {
        self.get(k).as_f64().unwrap_or(0.0)
    }

    /// Change a setting and save right away (written to a temp file first, so a crash can't truncate it).
    pub fn set(&mut self, k: &str, v: Value) -> bool {
        if self.data.get(k) == Some(&v) {
            return false;
        }
        self.data.insert(k.to_string(), v);
        self.rev += 1;
        let tmp = self.path.with_extension("json.tmp");
        match serde_json::to_vec_pretty(&Value::Object(self.data.clone())) {
            Ok(bytes) if std::fs::write(&tmp, &bytes).is_ok() => {
                if std::fs::rename(&tmp, &self.path).is_err() {
                    crate::log::write("settings: could not save");
                }
            }
            _ => crate::log::write("settings: could not save"),
        }
        true
    }
}

/// Surface colours: background RGBA, text, secondary text, divider. Same names as 2.5.x.
pub fn surface(name: &str) -> ([u8; 4], u32, u32, u32) {
    match name {
        "graphite" => ([38, 38, 42, 255], 0xffffff, 0xa5a5ab, 0x3a3a3f),
        "glass" => ([18, 18, 22, 200], 0xffffff, 0xb5b5bb, 0x3b3b42),
        "white" => ([250, 250, 252, 255], 0x111114, 0x6b6b72, 0xe3e3e8),
        "midnight" => ([14, 20, 40, 245], 0xffffff, 0x9aa5c4, 0x26304d),
        "ocean" => ([8, 34, 48, 245], 0xffffff, 0x8fb6c4, 0x1d4a5c),
        "forest" => ([14, 34, 24, 245], 0xffffff, 0x93b8a0, 0x244a33),
        "plum" => ([40, 16, 38, 245], 0xffffff, 0xc09ab8, 0x4e2748),
        "sand" => ([242, 234, 220, 255], 0x2a241b, 0x7d725f, 0xddd2bd),
        "frost" => ([236, 238, 244, 215], 0x111114, 0x62636b, 0xcfd2da),
        _ => ([0, 0, 0, 255], 0xffffff, 0x9a9aa0, 0x262629),
    }
}

/// Accent colour, or None for "album" (taken from the cover).
pub fn accent(name: &str) -> Option<u32> {
    Some(match name {
        "blue" => 0x0a84ff,
        "purple" => 0xbf5af2,
        "pink" => 0xff375f,
        "orange" => 0xff9f0a,
        "teal" => 0x40c8e0,
        "white" => 0xffffff,
        "red" => 0xff453a,
        "yellow" => 0xffd60a,
        "indigo" => 0x5e5ce6,
        "mint" => 0x63e6be,
        "album" => return None,
        _ => 0x30d158,
    })
}
