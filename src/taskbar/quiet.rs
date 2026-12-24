//! Icons of apps that never answer when asked to send them again (Spotify, NVIDIA, Vanguard…).
//! Windows remembers every icon it has seen, tells whether one is in its tray right now, and its own
//! tray can be pressed without being shown. So those apps get a place on Notch's bar too, and a click
//! goes through Windows until the app says where it wants its clicks.
use super::host::{self, Icon};
use super::wins;
use crate::services::img;
use std::sync::Arc;
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::{BSTR, GUID, Interface, PCWSTR, PWSTR, w};

/// An icon Windows has seen at some time.
struct Seen {
    path: String, // lower case
    uid: u32,
    guid: Option<GUID>,
    tip: String,
    png: Vec<u8>,
}

fn value(k: HKEY, sub: PCWSTR, name: PCWSTR, kind: REG_ROUTINE_FLAGS) -> Option<Vec<u8>> {
    unsafe {
        let mut n = 0u32;
        RegGetValueW(k, sub, name, kind, None, None, Some(&mut n)).ok().ok()?;
        let mut b = vec![0u8; n as usize];
        RegGetValueW(k, sub, name, kind, None, Some(b.as_mut_ptr() as _), Some(&mut n)).ok().ok()?;
        b.truncate(n as usize);
        Some(b)
    }
}

fn text(b: Vec<u8>) -> String {
    let v: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
    String::from_utf16_lossy(&v)
}

fn seen() -> Vec<Seen> {
    let mut out = Vec::new();
    unsafe {
        let mut k = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, w!(r"Control Panel\NotifyIconSettings"), None, KEY_READ, &mut k).is_err() {
            return out;
        }
        for i in 0.. {
            let mut name = [0u16; 128];
            let mut n = name.len() as u32;
            if RegEnumKeyExW(k, i, Some(PWSTR(name.as_mut_ptr())), &mut n, None, None, None, None).is_err() {
                break;
            }
            let sub = PCWSTR(name.as_ptr());
            let Some(path) = value(k, sub, w!("ExecutablePath"), RRF_RT_REG_SZ) else { continue };
            let guid = value(k, sub, w!("IconGuid"), RRF_RT_REG_SZ).map(text).filter(|g| g.len() == 38);
            out.push(Seen {
                path: text(path).to_lowercase(),
                uid: value(k, sub, w!("UID"), RRF_RT_REG_DWORD).and_then(|b| Some(u32::from_le_bytes(b.try_into().ok()?))).unwrap_or(0),
                guid: guid.and_then(|g| CLSIDFromString(&windows_core::HSTRING::from(g)).ok()),
                tip: value(k, sub, w!("InitialTooltip"), RRF_RT_REG_SZ).map(text).unwrap_or_default(),
                png: value(k, sub, w!("IconSnapshot"), RRF_RT_REG_BINARY).unwrap_or_default(),
            });
        }
        let _ = RegCloseKey(k);
    }
    out
}

/// Whether this icon is in Windows' tray now.
fn there(hwnd: Option<HWND>, uid: u32, guid: Option<GUID>) -> bool {
    let id = NOTIFYICONIDENTIFIER { cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32, hWnd: hwnd.unwrap_or_default(), uID: uid, guidItem: guid.unwrap_or_default() };
    // an icon that's known but doesn't show has no size
    unsafe { Shell_NotifyIconGetRect(&id) }.is_ok_and(|r| r.right > r.left)
}

/// Every window with its program, the ones nobody ever sees included.
fn windows() -> Vec<(HWND, u32)> {
    let mut out = Vec::new();
    for parent in [None, Some(HWND_MESSAGE)] {
        let mut last = None;
        // the list can change while it's read
        while let Ok(h) = unsafe { FindWindowExW(parent, last, None, None) } {
            out.push((h, wins::pid_of(h)));
            last = Some(h);
            if out.len() > 20_000 {
                break;
            }
        }
    }
    out
}

