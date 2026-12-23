//! One sleeping thread that wakes when Windows reports: an app starting or stopping the microphone
//! or camera, a change in the Downloads folder, or a new notification.
use super::{downloads, notify};
use crate::app::post;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::*;
use windows_core::{PCWSTR, PWSTR};

/// Read notifications at all? Follows the setting.
pub static NOTIFICATIONS: AtomicBool = AtomicBool::new(false);

const CONSENT: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore";

/// An app that is using the microphone or camera right now.
#[derive(Clone, Debug, PartialEq)]
pub struct Using {
    pub name: String,
    /// An app people make calls with.
    pub call: bool,
    /// When it started, as a FILETIME.
    pub since: u64,
}

fn open_key(path: &str, access: REG_SAM_FLAGS) -> Option<HKEY> {
    let p = crate::util::wide_z(path);
    let mut k = HKEY::default();
    unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(p.as_ptr()), None, access, &mut k).ok().ok()? };
    Some(k)
}

fn qword(k: HKEY, sub: &[u16], name: PCWSTR) -> Option<u64> {
    let (mut v, mut n) = (0u64, 8u32);
    unsafe { RegGetValueW(k, PCWSTR(sub.as_ptr()), name, RRF_RT_REG_QWORD, None, Some(&mut v as *mut _ as _), Some(&mut n)).ok().ok()? };
    Some(v)
}

fn running(exe: &str) -> bool {
    unsafe {
        let Ok(s) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return true };
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut found = false;
        let mut more = Process32FirstW(s, &mut e).is_ok();
        while more && !found {
            let n = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
            found = String::from_utf16_lossy(&e.szExeFile[..n]).eq_ignore_ascii_case(exe);
            more = Process32NextW(s, &mut e).is_ok();
        }
        let _ = CloseHandle(s);
        found
    }
}

fn is_call(name: &str) -> bool {
    let n = name.to_lowercase();
    ["discord", "teams", "zoom", "slack", "whatsapp", "telegram", "signal", "skype", "webex", "viber"].iter().any(|a| n.contains(a))
}

/// "C:#Program Files#Discord#Discord.exe" or "Microsoft.WindowsCamera_8wekyb3d8bbwe" as people know it.
/// None when that program isn't running: Windows leaves the entry open if it crashed.
fn pretty(key: &str) -> Option<String> {
    if key.contains('#') {
        let path = key.replace('#', "\\");
        let exe = path.rsplit('\\').next().unwrap_or(&path);
        return running(exe).then(|| crate::util::app_name(&path));
    }
    let base = key.split('_').next().unwrap_or(key);
    let base = base.rsplit('.').next().unwrap_or(base);
    Some(match base {
        "MSTeams" => "Microsoft Teams".into(),
        "WindowsCamera" => "Camera".into(),
        "WindowsSoundRecorder" => "Sound Recorder".into(),
        b => b.trim_end_matches("Desktop").into(),
    })
}

pub fn in_use(cap: &str) -> Vec<Using> {
    let mut out: Vec<Using> = Vec::new();
    for sub in ["", r"\NonPackaged"] {
        let Some(k) = open_key(&format!(r"{CONSENT}\{cap}{sub}"), KEY_READ) else { continue };
        for i in 0.. {
            let mut name = [0u16; 512];
            let mut n = name.len() as u32;
            unsafe {
                if RegEnumKeyExW(k, i, Some(PWSTR(name.as_mut_ptr())), &mut n, None, None, None, None).is_err() {
                    break;
                }
            }
            let start = qword(k, &name, windows_core::w!("LastUsedTimeStart")).unwrap_or(0);
            if start == 0 || qword(k, &name, windows_core::w!("LastUsedTimeStop")) != Some(0) {
                continue;
            }
            if let Some(p) = pretty(&String::from_utf16_lossy(&name[..n as usize])) {
                if !out.iter().any(|u| u.name == p) {
                    out.push(Using { call: is_call(&p), name: p, since: start });
                }
            }
        }
        unsafe {
            let _ = RegCloseKey(k);
        }
    }
    out
}

