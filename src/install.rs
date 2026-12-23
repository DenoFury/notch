//! Setup and the uninstaller. Notch-Setup.exe is this same program under another name: it copies
//! itself to %LOCALAPPDATA%\Programs\Notch as Notch.exe, adds shortcuts and starts it. Everything is
//! under the current user, so it never needs admin rights.
//!
//! `Notch-Setup.exe --silent` is how Notch updates itself (2.5 does it the same way): it only updates
//! an installed Notch, asks nothing, keeps the start-with-Windows choice, and leaves the installed
//! version alone if Windows won't let the new one run.
use crate::config;
use crate::services::updater::who_blocked;
use crate::taskbar::{winbar, wins};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::{w, BOOL, HSTRING, PCWSTR};

const NO_WINDOW: u32 = 0x0800_0000;
const DETACHED: u32 = 0x0000_0008;

fn env(k: &str) -> PathBuf {
    PathBuf::from(std::env::var_os(k).unwrap_or_default())
}

/// Where Setup puts Notch.
pub fn target() -> PathBuf {
    env("LOCALAPPDATA").join(r"Programs\Notch")
}

fn start_menu() -> PathBuf {
    env("APPDATA").join(r"Microsoft\Windows\Start Menu\Programs\Notch.lnk")
}

/// Its entry under Settings > Apps. Test builds can use another one.
fn key() -> HSTRING {
    #[cfg(debug_assertions)]
    if let Ok(k) = std::env::var("NOTCH_KEY") {
        return HSTRING::from(k);
    }
    HSTRING::from(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Notch")
}

/// What to do when started as Setup or the uninstaller: its exit code, or None to run as Notch.
pub fn run(args: &[String]) -> Option<i32> {
    let has = |a: &str| args.iter().any(|x| x == a);
    let me = std::env::current_exe().ok()?;
    let setup = me.file_stem().is_some_and(|n| n.to_string_lossy().to_lowercase().starts_with("notch-setup"));
    if !setup && !has("--uninstall") {
        return None;
    }
    unsafe {
        use windows::Win32::System::LibraryLoader::*;
        // Setup runs from the Downloads folder: never load a DLL that happens to lie next to it
        let _ = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    }
    Some(if setup { install(&me, has("--silent")) } else { uninstall(has("--quiet")) })
}

// ------------------------------------------------------------------ dialogs

struct Ask<'a> {
    title: &'a str,
    text: &'a str,
    /// The button that goes on; None for a dialog that only tells something.
    yes: Option<&'a str>,
    /// A box to tick, and whether it is ticked at first.
    tick: Option<(&'a str, bool)>,
    icon: PCWSTR,
}

/// Returns whether to go on, and the tick.
fn ask(a: Ask) -> (bool, bool) {
    let (title, text) = (HSTRING::from(a.title), HSTRING::from(a.text));
    let yes = HSTRING::from(a.yes.unwrap_or("OK"));
    let tick = HSTRING::from(a.tick.map_or("", |t| t.0));
    let buttons = [TASKDIALOG_BUTTON { nButtonID: IDOK.0, pszButtonText: PCWSTR(yes.as_ptr()) }];
    let mut c = TASKDIALOGCONFIG {
        cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
        dwFlags: TDF_ALLOW_DIALOG_CANCELLATION | TDF_SIZE_TO_CONTENT,
        dwCommonButtons: if a.yes.is_some() { TDCBF_CANCEL_BUTTON } else { TASKDIALOG_COMMON_BUTTON_FLAGS(0) },
        pszWindowTitle: w!("Notch Setup"),
        pszMainInstruction: PCWSTR(title.as_ptr()),
        pszContent: PCWSTR(text.as_ptr()),
        cButtons: 1,
        pButtons: buttons.as_ptr(),
        nDefaultButton: IDOK.0,
        ..Default::default()
    };
    c.Anonymous1.pszMainIcon = a.icon;
    if let Some((_, on)) = a.tick {
        c.pszVerificationText = PCWSTR(tick.as_ptr());
        if on {
            c.dwFlags = c.dwFlags | TDF_VERIFICATION_FLAG_CHECKED; // a packed struct: no reference to it
        }
    }
    unsafe {
        use windows::Win32::System::LibraryLoader::GetModuleHandleW;
        if a.icon.is_null() {
            c.hInstance = GetModuleHandleW(None).unwrap_or_default().into();
            c.Anonymous1.pszMainIcon = PCWSTR(1 as _); // Notch's own icon
        }
        let (mut b, mut t) = (0, BOOL(0));
        let ok = TaskDialogIndirect(&c, Some(&mut b), None, Some(&mut t)).is_ok();
        (ok && b == IDOK.0, t.as_bool())
    }
}

fn tell(title: &str, text: &str, icon: PCWSTR) {
    ask(Ask { title, text, yes: None, tick: None, icon });
}

// ------------------------------------------------------------------ the running copy

/// Close every Notch that runs from `dir`: politely first, so it saves and puts Windows' taskbar back.
fn stop_running(dir: &Path) {
    let dir = dir.to_string_lossy().to_lowercase();
    let me = std::process::id();
    let mut found: Vec<(u32, u32)> = Vec::new(); // process, parent
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return };
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snap, &mut e).is_ok();
        while more {
            let pid = e.th32ProcessID;
            if pid != me && Path::new(&wins::exe_of_pid(pid).to_lowercase()).parent().is_some_and(|p| p.to_string_lossy() == dir) {
                found.push((pid, e.th32ParentProcessID));
            }
            more = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
        let (mut last, mut polite) = (None, false);
        while let Ok(h) = FindWindowExW(None, last, w!("NotchMessages"), None) {
            if found.iter().any(|p| p.0 == wins::pid_of(h)) {
                polite |= PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)).is_ok();
            }
            last = Some(h);
        }
        // then whatever is left, helpers before the Notch that started them (2.5 has no such window)
        let ids: Vec<u32> = found.iter().map(|p| p.0).collect();
        found.sort_by_key(|p| !ids.contains(&p.1));
        for (i, (pid, _)) in found.iter().enumerate() {
            let Ok(p) = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, *pid) else { continue };
            if !polite || WaitForSingleObject(p, if i == 0 { 5000 } else { 1500 }) != WAIT_OBJECT_0 {
                let _ = TerminateProcess(p, 1);
                WaitForSingleObject(p, 3000);
            }
            let _ = CloseHandle(p);
        }
    }
    if !found.is_empty() && winbar::hidden_by_us() {
        winbar::restore();
    }
}

