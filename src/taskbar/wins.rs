//! Open windows grouped by app, pinned apps, and what can be done with them. Nothing is polled:
//! the shell tells us when windows come, go or become active.
use crate::config::Config;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::{BOOL, Interface, PWSTR};

const SKIP: [&str; 4] = ["textinputhost.exe", "shellexperiencehost.exe", "searchhost.exe", "startmenuexperiencehost.exe"];

pub fn pid_of(h: HWND) -> u32 {
    let mut p = 0;
    unsafe { GetWindowThreadProcessId(h, Some(&mut p)) };
    p
}

pub fn exe_of_pid(pid: u32) -> String {
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let mut b = [0u16; 1024];
        let mut n = b.len() as u32;
        let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(p);
        if ok { String::from_utf16_lossy(&b[..n as usize]) } else { String::new() }
    }
}

/// Every program that runs, by number and file name.
pub fn processes() -> Vec<(u32, String)> {
    use windows::Win32::System::Diagnostics::ToolHelp::*;
    let mut out = Vec::new();
    unsafe {
        let Ok(s) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(s, &mut e).is_ok();
        while more {
            let n = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(e.szExeFile.len());
            out.push((e.th32ProcessID, String::from_utf16_lossy(&e.szExeFile[..n])));
            more = Process32NextW(s, &mut e).is_ok();
        }
        let _ = CloseHandle(s);
    }
    out
}

/// The path, or only the file name for a program with more rights than Notch.
pub fn program(pid: u32) -> String {
    let exe = exe_of_pid(pid);
    if !exe.is_empty() || pid == 0 {
        return exe;
    }
    processes().into_iter().find(|p| p.0 == pid).map(|p| p.1).unwrap_or_default()
}

pub fn exe_of(h: HWND) -> String {
    exe_of_pid(pid_of(h))
}

pub fn title(h: HWND) -> String {
    let mut b = [0u16; 256];
    let n = unsafe { GetWindowTextW(h, &mut b) };
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}

pub fn class(h: HWND) -> String {
    let mut b = [0u16; 128];
    let n = unsafe { GetClassNameW(h, &mut b) };
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}

/// Does this window belong on a taskbar?
pub fn is_app(h: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(h).as_bool() || GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid()) {
            return false;
        }
        let ex = WINDOW_EX_STYLE(GetWindowLongPtrW(h, GWL_EXSTYLE) as u32);
        if (ex.contains(WS_EX_TOOLWINDOW) || ex.contains(WS_EX_NOACTIVATE)) && !ex.contains(WS_EX_APPWINDOW) {
            return false;
        }
        let mut cloaked = 0u32; // on another virtual desktop, or a sleeping Store app
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4);
        cloaked == 0 && GetWindowTextLengthW(h) > 0
    }
}

extern "system" fn collect(h: HWND, lp: LPARAM) -> BOOL {
    unsafe { (*(lp.0 as *mut Vec<HWND>)).push(h) };
    BOOL(1)
}

/// The program behind a window. Store apps live inside a frame window of another program.
fn real(h: HWND) -> (String, u32) {
    let pid = pid_of(h);
    let exe = exe_of_pid(pid);
    if exe.to_lowercase().ends_with("applicationframehost.exe") {
        let mut kids: Vec<HWND> = Vec::new();
        unsafe {
            let _ = EnumChildWindows(Some(h), Some(collect), LPARAM(&mut kids as *mut _ as isize));
        }
        if let Some(k) = kids.into_iter().find(|k| class(*k) == "Windows.UI.Core.CoreWindow") {
            let p = pid_of(k);
            let e = exe_of_pid(p);
            if !e.is_empty() {
                return (e, p);
            }
        }
    }
    (exe, pid)
}

/// Where to get an app's icon. A Store app's program only has a generic one, its tile has the real one.
pub fn icon_source(exe: &str, pid: u32) -> String {
    if exe.to_lowercase().contains("\\windowsapps\\") {
        unsafe {
            if let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                let mut b = [0u16; 256];
                let mut n = b.len() as u32;
                let r = GetApplicationUserModelId(p, &mut n, Some(PWSTR(b.as_mut_ptr())));
                let _ = CloseHandle(p);
                if r.is_ok() && n > 1 {
                    return format!("shell:AppsFolder\\{}", String::from_utf16_lossy(&b[..n as usize - 1]));
                }
            }
        }
    }
    exe.to_string()
}

