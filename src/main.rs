//! Notch 3: a dynamic island, taskbar and widgets for Windows.
#![windows_subsystem = "windows"]
#![recursion_limit = "512"]
mod app;
mod config;
mod desktop;
mod events;
mod front;
mod install;
mod island;
mod log;
mod screens;
mod services;
mod settings;
mod taskbar;
mod tray;
mod ui;
mod util;
mod wallpaper;

use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentProcess, TerminateProcess};
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::w;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() {
    // programs started from Notch inherit this folder, and would keep Notch's own from being updated or removed
    let _ = std::env::set_current_dir(std::env::var_os("USERPROFILE").unwrap_or_else(|| r"C:\".into()));
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--version") {
        // Setup runs this to check that Windows lets the new version start
        #[cfg(debug_assertions)]
        if std::env::var_os("NOTCH_REFUSE").is_some() {
            std::process::exit(5); // a test of what happens then
        }
        println!("{VERSION}");
        return;
    }
    if let Some(pid) = args.iter().position(|a| a == "--guard").and_then(|i| args.get(i + 1)?.parse().ok()) {
        return taskbar::winbar::guard(pid);
    }
    let video = args.iter().position(|a| a == "--wallpaper").and_then(|i| args.get(i + 1)?.parse().ok());
    std::panic::set_hook(Box::new(|p| log::write(&format!("crash: {p}"))));
    if let Some(pid) = video {
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        return wallpaper::run(pid);
    }
    if let Some(code) = install::run(&args) {
        std::process::exit(code);
    }
    unsafe {
        // NOTCH_DATA gives a test copy its own settings and its own single-instance lock
        let lock = format!("Local\\Notch3-{}", util::fnv(&config::data_dir().to_string_lossy()));
        let _mutex = CreateMutexW(None, true, windows_core::PCWSTR(util::wide_z(&lock).as_ptr()));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = windows::Win32::System::Ole::OleInitialize(None); // COM, plus drag and drop
        let Ok(hinst) = GetModuleHandleW(None) else { return };
        let class = w!("NotchMessages");
        let wc = WNDCLASSW { lpfnWndProc: Some(app::wndproc), hInstance: hinst.into(), lpszClassName: class, ..Default::default() };
        RegisterClassW(&wc);
        // a hidden top-level window (not message-only) so it also gets display and Explorer broadcasts
        let Ok(msg) = CreateWindowExW(WS_EX_TOOLWINDOW, class, w!("Notch"), WS_POPUP, 0, 0, 0, 0, None, None, Some(hinst.into()), None) else { return };
        match app::App::new(msg) {
            Ok(a) => app::install(a),
            Err(e) => {
                log::write(&format!("start: {e:?}"));
                return;
            }
        }
        log::write(&format!("Notch {VERSION} started"));
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        app::uninstall();
        // Everything is saved and put back. Unloading Windows' media libraries while their threads still run
        // crashes inside ntdll (and the crash report takes 4 s), so end here instead of returning.
        let _ = TerminateProcess(GetCurrentProcess(), 0);
    }
}