fn bytes(g: &GUID) -> [u8; 16] {
    let mut b = [0u8; 16];
    b[..4].copy_from_slice(&g.data1.to_le_bytes());
    b[4..6].copy_from_slice(&g.data2.to_le_bytes());
    b[6..8].copy_from_slice(&g.data3.to_le_bytes());
    b[8..].copy_from_slice(&g.data4);
    b
}

/// "{6D809377-…}\App\x.exe": the folder is a code, the rest is enough to recognise it.
pub fn tail(p: &str) -> &str {
    p.split_once('}').map(|x| x.1).unwrap_or(p)
}

/// `exe` is a full path, or only a file name when Windows won't say more.
pub fn same_program(exe: &str, tail: &str) -> bool {
    !exe.is_empty() && !tail.is_empty() && if exe.contains('\\') { exe.ends_with(tail) } else { tail.rsplit('\\').next() == Some(exe) }
}

/// The icons in Windows' tray that are missing from `known`. Takes a moment: call it on a worker thread.
pub fn find(known: &[Icon]) -> Vec<Icon> {
    let (all, procs) = (windows(), wins::processes());
    let mut out: Vec<Icon> = Vec::new();
    for s in seen() {
        let tail = tail(&s.path);
        let file = tail.rsplit('\\').next().unwrap_or("");
        if file == "explorer.exe" {
            continue; // Windows' own always answer
        }
        for (pid, _) in procs.iter().filter(|(p, n)| *p != std::process::id() && n.to_lowercase() == file) {
            let exe = wins::program(*pid);
            if !same_program(&exe.to_lowercase(), tail) {
                continue;
            }
            let mine = || all.iter().filter(|w| w.1 == *pid).map(|w| w.0);
            let hwnd = match s.guid {
                Some(g) => {
                    let b = bytes(&g);
                    if known.iter().chain(&out).any(|i| i.guid == b) || !there(None, 0, s.guid) {
                        continue;
                    }
                    // which window it is isn't said; one made for a tray icon is the best guess
                    let named = |h: &HWND| {
                        let c = wins::class(*h).to_lowercase();
                        c.contains("tray") || c.contains("notif")
                    };
                    mine().find(named).or_else(|| mine().next())
                }
                None => mine().find(|h| !known.iter().chain(&out).any(|i| (i.hwnd, i.uid) == (h.0 as isize, s.uid)) && there(Some(*h), s.uid, None)),
            };
            let Some(h) = hwnd else { continue };
            let px = img::decode(&s.png, None).ok().map(Arc::new); // small; icons.rs takes the app's own if that's the same
            out.push(Icon::found(h.0 as isize, s.uid, s.guid.as_ref().map(bytes).unwrap_or_default(), s.tip.clone(), exe, *pid, px));
            break;
        }
    }
    if !out.is_empty() {
        let names: Vec<String> = buttons().into_iter().map(|b| b.1).collect();
        for n in 0..out.len() {
            let others: Vec<&Icon> = known.iter().chain(out.iter().enumerate().filter(|(i, _)| *i != n).map(|(_, o)| o)).collect();
            if let Some(b) = which(&names, &out[n], &others) {
                out[n].tip = names[b].clone();
            } else if out[n].tip.is_empty() {
                out[n].tip = out[n].exe.rsplit('\\').next().unwrap_or("").trim_end_matches(".exe").to_string();
            }
        }
    }
    out
}

/// The icons in Windows' own tray, shown or not, by the names it reads out.
fn buttons() -> Vec<(IUIAutomationElement, String)> {
    let mut out = Vec::new();
    crate::services::controls::com();
    unsafe {
        let Ok(a) = CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER) else { return out };
        let Ok(only) = a.CreatePropertyCondition(UIA_AutomationIdPropertyId, &VARIANT::from(BSTR::from("NotifyItemIcon"))) else { return out };
        for top in [FindWindowW(w!("TopLevelWindowForOverflowXamlIsland"), None).ok(), super::winbar::explorer()].into_iter().flatten() {
            let mut last = None;
            while let Ok(h) = FindWindowExW(Some(top), last, None, None) {
                last = Some(h);
                let Ok(l) = a.ElementFromHandle(h).and_then(|e| e.FindAll(TreeScope_Descendants, &only)) else { continue };
                for i in 0..l.Length().unwrap_or(0) {
                    if let Ok(e) = l.GetElement(i) {
                        let name = e.CurrentName().map(|n| String::from_utf16_lossy(&n)).unwrap_or_default();
                        out.push((e, name));
                    }
                }
            }
        }
    }
    out
}

