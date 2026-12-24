//! Hide and restore Windows' own taskbar. Same method and state file as 2.5.x: the previous auto-hide
//! setting is saved first, and a tiny guard process puts everything back if Notch ever crashes.
use std::os::windows::process::CommandExt;
use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::{w, PCWSTR};

fn state_file() -> std::path::PathBuf {
    crate::config::data_dir().join("taskbar_state.json")
}

fn all(class: PCWSTR) -> Vec<HWND> {
    let mut out = Vec::new();
    let mut last = None;
    // Notch's own tray window has the same class: only Explorer's count
    while let Ok(h) = unsafe { FindWindowExW(None, last, class, None) } {
        if super::wins::exe_of(h).to_lowercase().ends_with("\\explorer.exe") {
            out.push(h);
        }
        last = Some(h);
    }
    out
}

/// Explorer's main taskbar.
pub fn explorer() -> Option<HWND> {
    all(w!("Shell_TrayWnd")).first().copied()
}

fn trays() -> Vec<HWND> {
    let mut v = all(w!("Shell_TrayWnd"));
    v.extend(all(w!("Shell_SecondaryTrayWnd")));
    v
}

fn bar_data(h: HWND) -> APPBARDATA {
    APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: h, ..Default::default() }
}

fn set_state(h: HWND, state: isize) {
    let mut d = bar_data(h);
    d.lParam = LPARAM(state);
    unsafe {
        SHAppBarMessage(ABM_SETSTATE, &mut d);
    }
}

fn saved() -> Option<isize> {
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(state_file()).ok()?).ok()?;
    v["state"].as_i64().map(|s| s as isize)
}

pub fn hidden_by_us() -> bool {
    state_file().exists()
}

pub fn hide() -> bool {
    let hs = trays();
    let Some(&main) = hs.first() else { return false };
    let before = match saved() {
        Some(s) => s,
        None => {
            let s = unsafe { SHAppBarMessage(ABM_GETSTATE, &mut bar_data(main)) } as isize;
            let tmp = state_file().with_extension("json.tmp");
            if std::fs::write(&tmp, format!("{{\"state\": {s}}}")).and_then(|_| std::fs::rename(&tmp, state_file())).is_err() {
                return false; // without the note we couldn't put it back
            }
            s
        }
    };
    set_state(main, before | ABS_AUTOHIDE as isize); // gives its space back
    for h in hs {
        unsafe {
            let _ = ShowWindow(h, SW_HIDE);
        }
    }
    true
}

/// Explorer shows its taskbar again by itself, always right after `hide` changed its setting.
pub fn keep_hidden() {
    for h in trays() {
        unsafe {
            if IsWindowVisible(h).as_bool() {
                let _ = ShowWindowAsync(h, SW_HIDE);
            }
        }
    }
}

/// Tells us the moment Explorer shows one of its taskbars.
pub struct Watch(HWINEVENTHOOK);

impl Watch {
    pub fn start() -> Option<Watch> {
        let h = explorer()?;
        let mut pid = 0;
        let thread = unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
        let k = unsafe { SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, None, Some(shown), pid, thread, WINEVENT_OUTOFCONTEXT) };
        (!k.is_invalid()).then_some(Watch(k))
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        unsafe {
            let _ = UnhookWinEvent(self.0);
        }
    }
}

unsafe extern "system" fn shown(_: HWINEVENTHOOK, _: u32, h: HWND, object: i32, _: i32, _: u32, _: u32) {
    if object == OBJID_WINDOW.0 && super::wins::class(h).ends_with("TrayWnd") {
        super::host::in_front();
        crate::app::post(|a| a.bars.windows_bar_shown(&a.st));
    }
}

pub fn restore() {
    let hs = trays();
    if let (Some(&h), Some(s)) = (hs.first(), saved()) {
        set_state(h, s);
    }
    for h in hs {
        unsafe {
            let _ = ShowWindow(h, SW_SHOW);
        }
    }
    let _ = std::fs::remove_file(state_file());
}

/// Show Windows' taskbar for a moment, in front.
pub fn peek() {
    if let Some(h) = explorer() {
        unsafe {
            let _ = ShowWindow(h, SW_SHOW);
            let _ = SetForegroundWindow(h);
        }
    }
}

pub fn in_front() -> bool {
    trays().contains(&unsafe { GetForegroundWindow() })
}

pub fn start_guard() -> Option<std::process::Child> {
    let exe = std::env::current_exe().ok()?;
    std::process::Command::new(exe).args(["--guard", &std::process::id().to_string()]).creation_flags(0x0800_0000).spawn().ok()
}

/// `notch.exe --guard PID`: wait for Notch to end, then make sure Windows' taskbar is back.
pub fn guard(pid: u32) {
    unsafe {
        if let Ok(p) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
            WaitForSingleObject(p, INFINITE);
        }
    }
    if hidden_by_us() {
        restore();
    }
}
