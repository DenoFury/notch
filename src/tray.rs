//! Notch's own icon in the notification area: click opens the island, right-click = menu.
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const WM_TRAY: u32 = WM_APP + 10;
pub const CMD_SETTINGS: usize = 1;
pub const CMD_QUIT: usize = 2;
pub const CMD_DND: usize = 3;
pub const CMD_OPEN: usize = 4;
pub const CMD_CLOCK: usize = 5;

pub struct Tray {
    hwnd: HWND,
    added: bool,
}

fn icon(size: SYSTEM_METRICS_INDEX) -> Option<HICON> {
    unsafe {
        let hinst = GetModuleHandleW(None).ok()?;
        let s = GetSystemMetrics(size);
        LoadImageW(Some(hinst.into()), windows_core::PCWSTR(1 as _), IMAGE_ICON, s, s, LR_DEFAULTCOLOR | LR_SHARED).ok().map(|h| HICON(h.0))
    }
}

/// Notch's icon for a window that shows on the taskbar.
pub fn window_icon(h: HWND) {
    for (kind, size) in [(ICON_BIG, SM_CXICON), (ICON_SMALL, SM_CXSMICON)] {
        if let Some(i) = icon(size) {
            unsafe {
                SendMessageW(h, WM_SETICON, Some(WPARAM(kind as usize)), Some(LPARAM(i.0 as isize)));
            }
        }
    }
}

fn data(hwnd: HWND) -> NOTIFYICONDATAW {
    let mut nid = NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: 1, ..Default::default() };
    nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    nid.uCallbackMessage = WM_TRAY;
    nid.hIcon = icon(SM_CXSMICON).unwrap_or_default();
    for (i, c) in "Notch".encode_utf16().enumerate() {
        nid.szTip[i] = c;
    }
    nid
}

impl Tray {
    pub fn new(hwnd: HWND) -> Tray {
        let mut t = Tray { hwnd, added: false };
        t.add();
        t
    }

    /// Also called when Explorer restarts (TaskbarCreated), which forgets every icon.
    pub fn add(&mut self) {
        unsafe {
            let nid = data(self.hwnd);
            self.added = Shell_NotifyIconW(NIM_ADD, &nid).as_bool();
        }
    }

    pub fn menu(hwnd: HWND, dnd: bool, clock: bool) -> usize {
        menu(hwnd, &[(CMD_OPEN, "Open the island", false), (CMD_DND, "Do not disturb", dnd), (CMD_CLOCK, "Day clock on the desktop", clock), (CMD_SETTINGS, "Settings", false), (0, "", false), (CMD_QUIT, "Quit Notch", false)])
    }
}

/// A menu at the pointer: (command, label, ticked); command 0 is a separator. Returns the choice, or 0.
/// Blocks with its own message loop, so call it from `app::defer`.
pub fn menu(hwnd: HWND, items: &[(usize, &str, bool)]) -> usize {
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return 0 };
        for (id, label, on) in items {
            let l = crate::util::wide_z(label);
            let flags = if *id == 0 { MF_SEPARATOR } else { MF_STRING | if *on { MF_CHECKED } else { MF_UNCHECKED } };
            let _ = AppendMenuW(m, flags, *id, windows_core::PCWSTR(l.as_ptr()));
        }
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        // the menu only closes on an outside click if our window is in front
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, p.x, p.y, Some(0), hwnd, None);
        let _ = DestroyMenu(m);
        cmd.0 as usize
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        if self.added {
            unsafe {
                let nid = data(self.hwnd);
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            }
        }
    }
}