fn plain(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// Which of Windows' `names` is this icon's: the same text, or else the one nobody else has.
fn which(names: &[String], i: &Icon, others: &[&Icon]) -> Option<usize> {
    let names: Vec<String> = names.iter().map(|n| plain(n)).collect();
    let tip = plain(&i.tip);
    if !tip.is_empty() {
        if let Some(n) = names.iter().position(|n| *n == tip) {
            return Some(n);
        }
    }
    let mut taken: Vec<String> = others.iter().map(|o| plain(&o.tip)).filter(|t| !t.is_empty()).collect();
    let free: Vec<usize> = (0..names.len())
        .filter(|n| match taken.iter().position(|t| *t == names[*n]) {
            Some(t) => {
                taken.remove(t);
                false
            }
            None => !names[*n].is_empty(),
        })
        .collect();
    let path = i.exe.to_lowercase();
    let score = |n: usize| names[n].split(' ').filter(|w| w.len() > 2 && path.contains(*w)).count();
    let best = free.iter().copied().max_by_key(|n| score(*n))?;
    if score(best) > 0 {
        return Some(best);
    }
    let nameless = others.iter().filter(|o| o.tip.is_empty()).count();
    (free.len() == 1 && nameless == 0 && tip.is_empty()).then_some(best)
}

/// Press an icon in Windows' tray. False when it couldn't be found there.
pub fn press(i: &Icon, right: bool) -> bool {
    let all = buttons();
    let known = host::every();
    let others: Vec<&Icon> = known.iter().filter(|o| (o.hwnd, o.uid) != (i.hwnd, i.uid)).collect();
    let names: Vec<String> = all.iter().map(|b| b.1.clone()).collect();
    let Some(n) = which(&names, i, &others) else { return false };
    let e = &all[n].0;
    unsafe {
        if right {
            e.cast::<IUIAutomationElement3>().and_then(|e| e.ShowContextMenu()).is_ok()
        } else {
            e.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId).and_then(|p| p.Invoke()).is_ok()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn icon(tip: &str, exe: &str) -> Icon {
        Icon::found(1, 1, [0; 16], tip.into(), exe.into(), 1, None)
    }
    #[test]
    fn finds_the_right_name() {
        let names: Vec<String> = ["Notch", "Spotify", "Riot Vanguard", "Google Drive", "Mail\r\n2 new"].map(String::from).to_vec();
        let (a, b, c) = (icon("Notch", "n.exe"), icon("Google  Drive", "g.exe"), icon("Mail 2 new", "m.exe"));
        let known = [&a, &b, &c];
        assert_eq!(which(&names, &icon("Spotify", "x.exe"), &known), Some(1), "its own text");
        assert_eq!(which(&names, &icon("", r"C:\Program Files\Riot Vanguard\vgtray.exe"), &known), Some(2), "a word of its folder");
        assert_eq!(which(&names, &icon("", "x.exe"), &known), None, "two are left: don't guess");
        let s = icon("Spotify", "s.exe");
        assert_eq!(which(&names, &icon("", "x.exe"), &[&a, &b, &c, &s]), Some(2), "the only one left");
    }
    #[test]
    fn knows_programs() {
        assert_eq!(tail(r"{6d80-1}\riot\vgtray.exe"), r"\riot\vgtray.exe");
        assert!(same_program(r"c:\program files\riot\vgtray.exe", r"\riot\vgtray.exe"));
        assert!(same_program("vgtray.exe", r"\riot\vgtray.exe"), "only the file name is known");
        assert!(!same_program("tray.exe", r"\riot\vgtray.exe") && !same_program("", "x"));
    }
}