// ------------------------------------------------------------------ setup

/// Try something again for a while: virus scanners briefly lock files they have just seen.
fn patiently<T>(times: u32, wait: u64, mut f: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    let mut n = 1;
    loop {
        match f() {
            Err(_) if n < times => std::thread::sleep(Duration::from_millis(wait)),
            r => return r,
        }
        n += 1;
    }
}

/// Does Windows let this exe start? It only prints its version. Err says why not.
fn can_start(exe: &Path) -> Result<(), String> {
    let mut c = Command::new(exe).arg("--version").creation_flags(NO_WINDOW).stdout(Stdio::null()).spawn().map_err(|e| who_blocked(&e))?;
    let t = Instant::now();
    loop {
        match c.try_wait() {
            Ok(Some(s)) if s.success() => return Ok(()),
            Ok(Some(s)) => return Err(format!("it stopped with code {}", s.code().unwrap_or(-1))),
            _ if t.elapsed() > Duration::from_secs(90) => {
                let _ = c.kill();
                return Err("it didn't respond".into());
            }
            _ => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}

fn start(exe: &Path) -> std::io::Result<()> {
    Command::new(exe).creation_flags(DETACHED).spawn().map(|_| ())
}

/// Tell Notch why a silent update didn't happen, and make sure it runs.
fn gave_up(exe: &Path, why: &str) {
    let note = config::data_dir().join("update_failed.json");
    let _ = std::fs::write(note, serde_json::json!({"version": crate::VERSION, "reason": why}).to_string());
    let _ = start(exe);
}

fn install(me: &Path, silent: bool) -> i32 {
    let dir = target();
    let exe = dir.join("Notch.exe");
    let update = exe.exists();
    if silent && !update {
        return 1;
    }
    let mut startup = crate::settings::startup();
    if !silent {
        let title = if update { format!("Update Notch to version {}?", crate::VERSION) } else { format!("Install Notch {}?", crate::VERSION) };
        let text = if update {
            "Your settings, reminders and history stay as they are.".to_string()
        } else {
            format!("A free island for the top of your screen: music, reminders, clipboard history, widgets and, if you like, a taskbar of its own.\n\nIt goes into {}. No admin rights needed.", dir.display())
        };
        let (go, tick) = ask(Ask { title: &title, text: &text, yes: Some(if update { "Update" } else { "Install" }), tick: Some(("Start Notch when I sign in to Windows", startup || !update)), icon: PCWSTR::null() });
        if !go {
            return 1;
        }
        startup = tick;
    }
    let (stage, old) = (dir.with_extension("new"), dir.with_extension("old"));
    // 1) unpack next to the installed copy, which keeps working meanwhile
    let unpacked = patiently(4, 2000, || {
        let _ = std::fs::remove_dir_all(&stage);
        std::fs::create_dir_all(&stage)?;
        std::fs::write(stage.join("Notch.exe"), std::fs::read(me)?)
    });
    if let Err(e) = unpacked {
        return failed(&exe, silent, &format!("the files couldn't be written ({e})"));
    }
    // 2) make sure Windows lets it start before anything is replaced: Smart App Control can block
    //    a new unsigned version even when the one before ran fine
    if let Err(why) = can_start(&stage.join("Notch.exe")) {
        let _ = std::fs::remove_dir_all(&stage);
        if silent {
            gave_up(&exe, &why);
        } else {
            tell("Windows won't let Notch run", &format!("{}.{}\n\nNotch isn't code-signed yet, and Smart App Control (Windows Security › App & browser control) blocks unsigned apps it doesn't know.", crate::util::capital(&why), if update { " Your installed version was left as it was." } else { "" }), TD_ERROR_ICON);
        }
        return 3;
    }
    // 3) swap the folders
    stop_running(&dir);
    let swapped = patiently(6, 1500, || {
        let _ = std::fs::remove_dir_all(&old);
        std::fs::create_dir_all(&dir)?;
        std::fs::create_dir_all(&old)?;
        move_all(&dir, &old).and_then(|_| move_all(&stage, &dir)).inspect_err(|_| {
            let _ = std::fs::remove_file(&exe);
            let _ = move_all(&old, &dir); // put the working one back
        })
    });
    if let Err(e) = swapped {
        let _ = std::fs::remove_dir_all(&stage);
        return failed(&exe, silent, &format!("the old files couldn't be replaced ({e})"));
    }
    let _ = std::fs::remove_dir_all(&old);
    let _ = std::fs::remove_dir_all(&stage);
    // 4) shortcuts, and its entry in Settings > Apps
    crate::util::make_shortcut(&start_menu(), &exe);
    crate::settings::set_startup_for(startup, &exe);
    register(&exe);
    if let Err(e) = start(&exe) {
        return failed(&exe, silent, &who_blocked(&e));
    }
    if !silent {
        tell(if update { "Notch is updated and running" } else { "Notch is installed and running" }, if update { "Everything is as you left it." } else { "Move the pointer to the top middle of your screen to open the island.\n\nYou'll find Settings behind the gear in it, and in the Notch icon next to the clock. Notch's own taskbar is off until you turn it on there.\n\nTo remove Notch: Windows Settings › Apps › Installed apps." }, PCWSTR::null());
    }
    0
}

/// Move what is in a folder, not the folder: programs started from an older Notch's taskbar may
/// still have it as their working folder, and then Windows doesn't let it be renamed.
fn move_all(from: &Path, to: &Path) -> std::io::Result<()> {
    for e in std::fs::read_dir(from)? {
        let e = e?;
        std::fs::rename(e.path(), to.join(e.file_name()))?;
    }
    Ok(())
}

fn failed(exe: &Path, silent: bool, why: &str) -> i32 {
    if silent {
        gave_up(exe, why);
    } else {
        tell("Setup couldn't finish", &format!("{}.", crate::util::capital(why)), TD_ERROR_ICON);
    }
    2
}

fn register(exe: &Path) {
    let k = key();
    let e = exe.display();
    let set = |name: &str, kind: REG_VALUE_TYPE, data: &[u8]| unsafe {
        let _ = RegSetKeyValueW(HKEY_CURRENT_USER, &k, &HSTRING::from(name), kind.0, Some(data.as_ptr() as _), data.len() as u32);
    };
    let text = |name: &str, v: String| {
        let b: Vec<u8> = crate::util::wide_z(&v).iter().flat_map(|c| c.to_le_bytes()).collect();
        set(name, REG_SZ, &b);
    };
    text("DisplayName", "Notch".into());
    text("DisplayVersion", crate::VERSION.into());
    text("Publisher", "Notch".into());
    text("DisplayIcon", format!("\"{e}\",0"));
    text("InstallLocation", exe.parent().unwrap_or(exe).display().to_string());
    text("UninstallString", format!("\"{e}\" --uninstall"));
    text("QuietUninstallString", format!("\"{e}\" --uninstall --quiet"));
    let kb = std::fs::metadata(exe).map_or(0, |m| m.len() / 1024) as u32;
    for (n, v) in [("NoModify", 1u32), ("NoRepair", 1), ("EstimatedSize", kb)] {
        set(n, REG_DWORD, &v.to_le_bytes());
    }
}

// ------------------------------------------------------------------ uninstaller

fn uninstall(quiet: bool) -> i32 {
    let Ok(exe) = std::env::current_exe() else { return 2 };
    let dir = exe.parent().unwrap_or(&exe).to_path_buf();
    let mut data_too = false;
    if !quiet {
        let (go, tick) = ask(Ask { title: "Remove Notch from this PC?", text: "Windows' own taskbar comes back if Notch had replaced it.", yes: Some("Remove"), tick: Some(("Also delete my Notch settings, reminders, notes and clipboard history", false)), icon: PCWSTR::null() });
        if !go {
            return 1;
        }
        data_too = tick;
    }
    stop_running(&dir);
    let _ = std::fs::remove_file(start_menu());
    let _ = std::fs::remove_file(crate::settings::startup_lnk());
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &key());
        let _ = RegDeleteKeyW(HKEY_CURRENT_USER, &key());
    }
    let data = env("APPDATA").join("Notch");
    if data_too && same(&config::data_dir(), &data) {
        let _ = std::fs::remove_dir_all(&data); // never a folder that NOTCH_DATA points at
    }
    // Only the folder Setup made: a copy run from Downloads must not take Downloads with it.
    if same(&dir, &target()) {
        remove_later(&dir);
    }
    if !quiet {
        tell("Notch has been removed", "", PCWSTR::null());
    }
    0
}

fn same(a: &Path, b: &Path) -> bool {
    a.is_absolute() && a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
}

/// A running program can't delete itself: cmd does it once this one has ended.
fn remove_later(dir: &Path) {
    let system = env("SystemRoot").join("System32");
    let _ = Command::new(system.join("cmd.exe"))
        .raw_arg(format!("/d /c \"for /l %i in (1,1,30) do (ping 127.0.0.1 -n 3 >nul & rmdir /s /q \"{0}\" 2>nul & if not exist \"{0}\" exit)\"", dir.display()))
        .current_dir(system)
        .creation_flags(NO_WINDOW)
        .spawn();
}