fn watch_dir(dir: &std::path::Path, what: FILE_NOTIFY_CHANGE) -> Option<HANDLE> {
    let p = crate::util::wide_z(&dir.to_string_lossy());
    unsafe { FindFirstChangeNotificationW(PCWSTR(p.as_ptr()), false, what).ok().filter(|h| !h.is_invalid()) }
}

pub fn start(folder: PathBuf) {
    std::thread::spawn(move || unsafe {
        super::controls::com();
        let first = downloads::partial(&folder);
        post(move |a| a.on_downloads(first, true));
        let (mic, cam) = (in_use("microphone"), in_use("webcam"));
        post(move |a| a.on_privacy(mic, cam, true));
        let mut seen = notify::newest();

        let keys: Vec<HKEY> = ["microphone", "webcam"].iter().filter_map(|c| open_key(&format!(r"{CONSENT}\{c}"), KEY_NOTIFY)).collect();
        let arm = |ev: HANDLE| {
            for k in &keys {
                let _ = RegNotifyChangeKeyValue(*k, true, REG_NOTIFY_CHANGE_LAST_SET | REG_NOTIFY_CHANGE_NAME, Some(ev), true);
            }
        };
        #[derive(Clone, Copy)]
        enum Src {
            Privacy,
            Files,
            Notes,
        }
        let mut handles: Vec<(HANDLE, Src)> = Vec::new();
        if let Ok(ev) = CreateEventW(None, false, false, None) {
            arm(ev);
            handles.push((ev, Src::Privacy));
        }
        if let Some(h) = watch_dir(&folder, FILE_NOTIFY_CHANGE_FILE_NAME) {
            handles.push((h, Src::Files));
        }
        if let Some(h) = notify::store().parent().and_then(|d| watch_dir(d, FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_SIZE | FILE_NOTIFY_CHANGE_FILE_NAME)) {
            handles.push((h, Src::Notes));
        }
        let raw: Vec<HANDLE> = handles.iter().map(|h| h.0).collect();
        loop {
            let on = NOTIFICATIONS.load(Ordering::Relaxed);
            // Windows can be slow to report writes to a database that stays open, so look now and then too
            let r = WaitForMultipleObjects(&raw, false, if on { 30_000 } else { INFINITE });
            if r == WAIT_FAILED {
                crate::log::write("watch: stopped");
                return;
            }
            let src = handles.get((r.0 - WAIT_OBJECT_0.0) as usize).copied();
            match src {
                Some((ev, Src::Privacy)) => {
                    std::thread::sleep(Duration::from_millis(150)); // both values get written
                    arm(ev);
                    let (mic, cam) = (in_use("microphone"), in_use("webcam"));
                    post(move |a| a.on_privacy(mic, cam, false));
                }
                Some((h, Src::Files)) => {
                    std::thread::sleep(Duration::from_millis(250)); // a finished file gets renamed
                    let _ = FindNextChangeNotification(h);
                    let list = downloads::partial(&folder);
                    post(move |a| a.on_downloads(list, false));
                }
                other => {
                    if let Some((h, _)) = other {
                        std::thread::sleep(Duration::from_millis(200));
                        let _ = FindNextChangeNotification(h);
                    }
                    if on {
                        let new = notify::since(&mut seen);
                        if !new.is_empty() {
                            post(move |a| a.on_notes(new));
                        }
                    } else {
                        seen = notify::newest();
                    }
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names() {
        assert_eq!(pretty("5319275A.WhatsAppDesktop_cv1g1gvanyjgm").as_deref(), Some("WhatsApp"));
        assert_eq!(pretty("MSTeams_8wekyb3d8bbwe").as_deref(), Some("Microsoft Teams"));
        assert_eq!(pretty("C:#nowhere#not-running-here.exe"), None);
        assert!(is_call("Discord") && is_call("Microsoft Teams") && !is_call("Google Chrome"));
    }
}
