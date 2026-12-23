//! Monitors, their work areas and scale.
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::HiDpi::*;
use windows_core::BOOL;

#[derive(Clone, Copy, Debug)]
pub struct Screen {
    pub hmon: HMONITOR,
    pub rect: RECT,
    pub work: RECT,
    pub scale: f32,
    pub primary: bool,
}

impl Screen {
    pub fn center_x(&self) -> i32 {
        (self.rect.left + self.rect.right) / 2
    }
}

fn info(hmon: HMONITOR) -> Option<Screen> {
    unsafe {
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(hmon, &mut mi).as_bool() {
            return None;
        }
        let (mut dx, mut dy) = (96u32, 96u32);
        let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        Some(Screen { hmon, rect: mi.rcMonitor, work: mi.rcWork, scale: dx as f32 / 96.0, primary: mi.dwFlags & 1 != 0 })
    }
}

unsafe extern "system" fn enum_cb(hmon: HMONITOR, _: HDC, _: *mut RECT, lp: LPARAM) -> BOOL {
    let list = unsafe { &mut *(lp.0 as *mut Vec<Screen>) };
    if let Some(s) = info(hmon) {
        list.push(s);
    }
    BOOL(1)
}

pub fn all() -> Vec<Screen> {
    let mut list: Vec<Screen> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(enum_cb), LPARAM(&mut list as *mut _ as isize));
    }
    list.sort_by_key(|s| (!s.primary, s.rect.left));
    list
}

pub fn primary() -> Screen {
    unsafe { info(MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY)) }.unwrap_or(Screen {
        hmon: HMONITOR::default(),
        rect: RECT { left: 0, top: 0, right: 1920, bottom: 1080 },
        work: RECT { left: 0, top: 0, right: 1920, bottom: 1040 },
        scale: 1.0,
        primary: true,
    })
}

/// The screen at a point, or the one closest to it.
pub fn at(p: POINT) -> Screen {
    info(unsafe { MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST) }).unwrap_or_else(primary)
}
