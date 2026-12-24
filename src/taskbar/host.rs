//! Notch as the notification area. Apps send their tray icons to the front-most window of the class
//! "Shell_TrayWnd"; ours sits in front of Explorer's, keeps a copy and passes everything on. So
//! Explorer always knows every icon too, and if Notch goes away nothing is lost.
//!
//! It has its own thread: other apps wait for the answer, and it must never wait on Notch's windows.
use crate::services::img::{self, Pixels};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::w;

#[derive(Clone, Debug)]
pub struct Icon {
    pub hwnd: isize,
    pub uid: u32,
    pub guid: [u8; 16],
    /// The message it wants its clicks as; 0 when it never said (see quiet.rs).
    callback: u32,
    version: u32,
    pub tip: String,
    pub hidden: bool,
    pub exe: String,
    pub pid: u32,
    pub px: Option<Arc<Pixels>>,
    /// Changes with every new picture.
    pub rev: u32,
    /// Where it's drawn on the screen, for apps that ask.
    pub at: RECT,
}

impl Icon {
    /// One the app itself said nothing about.
    pub fn found(hwnd: isize, uid: u32, guid: [u8; 16], tip: String, exe: String, pid: u32, px: Option<Arc<Pixels>>) -> Icon {
        Icon { hwnd, uid, guid, callback: 0, version: 0, tip, hidden: false, exe, pid, px, rev: 0, at: RECT::default() }
    }
}

static ICONS: Mutex<Vec<Icon>> = Mutex::new(Vec::new());
static HOST: AtomicIsize = AtomicIsize::new(0);
/// How long after the start the apps are asked for their icons, in ms.
const ASK: u128 = 700;
static TOLD: AtomicBool = AtomicBool::new(false);

/// One Shell_NotifyIcon call as it travels between programs (always the 32-bit layout).
#[derive(Debug, Default, PartialEq)]
struct Call {
    what: u32,
    hwnd: isize,
    uid: u32,
    flags: u32,
    callback: u32,
    icon: isize,
    tip: String,
    state: u32,
    mask: u32,
    version: u32,
    guid: [u8; 16],
}

fn parse(b: &[u8]) -> Option<Call> {
    let n = |o: usize| b.get(o..o + 4).map(|v| u32::from_le_bytes([v[0], v[1], v[2], v[3]]));
    // 0 signature, 4 message, then NOTIFYICONDATA: 8 size, 12 window, 16 id, 20 flags, 24 callback,
    // 28 icon, 32 tip[128], 288 state, 292 mask, 296 info[256], 808 version, 812 title[64], 940, 944 guid
    if n(0)? != 0x3475_3423 {
        return None;
    }
    let mut c = Call { what: n(4)?, hwnd: n(12)? as i32 as isize, uid: n(16)?, flags: n(20)?, callback: n(24)?, icon: n(28)? as i32 as isize, ..Default::default() };
    // old programs send a shorter record with a 64-letter tip
    let end = if n(8)? >= 936 { 288 } else { 160 };
    let t: Vec<u16> = b.get(32..end.min(b.len()))?.chunks_exact(2).map(|v| u16::from_le_bytes([v[0], v[1]])).take_while(|v| *v != 0).collect();
    c.tip = String::from_utf16_lossy(&t);
    if end == 288 {
        (c.state, c.mask, c.version) = (n(288)?, n(292)?, n(808)?);
        c.guid = b.get(944..960).and_then(|g| g.try_into().ok()).unwrap_or_default();
    }
    Some(c)
}

/// Volume, network and battery are on Notch's bar already (by their fixed ids).
fn is_windows_own(g: &[u8; 16]) -> bool {
    // {7820AE73…75-23E3-4229-82C1-E41CB67D5B9C}
    matches!(g[0], 0x73..=0x75) && g[1..] == [0xAE, 0x20, 0x78, 0xE3, 0x23, 0x29, 0x42, 0x82, 0xC1, 0xE4, 0x1C, 0xB6, 0x7D, 0x5B, 0x9C]
}

