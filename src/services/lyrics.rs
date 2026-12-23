//! Synced lyrics from lrclib.net (same source as 2.5.x), fetched once per song.
use super::net::{enc, get_json};

pub type Lines = Vec<(f64, String)>;

pub fn fetch(title: &str, artist: &str, album: &str, duration: f64) -> Lines {
    let mut q = format!("track_name={}&artist_name={}", enc(title), enc(artist));
    let mut synced: Option<String> = None;
    let mut first = q.clone();
    if !album.is_empty() {
        first.push_str(&format!("&album_name={}", enc(album)));
    }
    if duration > 0.0 {
        first.push_str(&format!("&duration={}", duration.round() as i64));
    }
    if let Ok(v) = get_json(&format!("https://lrclib.net/api/get?{first}")) {
        synced = v.get("syncedLyrics").and_then(|s| s.as_str()).map(String::from);
    }
    if synced.as_deref().unwrap_or("").is_empty() {
        q.truncate(q.len());
        if let Ok(v) = get_json(&format!("https://lrclib.net/api/search?{q}")) {
            synced = v.as_array().and_then(|a| a.iter().take(5).find_map(|h| h.get("syncedLyrics").and_then(|s| s.as_str()).filter(|s| !s.is_empty()).map(String::from)));
        }
    }
    parse(synced.as_deref().unwrap_or(""))
}

/// "[01:23.45] words" lines.
pub fn parse(lrc: &str) -> Lines {
    let mut out = Vec::new();
    for raw in lrc.lines() {
        let l = raw.trim();
        let Some(rest) = l.strip_prefix('[') else { continue };
        let Some(end) = rest.find(']') else { continue };
        let (stamp, text) = (&rest[..end], rest[end + 1..].trim());
        let Some((m, s)) = stamp.split_once(':') else { continue };
        let (Ok(m), Ok(s)) = (m.parse::<f64>(), s.parse::<f64>()) else { continue };
        out.push((m * 60.0 + s, text.to_string()));
    }
    out
}

/// Index of the line being sung at `t` seconds.
pub fn current(lines: &Lines, t: f64) -> Option<usize> {
    let i = lines.partition_point(|(at, _)| *at <= t + 0.25);
    i.checked_sub(1)
}
