//! A looping video behind the desktop icons. It plays in its own small process (`--wallpaper`), so the
//! video decoder's memory goes back to Windows the moment it is switched off. It pauses while a window
//! covers it or on battery, and after two covered minutes it unloads the video.
use crate::app::App;
use crate::config::Config;
use crate::screens::{self, Screen};
use crate::taskbar::wins;
use std::cell::{Cell, RefCell};
use std::os::windows::process::CommandExt;
use std::rc::Rc;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::{implement, w, Interface, Result, BOOL, BSTR};

const UNLOAD: Duration = Duration::from_secs(120);

// ---------------------------------------------------------------- in Notch itself

#[derive(Default)]
pub struct Wallpaper {
    child: Option<std::process::Child>,
    /// What it was started with.
    with: String,
}

impl App {
    /// Start, stop or restart the video to match the settings.
    pub fn sync_wallpaper(&mut self) {
        let c = &self.st.cfg;
        let keys = ["wallpaper_video", "wallpaper_screens", "wallpaper_pause_covered", "wallpaper_pause_battery"];
        let on = c.bool("wallpaper") && std::path::Path::new(c.str("wallpaper_video")).is_file();
        let with = if on { keys.map(|k| c.get(k).to_string()).join("|") } else { String::new() };
        if with == self.wallpaper.with {
            return;
        }
        self.wallpaper.stop();
        if on {
            self.wallpaper.child = std::env::current_exe()
                .and_then(|e| std::process::Command::new(e).args(["--wallpaper", &std::process::id().to_string()]).creation_flags(0x0800_0000).spawn())
                .map_err(|e| crate::log::write(&format!("wallpaper: {e}")))
                .ok();
        }
        self.wallpaper.with = with;
    }
}

impl Wallpaper {
    pub fn stop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
            unsafe {
                // the desktop paints its own picture where the video was
                if let Ok(p) = FindWindowW(w!("Progman"), None) {
                    let _ = RedrawWindow(Some(p), None, None, RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN | RDW_UPDATENOW);
                }
            }
        }
        self.with.clear();
    }
}

// ---------------------------------------------------------------- in the process that plays

#[implement(IMFMediaEngineNotify)]
struct Notify {
    hwnd: isize,
}

const WM_ENGINE: u32 = WM_APP + 1;

impl IMFMediaEngineNotify_Impl for Notify_Impl {
    fn EventNotify(&self, event: u32, p1: usize, p2: u32) -> Result<()> {
        if matches!(MF_MEDIA_ENGINE_EVENT(event as i32), MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA | MF_MEDIA_ENGINE_EVENT_ERROR | MF_MEDIA_ENGINE_EVENT_FIRSTFRAMEREADY) {
            unsafe {
                let _ = PostMessageW(Some(HWND(self.hwnd as _)), WM_ENGINE, WPARAM(event as usize), LPARAM(((p1 as isize) << 32) | p2 as isize));
            }
        }
        Ok(())
    }
}

struct View {
    screen: Screen,
    hwnd: HWND,
    engine: IMFMediaEngineEx,
    loaded: Cell<bool>,
    playing: Cell<bool>,
    hidden: Cell<Option<Instant>>,
    at: Cell<f64>,
}

struct Player {
    layer: HWND,
    video: String,
    views: Vec<View>,
    covered: bool,
    battery: bool,
}

thread_local! {
    static PLAYER: RefCell<Option<Rc<Player>>> = const { RefCell::new(None) };
}

/// The window Windows paints the wallpaper in, under the icons.
fn layer() -> Option<HWND> {
    unsafe extern "system" fn older(h: HWND, lp: LPARAM) -> BOOL {
        unsafe {
            if FindWindowExW(Some(h), None, w!("SHELLDLL_DefView"), None).is_ok() {
                if let Ok(l) = FindWindowExW(None, Some(h), w!("WorkerW"), None) {
                    *(lp.0 as *mut Option<HWND>) = Some(l);
                }
            }
        }
        BOOL(1)
    }
    unsafe {
        let prog = FindWindowW(w!("Progman"), None).ok()?;
        SendMessageTimeoutW(prog, 0x052C, WPARAM(0xD), LPARAM(1), SMTO_NORMAL, 1000, None); // asks for that window
        if let Ok(l) = FindWindowExW(Some(prog), None, w!("WorkerW"), None) {
            return Some(l);
        }
        let mut found: Option<HWND> = None;
        let _ = EnumWindows(Some(older), LPARAM(&mut found as *mut _ as isize));
        found
    }
}

extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if m == WM_ENGINE {
        if let Some(p) = PLAYER.with(|p| p.borrow().clone()) {
            p.said(h, MF_MEDIA_ENGINE_EVENT(wp.0 as i32), lp.0);
        }
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(h, m, wp, lp) }
}

fn engine(hwnd: HWND, dev: &IMFDXGIDeviceManager) -> Result<IMFMediaEngineEx> {
    unsafe {
        let f: IMFMediaEngineClassFactory = CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)?;
        let mut a = None;
        MFCreateAttributes(&mut a, 4)?;
        let a = a.ok_or(windows_core::Error::from(E_FAIL))?;
        let n: IMFMediaEngineNotify = Notify { hwnd: hwnd.0 as isize }.into();
        a.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &n)?;
        a.SetUnknown(&MF_MEDIA_ENGINE_DXGI_MANAGER, dev)?; // decodes on the graphics card
        a.SetUINT64(&MF_MEDIA_ENGINE_PLAYBACK_HWND, hwnd.0 as u64)?;
        a.SetUINT32(&MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM.0 as u32)?;
        let e = f.CreateInstance(MF_MEDIA_ENGINE_FORCEMUTE.0 as u32, &a)?;
        e.SetMuted(true)?;
        e.SetLoop(true)?;
        e.cast()
    }
}

fn device() -> Result<IMFDXGIDeviceManager> {
    unsafe {
        let mut dev = None;
        D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut dev), None, None)?;
        let dev = dev.ok_or(windows_core::Error::from(E_FAIL))?;
        let _ = dev.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);
        let (mut token, mut m) = (0u32, None);
        MFCreateDXGIDeviceManager(&mut token, &mut m)?;
        let m = m.ok_or(windows_core::Error::from(E_FAIL))?;
        m.ResetDevice(&dev, token)?;
        Ok(m)
    }
}

fn wanted(cfg: &Config) -> Vec<Screen> {
    if cfg.str("wallpaper_screens") == "all" { screens::all() } else { vec![screens::primary()] }
}

impl Player {
    fn new(cfg: &Config) -> Option<Player> {
        let layer = layer()?;
        let dev = device().map_err(|e| crate::log::write(&format!("wallpaper: {e:?}"))).ok()?;
        let hinst = unsafe { GetModuleHandleW(None) }.ok()?;
        let mut views = Vec::new();
        for s in wanted(cfg) {
            unsafe {
                let mut o = RECT::default();
                let _ = GetWindowRect(layer, &mut o); // its corner is the leftmost, topmost screen's
                let (w, h) = (s.rect.right - s.rect.left, s.rect.bottom - s.rect.top);
                let Ok(hwnd) = CreateWindowExW(WS_EX_NOACTIVATE, w!("NotchWallpaper"), None, WS_CHILD, s.rect.left - o.left, s.rect.top - o.top, w, h, Some(layer), None, Some(hinst.into()), None) else { continue };
                match engine(hwnd, &dev) {
                    Ok(engine) => views.push(View { screen: s, hwnd, engine, loaded: Cell::new(false), playing: Cell::new(false), hidden: Cell::new(None), at: Cell::new(0.0) }),
                    Err(e) => {
                        crate::log::write(&format!("wallpaper: {e:?}"));
                        let _ = DestroyWindow(hwnd);
                    }
                }
            }
        }
        (!views.is_empty()).then(|| Player { layer, video: cfg.str("wallpaper_video").into(), views, covered: cfg.bool("wallpaper_pause_covered"), battery: cfg.bool("wallpaper_pause_battery") })
    }

    fn said(&self, h: HWND, event: MF_MEDIA_ENGINE_EVENT, detail: isize) {
        let Some(v) = self.views.iter().find(|v| v.hwnd == h) else { return };
        unsafe {
            match event {
                MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA => {
                    let (mut w, mut h) = (0, 0);
                    if v.engine.GetNativeVideoSize(Some(&mut w), Some(&mut h)).is_ok() && w > 0 && h > 0 {
                        // fill the screen, cutting off what sticks out
                        let (sw, sh) = ((v.screen.rect.right - v.screen.rect.left) as f32, (v.screen.rect.bottom - v.screen.rect.top) as f32);
                        let k = (w as f32 / h as f32) / (sw / sh);
                        let (cx, cy) = if k > 1.0 { ((1.0 - 1.0 / k) / 2.0, 0.0) } else { (0.0, (1.0 - k) / 2.0) };
                        let src = MFVideoNormalizedRect { left: cx, top: cy, right: 1.0 - cx, bottom: 1.0 - cy };
                        let _ = v.engine.UpdateVideoStream(Some(&src), Some(&RECT { left: 0, top: 0, right: sw as i32, bottom: sh as i32 }), None);
                    }
                    if v.at.get() > 0.0 {
                        let _ = v.engine.SetCurrentTime(v.at.get());
                    }
                }
                MF_MEDIA_ENGINE_EVENT_FIRSTFRAMEREADY => {
                    let _ = ShowWindow(v.hwnd, SW_SHOWNOACTIVATE); // no black flash before the picture
                }
                _ => crate::log::write(&format!("wallpaper: the video can't be played ({detail:x})")),
            }
        }
    }

