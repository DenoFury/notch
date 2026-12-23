//! New Windows notifications, read (never written) from Windows' own store with the SQLite that
//! ships in Windows. Only unpackaged apps like this one need the detour: the official way is for
//! Store apps.
use std::ffi::{c_char, c_void, CString};
use std::path::PathBuf;
use windows::Win32::UI::Shell::*;
use windows_core::PCWSTR;

#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub aumid: String,
    pub app: String,
    pub title: String,
    pub body: String,
}

#[link(name = "winsqlite3", kind = "raw-dylib")]
unsafe extern "C" {
    fn sqlite3_open_v2(file: *const c_char, db: *mut *mut c_void, flags: i32, vfs: *const c_char) -> i32;
    fn sqlite3_close(db: *mut c_void) -> i32;
    fn sqlite3_busy_timeout(db: *mut c_void, ms: i32) -> i32;
    fn sqlite3_prepare_v2(db: *mut c_void, sql: *const c_char, n: i32, st: *mut *mut c_void, tail: *mut *const c_char) -> i32;
    fn sqlite3_bind_int64(st: *mut c_void, i: i32, v: i64) -> i32;
    fn sqlite3_step(st: *mut c_void) -> i32;
    fn sqlite3_column_int64(st: *mut c_void, i: i32) -> i64;
    fn sqlite3_column_blob(st: *mut c_void, i: i32) -> *const u8;
    fn sqlite3_column_bytes(st: *mut c_void, i: i32) -> i32;
    fn sqlite3_finalize(st: *mut c_void) -> i32;
}
const READONLY: i32 = 1;
const ROW: i32 = 100;

pub fn store() -> PathBuf {
    crate::config::test_path("notifications.db").unwrap_or_else(|| PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join(r"Microsoft\Windows\Notifications\wpndatabase.db"))
}

/// Run a query with one number in it; each row is (id, two texts).
fn query(sql: &str, arg: i64) -> Vec<(i64, String, String)> {
    let mut out = Vec::new();
    let (Ok(file), Ok(sql)) = (CString::new(store().to_string_lossy().as_bytes()), CString::new(sql)) else { return out };
    unsafe {
        let (mut db, mut st) = (std::ptr::null_mut(), std::ptr::null_mut());
        if sqlite3_open_v2(file.as_ptr(), &mut db, READONLY, std::ptr::null()) == 0 {
            sqlite3_busy_timeout(db, 500);
            if sqlite3_prepare_v2(db, sql.as_ptr(), -1, &mut st, std::ptr::null_mut()) == 0 {
                sqlite3_bind_int64(st, 1, arg);
                let text = |i: i32| {
                    let p = sqlite3_column_blob(st, i);
                    if p.is_null() { String::new() } else { String::from_utf8_lossy(std::slice::from_raw_parts(p, sqlite3_column_bytes(st, i) as usize)).into_owned() }
                };
                while sqlite3_step(st) == ROW {
                    out.push((sqlite3_column_int64(st, 0), text(1), text(2)));
                }
            }
            sqlite3_finalize(st);
        }
        sqlite3_close(db);
    }
    out
}

pub fn newest() -> i64 {
    query("select coalesce(max(Id), 0), '', '' from Notification where Id > ?", 0).first().map(|r| r.0).unwrap_or(0)
}

/// Everything that arrived after `seen`, oldest first.
pub fn since(seen: &mut i64) -> Vec<Note> {
    let rows = query("select n.Id, h.PrimaryId, n.Payload from Notification n join NotificationHandler h on h.RecordId = n.HandlerId where n.Type = 'toast' and n.Id > ? order by n.Id", *seen);
    let mut out = Vec::new();
    for (id, aumid, xml) in rows {
        *seen = id.max(*seen);
        let t = texts(&xml);
        if let Some(title) = t.first() {
            out.push(Note { app: app_name(&aumid), aumid, title: title.clone(), body: t[1..].iter().take(2).cloned().collect::<Vec<_>>().join(" ") });
        }
    }
    out
}

/// The lines of a toast: every <text> that isn't the small "via …" line.
fn texts(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(i) = rest.find("<text") {
        rest = &rest[i + 5..];
        if !rest.starts_with(|c: char| c == '>' || c == '/' || c.is_whitespace()) {
            continue;
        }
        let Some(end) = rest.find('>') else { break };
        let tag = &rest[..end];
        rest = &rest[end + 1..];
        if tag.ends_with('/') {
            continue;
        }
        let Some(close) = rest.find("</text>") else { break };
        let t = plain(&rest[..close]);
        rest = &rest[close..];
        if !t.is_empty() && !tag.contains("attribution") {
            out.push(t);
        }
    }
    out
}

fn plain(s: &str) -> String {
    let s = s.trim();
    let mut out = String::new();
    if let Some(c) = s.strip_prefix("<![CDATA[").and_then(|c| c.strip_suffix("]]>")) {
        out.push_str(c);
    } else {
        let mut rest = s;
        while let Some(i) = rest.find('&') {
            out.push_str(&rest[..i]);
            rest = &rest[i..];
            let ent = rest.find(';').filter(|e| *e < 12).map(|e| &rest[1..e]);
            let ch = ent.and_then(|e| match e {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ => {
                    let n = e.strip_prefix('#')?;
                    let n = n.strip_prefix(['x', 'X']).map(|h| u32::from_str_radix(h, 16)).unwrap_or_else(|| n.parse());
                    char::from_u32(n.ok()?)
                }
            });
            match (ch, ent) {
                (Some(c), Some(e)) => {
                    out.push(c);
                    rest = &rest[e.len() + 2..];
                }
                _ => {
                    out.push('&');
                    rest = &rest[1..];
                }
            }
        }
        out.push_str(rest);
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The app's name as the Start menu shows it.
fn app_name(aumid: &str) -> String {
    let p = crate::util::wide_z(&format!(r"shell:AppsFolder\{aumid}"));
    let name = unsafe {
        SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(p.as_ptr()), None).and_then(|i| i.GetDisplayName(SIGDN_NORMALDISPLAY)).ok().map(|s| {
            let t = s.to_string().unwrap_or_default();
            windows::Win32::System::Com::CoTaskMemFree(Some(s.0 as _));
            t
        })
    };
    name.filter(|n| !n.is_empty() && n != aumid).unwrap_or_else(|| {
        let base = aumid.split('!').next().unwrap_or(aumid).split('_').next().unwrap_or(aumid);
        base.rsplit('.').next().unwrap_or(base).to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn toast_text() {
        let x = r#"<toast launch="a"><visual><binding template="ToastGeneric"><text hint-maxLines="1">Alex &amp; Sam</text><text>See you
            at 8 then? &#x1F600;</text><text/><text placement="attribution">via Web</text><textual>no</textual></binding></visual></toast>"#;
        assert_eq!(texts(x), vec!["Alex & Sam", "See you at 8 then? \u{1F600}"]);
        assert_eq!(texts("<text><![CDATA[a < b]]></text><text>5 & 6; &nope;</text>"), vec!["a < b", "5 & 6; &nope;"]);
        assert!(texts("<text>cut off").is_empty() && texts("").is_empty());
    }
}