/// Returns whether anything to show changed, or None when it isn't ours and Explorer should answer.
fn apply(list: &mut Vec<Icon>, c: Call, owner: impl FnOnce(isize) -> (String, u32), picture: impl FnOnce(isize) -> Option<Pixels>) -> Option<bool> {
    let has = |f: NOTIFY_ICON_DATA_FLAGS| c.flags & f.0 != 0;
    let guid = if has(NIF_GUID) { c.guid } else { [0; 16] };
    if is_windows_own(&guid) {
        return None;
    }
    let at = list.iter().position(|i| if guid != [0; 16] { i.guid == guid } else { i.hwnd == c.hwnd && i.uid == c.uid });
    match NOTIFY_ICON_MESSAGE(c.what) {
        NIM_DELETE => {
            // one we found ourselves may have a guessed window
            let at = at.or_else(|| {
                let pid = owner(c.hwnd).1;
                list.iter().position(|i| pid != 0 && i.callback == 0 && i.guid != [0; 16] && i.pid == pid)
            });
            list.remove(at?);
            Some(true)
        }
        NIM_SETVERSION => {
            list[at?].version = c.version;
            Some(false)
        }
        NIM_ADD | NIM_MODIFY => {
            let mut new = at.is_none();
            let i = match at {
                Some(i) => i,
                // an icon from before Notch started: take it over once it says what it looks like
                None if c.hwnd != 0 && (NOTIFY_ICON_MESSAGE(c.what) == NIM_ADD || has(NIF_ICON)) => {
                    let (exe, pid) = owner(c.hwnd);
                    list.push(Icon::found(c.hwnd, c.uid, guid, String::new(), exe, pid, None));
                    list.len() - 1
                }
                None => return None,
            };
            let i = &mut list[i];
            // some only name their guid after the first time (WhatsApp)
            if c.hwnd != 0 {
                (i.hwnd, i.uid) = (c.hwnd, c.uid);
            }
            if has(NIF_MESSAGE) {
                i.callback = c.callback;
            }
            if has(NIF_TIP) && i.tip != c.tip {
                i.tip = c.tip;
                new = true;
            }
            if has(NIF_STATE) && c.mask & NIS_HIDDEN.0 != 0 {
                let h = c.state & NIS_HIDDEN.0 != 0;
                new |= h != i.hidden;
                i.hidden = h;
            }
            if has(NIF_ICON) {
                let p = picture(c.icon).map(Arc::new);
                if p.as_ref().map(|p| &p.px) != i.px.as_ref().map(|p| &p.px) {
                    i.px = p;
                    i.rev = i.rev.wrapping_add(1);
                    new = true;
                }
            }
            Some(new)
        }
        _ => None,
    }
}

fn tell() {
    if !TOLD.swap(true, SeqCst) {
        crate::app::post(|a| {
            TOLD.store(false, SeqCst);
            a.bars.tray_changed(&mut a.st);
        });
    }
}

fn forward(m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let mut r = 0usize;
    if let Some(e) = super::winbar::explorer() {
        unsafe {
            SendMessageTimeoutW(e, m, wp, lp, SMTO_ABORTIFHUNG, 4000, Some(&mut r));
        }
    }
    LRESULT(r as isize)
}

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match m {
        WM_COPYDATA if lp.0 != 0 => {
            let cd = unsafe { &*(lp.0 as *const COPYDATASTRUCT) };
            let bytes = if cd.lpData.is_null() { &[][..] } else { unsafe { std::slice::from_raw_parts(cd.lpData as *const u8, cd.cbData as usize) } };
            // where is this icon? answered here, so its menu opens next to the one you clicked
            if cd.dwData == 3 {
                if let Some(r) = whereabouts(bytes) {
                    return r;
                }
            }
            let answer = forward(m, wp, lp);
            if cd.dwData == 1 {
                if let Some(c) = parse(bytes) {
                    let picture = |i: isize| if i == 0 { None } else { img::from_hicon(HICON(i as _)) };
                    let owner = |w: isize| {
                        let pid = super::wins::pid_of(HWND(w as _));
                        (super::wins::program(pid), pid)
                    };
                    let ours = apply(&mut ICONS.lock().unwrap(), c, owner, picture);
                    if let Some(new) = ours {
                        // apps send the same icon again and again
                        if new {
                            tell();
                        }
                        return LRESULT(1);
                    }
                }
            }
            answer
        }
        WM_CLOSE => {
            HOST.store(0, SeqCst);
            unsafe {
                let _ = DestroyWindow(h);
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        // whatever else programs ask of the taskbar is for Explorer
        WM_COMMAND | WM_SYSCOMMAND => forward(m, wp, lp),
        _ if m >= WM_USER && m < 0xC000 => forward(m, wp, lp),
        _ => unsafe { DefWindowProcW(h, m, wp, lp) },
    }
}

unsafe extern "system" fn plain(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(h, m, wp, lp) }
}