pub fn shortcut_target(lnk: &str) -> Option<String> {
    unsafe {
        let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let p = crate::util::wide_z(lnk);
        l.cast::<IPersistFile>().ok()?.Load(windows_core::PCWSTR(p.as_ptr()), STGM_READ).ok()?;
        let mut b = [0u16; 1024];
        l.GetPath(&mut b, std::ptr::null_mut(), 0).ok()?;
        let n = b.iter().position(|c| *c == 0)?;
        (n > 0).then(|| String::from_utf16_lossy(&b[..n]))
    }
}

fn stem(path: &str) -> String {
    let f = path.rsplit('\\').next().unwrap_or(path).to_lowercase();
    f.rsplit_once('.').map(|(a, _)| a.to_string()).unwrap_or(f)
}

#[derive(Clone, Debug, Default)]
pub struct Group {
    pub key: String,
    /// What starting it runs: a program or its shortcut.
    pub path: String,
    pub name: String,
    pub pinned: bool,
    pub icon: String,
    /// Window and the screen it's on.
    pub wins: Vec<(isize, isize)>,
}

#[derive(Clone, Debug)]
pub struct Pin {
    pub path: String,
    pub name: String,
    pub lnk: String,
}

pub fn pins(cfg: &Config) -> Vec<Pin> {
    let s = |v: &Value, k: &str| v[k].as_str().unwrap_or("").to_string();
    cfg.get("taskbar_pins").as_array().map(|a| a.iter().map(|p| Pin { path: s(p, "path"), name: s(p, "name"), lnk: s(p, "lnk") }).filter(|p| !p.path.is_empty()).collect()).unwrap_or_default()
}

fn save_pins(cfg: &mut Config, p: &[Pin]) {
    let v: Vec<Value> = p.iter().map(|p| if p.lnk.is_empty() { json!({"path": p.path, "name": p.name}) } else { json!({"path": p.path, "lnk": p.lnk, "name": p.name}) }).collect();
    cfg.set("taskbar_pins", v.into());
}

/// Pins first, in their order, each with its open windows; then everything else that's open.
/// Shortcuts often start a launcher (Discord's is Update.exe), so pins also match by name.
fn arrange(pins: &[Pin], mut open: Vec<Group>, order: &mut Vec<String>, exists: impl Fn(&str) -> bool) -> Vec<Group> {
    let mut out = Vec::new();
    for p in pins {
        let key = p.path.to_lowercase();
        let name = p.name.to_lowercase();
        let own = stem(&key);
        let hit = open.iter().position(|g| g.key == key).or_else(|| {
            open.iter().position(|g| {
                let s = stem(&g.key);
                let n = g.name.to_lowercase();
                n == name || n == own || s == name || s == own || (s.len() >= 4 && name.split_whitespace().any(|w| w == s))
            })
        });
        let start = if !p.lnk.is_empty() && !exists(&p.path) { &p.lnk } else { &p.path };
        out.push(match hit {
            Some(i) => {
                let mut g = open.remove(i);
                if g.key != key {
                    g.path = if p.lnk.is_empty() { p.path.clone() } else { p.lnk.clone() };
                }
                Group { pinned: true, ..g }
            }
            None => Group { key, path: start.clone(), name: p.name.clone(), pinned: true, icon: start.clone(), wins: Vec::new() },
        });
    }
    // the rest stay in the order they first appeared
    order.retain(|k| open.iter().any(|g| g.key == *k));
    for g in &open {
        if !order.contains(&g.key) {
            order.push(g.key.clone());
        }
    }
    open.sort_by_key(|g| order.iter().position(|k| *k == g.key));
    out.extend(open);
    out
}