    /// Play what can be seen, pause the rest.
    fn check(&self) {
        let covered = if self.covered { covered() } else { Vec::new() };
        let battery = self.battery && on_battery();
        for v in &self.views {
            let hide = battery || covered.contains(&(v.screen.hmon.0 as isize));
            unsafe {
                if !hide {
                    v.hidden.set(None);
                    if !v.loaded.replace(true) && v.engine.SetSource(&BSTR::from(self.video.as_str())).is_err() {
                        crate::log::write("wallpaper: the video can't be opened");
                    }
                    if !v.playing.replace(true) {
                        let _ = v.engine.Play();
                    }
                    continue;
                }
                let since = v.hidden.get().unwrap_or_else(Instant::now);
                v.hidden.set(Some(since));
                if v.playing.replace(false) {
                    let _ = v.engine.Pause();
                }
                if v.loaded.get() && since.elapsed() > UNLOAD {
                    v.at.set(v.engine.GetCurrentTime());
                    v.loaded.set(false);
                    let _ = v.engine.SetSource(&BSTR::new());
                    let _ = v.engine.Load();
                }
            }
        }
    }

    fn close(&self) {
        for v in &self.views {
            unsafe {
                let _ = v.engine.Shutdown();
                let _ = DestroyWindow(v.hwnd);
            }
        }
    }
}

fn on_battery() -> bool {
    use windows::Win32::System::Power::*;
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s) }.is_ok() && s.ACLineStatus == 0
}

/// Screens mostly hidden behind a window.
fn covered() -> Vec<isize> {
    unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> BOOL {
        unsafe {
            if wins::is_app(h) && !IsIconic(h).as_bool() {
                let m = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
                if wins::fills(h, m).0 {
                    (*(lp.0 as *mut Vec<isize>)).push(m.0 as isize);
                }
            }
        }
        BOOL(1)
    }
    let mut v: Vec<isize> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut v as *mut _ as isize));
    }
    v
}

/// `--wallpaper <Notch's process id>`: runs until Notch ends.
pub fn run(parent: u32) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if MFStartup(MF_VERSION, MFSTARTUP_FULL).is_err() {
            return;
        }
        let Ok(p) = OpenProcess(PROCESS_SYNCHRONIZE, false, parent) else { return };
        let p = p.0 as isize;
        std::thread::spawn(move || {
            WaitForSingleObject(HANDLE(p as _), INFINITE);
            let _ = TerminateProcess(GetCurrentProcess(), 0);
        });
        let Ok(hinst) = GetModuleHandleW(None) else { return };
        let wc = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: hinst.into(), lpszClassName: w!("NotchWallpaper"), hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0), ..Default::default() };
        RegisterClassW(&wc);
        let _ = SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS);
        let cfg = Config::load();
        let mut m = MSG::default();
        SetTimer(None, 0, 2000, None);
        loop {
            let now = PLAYER.with(|p| p.borrow().clone());
            match now {
                Some(p) => {
                    // Explorer restarted, or the screens changed: start again
                    let s = wanted(&cfg);
                    let same = s.len() == p.views.len() && s.iter().zip(&p.views).all(|(a, b)| a.hmon == b.screen.hmon && a.rect == b.screen.rect);
                    if same && IsWindow(Some(p.layer)).as_bool() && p.views.iter().all(|v| IsWindow(Some(v.hwnd)).as_bool()) {
                        p.check();
                    } else {
                        p.close();
                        PLAYER.with(|p| p.borrow_mut().take());
                    }
                }
                None => {
                    if let Some(p) = Player::new(&cfg) {
                        p.check();
                        PLAYER.with(|x| *x.borrow_mut() = Some(Rc::new(p)));
                    }
                }
            }
            // until the next tick
            loop {
                if !GetMessageW(&mut m, None, 0, 0).as_bool() {
                    return;
                }
                if m.message == WM_TIMER && m.hwnd.is_invalid() {
                    break;
                }
                let _ = TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
    }
}
