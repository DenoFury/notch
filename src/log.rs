//! `notch.log` in the data folder (kept under 1 MB).
use std::io::Write;

pub fn write(s: &str) {
    let path = crate::config::data_dir().join("notch.log");
    if std::fs::metadata(&path).map(|m| m.len() > 1_000_000).unwrap_or(false) {
        let _ = std::fs::rename(&path, path.with_extension("log.old"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let t = crate::util::now_local();
        let _ = writeln!(f, "{:04}-{:02}-{:02} {:02}:{:02}:{:02} {s}", t.year, t.month, t.day, t.hour, t.minute, t.second);
    }
}