#[derive(Default)]
pub struct Windows {
    pub groups: Vec<Group>,
    pub active: isize,
    /// Asking for attention.
    pub flash: HashSet<isize>,
    /// Screens with a window over (nearly) all of them, and those with something in full screen.
    pub covered: Vec<isize>,
    pub full: Vec<isize>,
    order: Vec<String>,
    /// Per window: program, icon source.
    known: HashMap<isize, (String, String)>,
    names: HashMap<String, String>,
}

impl Windows {
    pub fn knows(&self, h: isize) -> bool {
        self.known.contains_key(&h)
    }

    pub fn refresh(&mut self, cfg: &mut Config) {
        if cfg.get("taskbar_pins").is_null() {
            save_pins(cfg, &windows_pins());
        }
        let mut wins: Vec<HWND> = Vec::new();
        unsafe {
            let _ = EnumWindows(Some(collect), LPARAM(&mut wins as *mut _ as isize)); // front to back
        }
        wins.retain(|h| is_app(*h));
        // screenshots for the README: no windows of whoever takes them
        #[cfg(debug_assertions)]
        if let Some(only) = crate::config::test_path("apps.txt").and_then(|f| std::fs::read_to_string(f).ok()) {
            wins.retain(|h| only.lines().any(|l| exe_of(*h).to_lowercase().ends_with(l)));
        }
        self.covered.clear();
        self.full.clear();
        let me = std::process::id();
        let mut open: Vec<Group> = Vec::new();
        let mut seen: Vec<isize> = Vec::new();
        for h in &wins {
            let id = h.0 as isize;
            if pid_of(*h) == me {
                continue;
            }
            let (exe, icon) = self.known.entry(id).or_insert_with(|| {
                let (exe, pid) = real(*h);
                let icon = icon_source(&exe, pid);
                (exe, icon)
            }).clone();
            let key = exe.to_lowercase();
            if exe.is_empty() || SKIP.iter().any(|s| key.ends_with(s)) {
                continue;
            }
            let mon = unsafe { MonitorFromWindow(*h, MONITOR_DEFAULTTONEAREST) }.0 as isize;
            if !unsafe { IsIconic(*h) }.as_bool() {
                let (cover, full) = fills(*h, HMONITOR(mon as _));
                if cover && !self.covered.contains(&mon) {
                    self.covered.push(mon);
                }
                if full && !seen.contains(&mon) {
                    self.full.push(mon);
                }
                seen.push(mon); // only the front window of each screen counts as full screen
            }
            match open.iter_mut().find(|g| g.key == key) {
                Some(g) => g.wins.push((id, mon)),
                None => {
                    let name = self.names.entry(exe.clone()).or_insert_with(|| crate::util::app_name(&exe)).clone();
                    open.push(Group { key, path: exe, name, pinned: false, icon, wins: vec![(id, mon)] });
                }
            }
        }
        for g in &mut open {
            g.wins.sort(); // steady order, not front to back
        }
        self.known.retain(|k, _| wins.iter().any(|h| h.0 as isize == *k));
        self.flash.retain(|k| self.known.contains_key(k));
        self.groups = arrange(&pins(cfg), open, &mut self.order, |p| std::path::Path::new(p).exists());
        self.active = unsafe { GetForegroundWindow() }.0 as isize;
        self.flash.remove(&self.active);
    }

    pub fn pin(&mut self, cfg: &mut Config, g: &Group, on: bool) {
        let mut p = pins(cfg);
        p.retain(|x| x.path.to_lowercase() != g.key && x.path.to_lowercase() != g.path.to_lowercase() && (x.lnk.is_empty() || x.lnk != g.path));
        if on {
            p.push(Pin { path: g.path.clone(), name: g.name.clone(), lnk: String::new() });
        }
        save_pins(cfg, &p);
    }

    /// Start it, bring it forward, or minimise it when it's already in front.
    pub fn click(&self, wins: &[isize], path: &str) {
        let front = unsafe { GetForegroundWindow() }.0 as isize;
        match wins {
            [] => crate::util::open(path),
            [h] if *h == front && !unsafe { IsIconic(HWND(*h as _)) }.as_bool() => minimize(*h),
            [h] => activate(*h),
            _ => {
                let next = wins.iter().position(|h| *h == front).map(|i| (i + 1) % wins.len()).unwrap_or(0);
                activate(wins[next]);
            }
        }
    }
}