/// Shell_NotifyIconGetRect asks twice: 4 is 1 for the position, 2 for the size; 16 window, 20 id, 24 guid.
fn whereabouts(b: &[u8]) -> Option<LRESULT> {
    let n = |o: usize| b.get(o..o + 4).map(|v| u32::from_le_bytes([v[0], v[1], v[2], v[3]]));
    let (which, hwnd, uid) = (n(4)?, n(16)? as i32 as isize, n(20)?);
    let guid: [u8; 16] = b.get(24..40)?.try_into().ok()?;
    let l = ICONS.lock().unwrap();
    let r = l.iter().find(|i| if guid != [0; 16] { i.guid == guid } else { i.hwnd == hwnd && i.uid == uid })?.at;
    let (x, y) = match which {
        1 => (r.left, r.top),
        2 => (r.right - r.left, r.bottom - r.top),
        _ => return None,
    };
    (r.right > r.left).then_some(LRESULT((((y as u32 & 0xffff) << 16) | (x as u32 & 0xffff)) as isize))
}

/// Become the notification area and ask every app to send its icon again. `r`: where the bar is.
pub fn start(r: RECT) {
    if HOST.load(SeqCst) != 0 {
        return;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || unsafe {
        let inst = GetModuleHandleW(None).unwrap_or_default();
        for (c, f) in [(w!("Shell_TrayWnd"), proc as unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT), (w!("TrayNotifyWnd"), plain)] {
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(f), hInstance: inst.into(), lpszClassName: c, ..Default::default() });
        }
        // never shown: programs only look for it
        let h = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("Shell_TrayWnd"), None, WS_POPUP | WS_CLIPCHILDREN | WS_CLIPSIBLINGS, r.left, r.top, r.right - r.left, r.bottom - r.top, None, None, Some(inst.into()), None);
        if let Ok(h) = h {
            let _ = CreateWindowExW(WINDOW_EX_STYLE(0), w!("TrayNotifyWnd"), None, WS_CHILD, 0, 0, r.right - r.left, r.bottom - r.top, Some(h), None, Some(inst.into()), None);
            HOST.store(h.0 as isize, SeqCst);
        }
        let _ = tx.send(());
        let Ok(h) = h else { return crate::log::write("tray: no window") };
        // Explorer comes to the front again a few times after its bar is hidden, and would get the
        // answers: stay ahead of it, and only ask when that's over
        in_front();
        SetTimer(Some(h), 1, 25, None);
        let begun = std::time::Instant::now();
        let mut asked = false;
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            if m.message == WM_TIMER && m.hwnd == h {
                in_front();
                let ms = begun.elapsed().as_millis();
                if ms >= ASK && !asked {
                    asked = true;
                    let _ = SendNotifyMessageW(HWND_BROADCAST, RegisterWindowMessageW(w!("TaskbarCreated")), WPARAM(0), LPARAM(0));
                }
                if ms > 5000 {
                    let _ = KillTimer(Some(h), 1);
                }
                continue;
            }
            DispatchMessageW(&m);
        }
    });
    let _ = rx.recv();
    std::thread::spawn(|| {
        let h = HOST.load(SeqCst);
        // the apps get time to answer; when the PC has just started some take longer
        for wait in [2, 4, 30] {
            std::thread::sleep(std::time::Duration::from_secs(wait));
            if h == 0 || HOST.load(SeqCst) != h {
                return;
            }
            crate::app::post(|a| a.show_icon()); // Notch may have been too busy to answer itself
            let new = super::quiet::find(&every());
            let mut l = ICONS.lock().unwrap();
            let before = l.len();
            for i in new {
                if !l.iter().any(|o| (o.hwnd, o.uid) == (i.hwnd, i.uid) || (i.guid != [0; 16] && o.guid == i.guid)) {
                    l.push(i);
                }
            }
            if l.len() > before {
                drop(l);
                tell();
            }
        }
    });
}

