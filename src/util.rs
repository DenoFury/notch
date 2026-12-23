//! Small helpers: local time, wide strings.
use windows::Win32::System::SystemInformation::GetLocalTime;

pub struct LocalTime {
    pub year: u16,
    pub month: u16,
    pub day: u16,
    pub weekday: u16, // 0 = Sunday
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
}

pub fn now_local() -> LocalTime {
    let t = unsafe { GetLocalTime() };
    LocalTime { year: t.wYear, month: t.wMonth, day: t.wDay, weekday: t.wDayOfWeek, hour: t.wHour, minute: t.wMinute, second: t.wSecond }
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

pub fn wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Open a file, folder, URL or URI with its default app.
pub fn open(target: &str) {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let t = wide_z(target);
    unsafe {
        ShellExecuteW(None, windows_core::w!("open"), windows_core::PCWSTR(t.as_ptr()), None, None, SW_SHOWNORMAL);
    }
}

/// Make a shortcut to a program.
pub fn make_shortcut(lnk: &std::path::Path, exe: &std::path::Path) -> bool {
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::*;
    use windows_core::{w, Interface, HSTRING};
    let r = (|| -> windows_core::Result<()> {
        unsafe {
            let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            l.SetPath(&HSTRING::from(exe.as_os_str()))?;
            if let Some(d) = exe.parent() {
                l.SetWorkingDirectory(&HSTRING::from(d.as_os_str()))?;
            }
            l.SetDescription(w!("Notch"))?;
            l.cast::<IPersistFile>()?.Save(&HSTRING::from(lnk.as_os_str()), true)
        }
    })();
    if let Err(e) = &r {
        crate::log::write(&format!("shortcut: {e:?}"));
    }
    r.is_ok()
}

/// Any number from `a` up to `b`. For things that should look natural, not for secrets.
pub fn random(a: u32, b: u32) -> u32 {
    use std::hash::{BuildHasher, Hasher};
    let r = std::hash::RandomState::new().build_hasher().finish();
    a + (r % (b.max(a + 1) - a) as u64) as u32
}

/// Give memory that is free inside our heaps back to Windows.
pub fn tidy_memory() {
    use windows::Win32::System::Memory::*;
    let h = [1u32, 0]; // its version, no flags
    unsafe {
        let _ = HeapSetInformation(None, HeapOptimizeResources, Some(&h as *const _ as _), size_of_val(&h));
    }
}

/// With its first letter in upper case.
pub fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

/// A short stable hash (for names derived from paths).
pub fn fnv(s: &str) -> u32 {
    s.bytes().fold(0x811c9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x01000193))
}

pub fn filetime_now() -> u64 {
    let f = unsafe { windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() };
    (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64
}

/// Whole seconds since a FILETIME.
pub fn since_filetime(t: u64) -> u64 {
    filetime_now().saturating_sub(t) / 10_000_000
}

/// What a program calls itself ("Google Chrome" for chrome.exe), or its file name.
pub fn app_name(path: &str) -> String {
    use windows::Win32::Storage::FileSystem::*;
    use windows_core::{w, PCWSTR};
    let p = wide_z(path);
    let described = unsafe {
        let n = GetFileVersionInfoSizeW(PCWSTR(p.as_ptr()), None);
        let mut b = vec![0u8; n as usize];
        (n > 0 && GetFileVersionInfoW(PCWSTR(p.as_ptr()), None, n, b.as_mut_ptr() as _).is_ok()).then_some(()).and_then(|_| {
            let (mut v, mut len) = (std::ptr::null_mut(), 0u32);
            if !VerQueryValueW(b.as_ptr() as _, w!(r"\VarFileInfo\Translation"), &mut v, &mut len).as_bool() || len < 4 {
                return None;
            }
            let lang = std::slice::from_raw_parts(v as *const u16, 2);
            let key = wide_z(&format!(r"\StringFileInfo\{:04x}{:04x}\FileDescription", lang[0], lang[1]));
            if !VerQueryValueW(b.as_ptr() as _, PCWSTR(key.as_ptr()), &mut v, &mut len).as_bool() || len < 2 {
                return None;
            }
            let t = String::from_utf16_lossy(std::slice::from_raw_parts(v as *const u16, len as usize));
            Some(t.trim_end_matches('\0').trim().to_string())
        })
    };
    described.filter(|t| !t.is_empty() && t.chars().count() < 40).unwrap_or_else(|| {
        let f = path.rsplit('\\').next().unwrap_or(path);
        f.rsplit_once('.').map(|(a, _)| a).unwrap_or(f).to_string()
    })
}