/// (covers most of its screen, is in full screen)
pub fn fills(h: HWND, mon: HMONITOR) -> (bool, bool) {
    unsafe {
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let mut r = RECT::default();
        if !GetMonitorInfoW(mon, &mut mi).as_bool() || GetWindowRect(h, &mut r).is_err() {
            return (false, false);
        }
        let m = mi.rcMonitor;
        let w = (r.right.min(m.right) - r.left.max(m.left)).max(0) as i64;
        let v = (r.bottom.min(m.bottom) - r.top.max(m.top)).max(0) as i64;
        let area = (m.right - m.left) as i64 * (m.bottom - m.top) as i64;
        let zoomed = IsZoomed(h).as_bool();
        let caption = WINDOW_STYLE(GetWindowLongPtrW(h, GWL_STYLE) as u32).contains(WS_CAPTION);
        let whole = r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom;
        (zoomed || w * v * 100 >= area * 85, whole && !(zoomed && caption))
    }
}

/// What's pinned to Windows' own taskbar, for the first start.
fn windows_pins() -> Vec<Pin> {
    let dir = std::path::PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar");
    let mut l: Vec<_> = std::fs::read_dir(dir).map(|d| d.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk"))).collect()).unwrap_or_default();
    l.sort();
    l.into_iter()
        .map(|p| {
            let lnk = p.to_string_lossy().into_owned();
            let name = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let path = shortcut_target(&lnk).filter(|t| t.to_lowercase().ends_with(".exe")).unwrap_or_else(|| lnk.clone());
            Pin { path, name, lnk }
        })
        .collect()
}

pub fn activate(h: isize) {
    let h = HWND(h as _);
    unsafe {
        if IsIconic(h).as_bool() {
            let _ = ShowWindowAsync(h, SW_RESTORE);
        }
        SwitchToThisWindow(h, true);
    }
}

pub fn minimize(h: isize) {
    unsafe {
        let _ = PostMessageW(Some(HWND(h as _)), WM_SYSCOMMAND, WPARAM(SC_MINIMIZE as usize), LPARAM(0));
    }
}

pub fn close(h: isize) {
    unsafe {
        let _ = PostMessageW(Some(HWND(h as _)), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn open(path: &str, name: &str, n: isize) -> Group {
        Group { key: path.to_lowercase(), path: path.into(), name: name.into(), icon: path.into(), wins: vec![(n, 0)], pinned: false }
    }
    fn pin(path: &str, name: &str, lnk: &str) -> Pin {
        Pin { path: path.into(), name: name.into(), lnk: lnk.into() }
    }
    #[test]
    fn pins_and_open_apps() {
        let pins = [pin(r"C:\D\Update.exe", "Discord", r"C:\D.lnk"), pin(r"C:\W\explorer.exe", "File Explorer", ""), pin(r"C:\X\x.exe", "Xpad", "")];
        let mut order = Vec::new();
        let list = vec![open(r"C:\N\notepad.exe", "Notepad", 1), open(r"C:\W\Explorer.exe", "Windows Explorer", 2), open(r"C:\D\app\Discord.exe", "Discord", 3)];
        let g = arrange(&pins, list, &mut order, |_| true);
        assert_eq!(g.iter().map(|g| (g.name.as_str(), g.pinned, g.wins.len())).collect::<Vec<_>>(), [("Discord", true, 1), ("Windows Explorer", true, 1), ("Xpad", true, 0), ("Notepad", false, 1)]);
        assert_eq!((g[0].path.as_str(), g[0].icon.as_str()), (r"C:\D.lnk", r"C:\D\app\Discord.exe"), "starts like the shortcut, looks like the app");
        // a new app goes last even when it's in front
        let g = arrange(&[], vec![open("b.exe", "B", 9), open(r"C:\N\notepad.exe", "Notepad", 1)], &mut order, |_| true);
        assert_eq!(g[0].name, "Notepad");
    }
}