pub fn stop() {
    let h = HOST.load(SeqCst);
    if h != 0 {
        unsafe {
            let _ = SendMessageW(HWND(h as _), WM_CLOSE, None, None);
        }
    }
    ICONS.lock().unwrap().clear();
}

/// Programs find the front-most tray window: make sure that's ours. Cheap when it already is.
pub fn in_front() {
    let h = HOST.load(SeqCst);
    unsafe {
        if h != 0 && FindWindowW(w!("Shell_TrayWnd"), None).is_ok_and(|f| f.0 as isize != h) {
            let _ = SetWindowPos(HWND(h as _), Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
        }
    }
}

/// The icons to show. Those of programs that ended without a goodbye are dropped.
pub fn icons() -> Vec<Icon> {
    let mut l = ICONS.lock().unwrap();
    l.retain(|i| unsafe { IsWindow(Some(HWND(i.hwnd as _))) }.as_bool());
    l.iter().filter(|i| !i.hidden && (i.px.is_some() || !i.tip.is_empty())).cloned().collect()
}

/// Write down who answered, for tests.
#[cfg(debug_assertions)]
pub fn note() {
    let name = |i: &Icon| i.exe.rsplit('\\').next().unwrap_or("").to_string();
    let l = every();
    let said: Vec<_> = l.iter().filter(|i| i.callback != 0).map(name).collect();
    let quiet: Vec<_> = l.iter().filter(|i| i.callback == 0).map(name).collect();
    crate::log::write(&format!("tray: answered {said:?}, found {quiet:?}"));
}

/// All of them, hidden ones too.
pub fn every() -> Vec<Icon> {
    ICONS.lock().unwrap().clone()
}

pub fn moved(hwnd: isize, uid: u32, r: RECT) {
    if let Some(i) = ICONS.lock().unwrap().iter_mut().find(|i| (i.hwnd, i.uid) == (hwnd, uid)) {
        i.at = r;
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Press {
    Left,
    Double,
    Right,
    Middle,
    Hover,
}

/// Pass a click on to the app, the way Explorer does: the app opens its own window or menu.
pub fn click(i: &Icon, p: Press) {
    if i.callback == 0 {
        // through Windows' tray, or by showing it when that doesn't work
        if let Press::Left | Press::Right = p {
            unsafe {
                let _ = AllowSetForegroundWindow(ASFW_ANY); // the click passes through Explorer
            }
            let i = i.clone();
            std::thread::spawn(move || {
                if !super::quiet::press(&i, p == Press::Right) {
                    crate::app::post(|a| a.bars.peek_windows());
                }
            });
        }
        return;
    }
    let h = HWND(i.hwnd as _);
    let mut at = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut at);
        let _ = AllowSetForegroundWindow(i.pid); // or its menu wouldn't close when you click elsewhere
    }
    let send = |m: u32| {
        // version 4 packs the pointer and the id differently
        let (wp, lp) = if i.version >= 4 {
            (((at.y as u32 & 0xffff) << 16 | (at.x as u32 & 0xffff)) as usize, ((i.uid & 0xffff) << 16 | m) as isize)
        } else {
            (i.uid as usize, m as isize)
        };
        unsafe {
            let _ = PostMessageW(Some(h), i.callback, WPARAM(wp), LPARAM(lp));
        }
    };
    let list: &[u32] = match p {
        Press::Left => &[WM_LBUTTONDOWN, WM_LBUTTONUP, NIN_SELECT],
        Press::Double => &[WM_LBUTTONDBLCLK, WM_LBUTTONUP],
        Press::Right => &[WM_RBUTTONDOWN, WM_RBUTTONUP, WM_CONTEXTMENU],
        Press::Middle => &[WM_MBUTTONDOWN, WM_MBUTTONUP],
        Press::Hover => &[WM_MOUSEMOVE],
    };
    for m in list {
        // these two only exist since version 3
        if i.version >= 3 || !matches!(*m, NIN_SELECT | WM_CONTEXTMENU) {
            send(*m);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn record(what: u32, uid: u32, flags: u32, tip: &str) -> Vec<u8> {
        let mut b = vec![0u8; 964];
        let mut put = |o: usize, v: u32| b[o..o + 4].copy_from_slice(&v.to_le_bytes());
        for (o, v) in [(0, 0x3475_3423), (4, what), (8, 956), (12, 77), (16, uid), (20, flags), (24, 1234), (28, 5), (808, 4)] {
            put(o, v);
        }
        for (i, c) in tip.encode_utf16().enumerate() {
            b[32 + i * 2..34 + i * 2].copy_from_slice(&c.to_le_bytes());
        }
        b
    }
    #[test]
    fn life_of_an_icon() {
        let mut l = Vec::new();
        let mut go = |b: Vec<u8>| apply(&mut l, parse(&b).unwrap(), |_| ("a.exe".into(), 1), |_| Some(Pixels { px: vec![9; 4], w: 1, h: 1 })).map(|r| (r, l.clone()));
        let all = (NIF_MESSAGE | NIF_ICON | NIF_TIP).0;
        assert!(go(record(NIM_MODIFY.0, 1, NIF_TIP.0, "x")).is_none(), "unknown: Explorer answers");
        let (_, v) = go(record(NIM_ADD.0, 1, all, "Mail")).unwrap();
        assert_eq!((v[0].tip.as_str(), v[0].callback, v[0].rev), ("Mail", 1234, 1));
        assert!(!go(record(NIM_MODIFY.0, 1, all, "Mail")).unwrap().0, "the same again changes nothing");
        let (_, v) = go(record(NIM_ADD.0, 1, all, "Mail (2)")).unwrap();
        assert_eq!((v.len(), v[0].tip.as_str(), v[0].rev), (1, "Mail (2)", 1), "the same icon, not a second one");
        assert_eq!(go(record(NIM_SETVERSION.0, 1, 0, "")).unwrap().1[0].version, 4);
        assert_eq!(go(record(NIM_ADD.0, 2, all, "Two")).unwrap().1.len(), 2);
        assert_eq!(go(record(NIM_DELETE.0, 1, 0, "")).unwrap().1.len(), 1);
        assert!(go(record(NIM_DELETE.0, 1, 0, "")).is_none());
        // WhatsApp: the first call names its window, later ones only the guid
        let by_guid = |what: u32, hwnd: u32, flags: u32| {
            let mut b = record(what, 0, flags | NIF_GUID.0, "Chat");
            b[12..16].copy_from_slice(&hwnd.to_le_bytes());
            b[944..960].fill(7);
            b
        };
        assert!(go(by_guid(NIM_MODIFY.0, 0, all)).is_none(), "no window to click on");
        go(by_guid(NIM_ADD.0, 88, all));
        let (_, v) = go(by_guid(NIM_MODIFY.0, 0, NIF_TIP.0)).unwrap();
        assert_eq!((v.len(), v[1].hwnd), (2, 88), "it keeps its window");
        assert!(parse(&[1, 2, 3]).is_none() && parse(&vec![0; 964]).is_none());
        assert!(parse(&record(0, 1, 7, "t")[..100]).is_none(), "cut short");
    }
}
