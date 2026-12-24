//! Notch's taskbar: one bar at the bottom of each screen, with its own notification area.
//! At rest it costs nothing: it repaints when a window opens, closes or becomes active, when the
//! song, volume, charge or tray changes, and each minute.
mod draw;
mod flyout;
pub mod host;
mod icons;
mod keys;
mod preview;
mod quiet;
pub mod winbar;
pub mod wins;

use crate::app::{defer, with_app, State};
use crate::screens::{self, Screen};
use crate::services::media::Cmd;
use crate::ui::{frames::Frames, frames::Pace, Canvas, Color, Rect, Surface};
use flyout::{Flyout, Tip};
use host::Press;
use icons::{From, Icons};
use preview::Preview;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::Instant;
use windows::Win32::Foundation::*;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::{w, PCWSTR, PWSTR};
use wins::{Group, Windows};

const BAR: f32 = 56.0;
const HEAD: f32 = 26.0; // room above the bar for the icon that grows
const EDGE: f32 = 16.0;
const RADIUS: f32 = 20.0;
const ICON: f32 = 34.0;
const SLOT: f32 = 44.0;
const TRAY: f32 = 18.0;

pub const T_FIRST: usize = 30;
const T_WINDOWS: usize = 30;
const T_HOVER: usize = 31;
const T_PREVIEW: usize = 32;
const T_MINUTE: usize = 33;
const T_PEEK: usize = 34;
const T_SPACE: usize = 35;
const T_SCREENS: usize = 36;
const T_HIDE: usize = 37;
pub const T_LAST: usize = 39;
const WM_APPBAR: u32 = WM_APP + 30;

pub fn px(size: f32, scale: f32) -> u32 {
    (size * scale).round().max(1.0) as u32
}

pub fn tray_key(i: &host::Icon) -> String {
    format!("tray:{}:{}:{}", i.hwnd, i.uid, i.rev)
}

/// The colours everything here uses.
pub struct Look {
    pub bg: Color,
    pub fg: Color,
    pub sub: Color,
    pub line: Color,
    pub accent: Color,
}

impl Look {
    pub fn of(st: &State) -> Look {
        let (b, fg, sub, line) = crate::config::surface(st.cfg.str("surface"));
        let bg = Color { r: b[0] as f32 / 255.0, g: b[1] as f32 / 255.0, b: b[2] as f32 / 255.0, a: b[3] as f32 / 255.0 };
        Look { bg, fg: Color::hex(fg), sub: Color::hex(sub), line: Color::hex(line), accent: st.accent() }
    }
    /// The background of something floating over the desktop.
    pub fn panel(&self, c: &Canvas, r: Rect, rad: f32) {
        c.fill(r.x, r.y, r.w, r.h, rad, self.bg.mix(self.fg, 0.045));
        c.stroke(r.x + 0.5, r.y + 0.5, r.w - 1.0, r.h - 1.0, rad - 0.5, 1.0, self.line);
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
enum Net {
    #[default]
    Off,
    Wifi,
    Cable,
}

#[derive(Clone, Debug)]
enum Item {
    Start,
    /// Its windows on this screen, and one on another screen if that's where it's open.
    App(Group, Option<isize>),
    Gap,
    Media,
    Timer,
    Tray(host::Icon),
    More,
    Status,
    Clock,
    Desktop,
}

impl Item {
    fn key(&self) -> String {
        match self {
            Item::App(g, _) => format!("a{}", g.key),
            Item::Tray(i) => format!("t{}:{}", i.hwnd, i.uid),
            o => format!("{o:?}"),
        }
    }
    fn grows(&self) -> bool {
        matches!(self, Item::Start | Item::App(..))
    }
}

struct Slot {
    item: Item,
    w: f32,
    scale: f32,
    r: Rect,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hide {
    No,
    /// Slid down behind a window that fills the screen; back when you touch the bottom edge.
    Away,
    /// Something is in full screen: gone completely.
    Gone,
}

struct Bar {
    surf: Surface,
    screen: Screen,
    main: bool,
    slots: Vec<Slot>,
    w: f32,
    slide: f32,
    hide: Hide,
    mouse: Option<f32>,
    hover: Option<usize>,
    press: Option<(usize, i32, i32)>,
    space: bool,
    tracking: bool,
    /// Everything the last picture showed, to skip drawing the same again.
    drawn: u64,
    /// The part right of the apps as last drawn, and what it showed.
    right: Option<(u64, crate::services::img::Pixels)>,
}

pub struct Bars {
    msg: HWND,
    bars: Vec<Bar>,
    win: Windows,
    icons: Icons,
    frames: Option<Frames>,
    last: Instant,
    moving: bool,
    preview: Option<Preview>,
    flyout: Option<Flyout>,
    tip: Option<Tip>,
    tray: Vec<host::Icon>,
    /// Programs whose tray icon Windows shows on its bar.
    promoted: Vec<(String, bool)>,
    drag: Option<host::Icon>,
    net: Net,
    seen: u64,
    shell: u32,
    explorer: isize,
    hooks: Vec<HWINEVENTHOOK>,
    keys: Option<keys::WinKeys>,
    watch: Option<winbar::Watch>,
    guard: Option<std::process::Child>,
    peek: u32,
    last_click: Option<(Instant, String)>,
}

#[cfg(debug_assertions)]
impl Bars {
    pub fn dump(&mut self) {
        for (i, b) in self.bars.iter_mut().enumerate() {
            b.surf.dump(&format!("bar{i}"));
        }
        if let Some(f) = self.flyout.as_mut().filter(|f| f.open) {
            f.surf.dump("flyout");
        }
        if let Some(t) = self.tip.as_mut().filter(|t| t.on) {
            t.surf.dump("tip");
        }
    }
    /// Press the icon the tests made up, never a real one.
    pub fn press_made_up(&mut self, m: u32) {
        if let Some(t) = host::icons().into_iter().find(|t| t.tip.starts_with("A made-up icon")) {
            self.press_tray(&t, m);
        }
    }
    /// Open the tray apps, for tests.
    pub fn open_tray(&mut self, st: &State) {
        if let Some(n) = self.bars[0].slots.iter().position(|s| matches!(s.item, Item::More)) {
            self.toggle_flyout(st, 0, n);
        }
    }
}

/// Time and date as the clock shows them.
fn clock(st: &State) -> (String, String) {
    let t = crate::util::now_local();
    let time = if st.cfg.bool("clock_24h") {
        format!("{:02}:{:02}", t.hour, t.minute)
    } else {
        format!("{}:{:02} {}", (t.hour + 11) % 12 + 1, t.minute, if t.hour < 12 { "AM" } else { "PM" })
    };
    (time, format!("{:02}/{:02}/{}", t.day, t.month, t.year))
}

/// Debug builds can be given a made-up pointer, so tests don't need the real one.
#[cfg(debug_assertions)]
static FAKE: std::sync::Mutex<Option<(i32, i32)>> = std::sync::Mutex::new(None);

fn cursor() -> POINT {
    let mut p = POINT::default();
    #[cfg(debug_assertions)]
    if let Some((x, y)) = *FAKE.lock().unwrap() {
        return POINT { x, y };
    }
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    p
}

fn within(r: &RECT, p: POINT) -> bool {
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}

fn testing() -> bool {
    crate::island::dy() != 0 // a test copy sits above the installed one and leaves Windows alone
}

/// A window was moved, minimised or restored.
unsafe extern "system" fn moved(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    crate::app::post(|a| a.bars.soon(150));
}

fn promoted() -> Vec<(String, bool)> {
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
            let mut path = [0u16; 600];
            let mut n = size_of_val(&path) as u32;
            if RegGetValueW(k, sub, w!("ExecutablePath"), RRF_RT_REG_SZ, None, Some(path.as_mut_ptr() as _), Some(&mut n)).is_err() {
                continue;
            }
            let p = String::from_utf16_lossy(&path[..(n as usize / 2).saturating_sub(1)]).to_lowercase();
            let p = quiet::tail(&p).to_string();
            let mut on = 0u32;
            let mut n = 4u32;
            let _ = RegGetValueW(k, sub, w!("IsPromoted"), RRF_RT_REG_DWORD, None, Some(&mut on as *mut _ as _), Some(&mut n));
            out.push((p, on != 0));
        }
        let _ = RegCloseKey(k);
    }
    out
}

fn network() -> Net {
    use windows::Networking::Connectivity::*;
    let Ok(p) = NetworkInformation::GetInternetConnectionProfile() else { return Net::Off };
    if p.GetNetworkConnectivityLevel().is_ok_and(|l| l == NetworkConnectivityLevel::None) {
        Net::Off
    } else if p.IsWlanConnectionProfile().unwrap_or(false) {
        Net::Wifi
    } else {
        Net::Cable
    }
}

fn watch_network() {
    fn tell() {
        let n = network();
        crate::app::post(move |a| {
            if a.bars.net != n {
                a.bars.net = n;
                a.bars.paint(&a.st);
            }
        });
    }
    std::thread::spawn(|| {
        use windows::Networking::Connectivity::*;
        crate::services::controls::com();
        tell();
        let _ = NetworkInformation::NetworkStatusChanged(&NetworkStatusChangedEventHandler::new(|_| {
            tell();
            Ok(())
        }));
    });
}

impl Bars {
    pub fn new(msg: HWND) -> Bars {
        Bars {
            msg,
            bars: Vec::new(),
            win: Windows::default(),
            icons: Icons::default(),
            frames: None,
            last: Instant::now(),
            moving: false,
            preview: None,
            flyout: None,
            tip: None,
            tray: Vec::new(),
            promoted: Vec::new(),
            drag: None,
            net: Net::Off,
            seen: 0,
            shell: 0,
            explorer: 0,
            hooks: Vec::new(),
            keys: None,
            watch: None,
            guard: None,
            peek: 0,
            last_click: None,
        }
    }

    fn timer(&self, id: usize, ms: u32) {
        unsafe {
            SetTimer(Some(self.msg), id, ms, None);
        }
    }
    fn stop_timer(&self, id: usize) {
        unsafe {
            let _ = KillTimer(Some(self.msg), id);
        }
    }
    fn soon(&self, ms: u32) {
        if !self.bars.is_empty() {
            self.timer(T_WINDOWS, ms);
        }
    }

    // ------------------------------------------------------------ on and off

    fn replaces_windows(&self, st: &State) -> bool {
        st.cfg.bool("taskbar") && st.cfg.bool("taskbar_hide_windows") && !testing()
    }

    /// Start, stop or rebuild the bars to match the settings and screens.
    pub fn apply(&mut self, st: &mut State) {
        self.clear();
        if !st.cfg.bool("taskbar") {
            self.disconnect();
            return;
        }
        if self.shell == 0 {
            self.connect(st);
        }
        let scale = st.cfg.num("taskbar_scale").clamp(0.6, 1.6) as f32;
        let list = if st.cfg.bool("taskbar_all_screens") { screens::all() } else { vec![screens::primary()] };
        for s in list {
            let Ok(mut surf) = Surface::new(true, WINDOW_EX_STYLE(0)) else { continue };
            surf.scale = s.scale * scale;
            self.bars.push(Bar { surf, screen: s, main: s.primary, slots: Vec::new(), w: 0.0, slide: 0.0, hide: Hide::No, mouse: None, hover: None, press: None, space: false, tracking: false, drawn: 0, right: None });
        }
        if self.replaces_windows(st) {
            // the guard first: from here on Windows' bar must come back whatever happens
            if self.guard.as_mut().is_none_or(|g| g.try_wait().is_ok_and(|s| s.is_some())) {
                self.guard = winbar::start_guard();
            }
            if self.guard.is_some() {
                self.watch = winbar::Watch::start();
                winbar::hide();
            }
            if self.keys.is_none() {
                self.keys = keys::WinKeys::start();
            }
        } else {
            self.keys = None;
            self.watch = None;
            if winbar::hidden_by_us() && !testing() {
                winbar::restore();
            }
        }
        if st.cfg.bool("own_tray") {
            if let Some(b) = self.bars.first() {
                let r = b.screen.rect;
                host::start(RECT { top: r.bottom - (BAR * b.surf.scale) as i32, ..r });
            }
        } else {
            host::stop();
        }
        self.explorer = winbar::explorer().map(|h| h.0 as isize).unwrap_or(0);
        self.win.refresh(&mut st.cfg);
        self.rebuild(st, true);
        self.space(st);
        self.timer(T_SPACE, 600); // Windows gives its hidden bar's space back a moment later
        self.minute();
    }

    /// Ask Windows to tell us about windows and the network.
    fn connect(&mut self, st: &State) {
        self.preview = Preview::new();
        self.flyout = Flyout::new();
        self.tip = Tip::new();
        self.promoted = promoted();
        self.frames.get_or_insert_with(|| Frames::new(st.msg));
        unsafe {
            self.shell = RegisterWindowMessageW(w!("SHELLHOOK"));
            let _ = RegisterShellHookWindow(self.msg);
            for (a, b) in [(EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZEEND), (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND)] {
                self.hooks.push(SetWinEventHook(a, b, None, Some(moved), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS));
            }
        }
        watch_network();
    }

    fn disconnect(&mut self) {
        host::stop();
        self.keys = None;
        self.watch = None;
        self.tray.clear();
        if winbar::hidden_by_us() && !testing() {
            winbar::restore();
        }
        if self.shell == 0 {
            return;
        }
        self.shell = 0;
        unsafe {
            let _ = DeregisterShellHookWindow(self.msg);
            for h in self.hooks.drain(..) {
                let _ = UnhookWinEvent(h);
            }
        }
        for t in T_FIRST..=T_LAST {
            self.stop_timer(t);
        }
        (self.preview, self.flyout, self.tip) = (None, None, None);
        self.icons = Icons::default();
    }

    fn clear(&mut self) {
        if let Some(p) = &mut self.preview {
            p.hide();
        }
        if let Some(f) = &mut self.flyout {
            f.hide();
        }
        self.hide_tip();
        self.drag = None;
        for b in &mut self.bars {
            free_space(b);
        }
        self.bars.clear();
    }

    /// Notch is closing, or Windows is: everything back as it was.
    pub fn shutdown(&mut self) {
        self.clear();
        self.disconnect();
    }

    pub fn screens_changed(&self) {
        if !self.bars.is_empty() {
            self.timer(T_SCREENS, 800); // let Windows settle first
        }
    }

    /// "TaskbarCreated": sent by us to collect the icons, and by Explorer when it restarted.
    pub fn explorer_said(&mut self, st: &mut State) {
        if self.bars.is_empty() {
            return;
        }
        let now = winbar::explorer().map(|h| h.0 as isize).unwrap_or(0);
        if now != self.explorer {
            self.explorer = now;
            for b in &mut self.bars {
                b.space = false;
            }
            if self.replaces_windows(st) {
                self.watch = winbar::Watch::start(); // a new Explorer
                winbar::hide();
            }
            host::in_front();
            self.timer(T_SPACE, 1500);
        }
    }

    /// Explorer showed its own bar: hide it again, unless the user asked for it.
    pub fn windows_bar_shown(&self, st: &State) {
        if self.peek == 0 && self.watch.is_some() && self.replaces_windows(st) && winbar::hidden_by_us() {
            winbar::keep_hidden();
        }
    }

    /// Keep maximised windows above the bar.
    fn space(&mut self, st: &State) {
        let on = st.cfg.str("taskbar_space") == "reserve" && !testing();
        for b in &mut self.bars {
            if !on {
                free_space(b);
                continue;
            }
            let mut d = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: b.surf.hwnd, uCallbackMessage: WM_APPBAR, ..Default::default() };
            unsafe {
                if !b.space {
                    SHAppBarMessage(ABM_NEW, &mut d);
                    b.space = true;
                }
                let r = b.screen.rect;
                d.uEdge = ABE_BOTTOM;
                d.rc = RECT { top: r.bottom - (BAR * b.surf.scale) as i32, ..r };
                SHAppBarMessage(ABM_QUERYPOS, &mut d);
                // at the very edge, not on top of Windows' hidden bar
                (d.rc.bottom, d.rc.top) = (r.bottom, r.bottom - (BAR * b.surf.scale) as i32);
                SHAppBarMessage(ABM_SETPOS, &mut d);
            }
        }
    }

    fn minute(&self) {
        let s = crate::util::now_local().second as u32;
        self.timer(T_MINUTE, (60 - s.min(59)) * 1000 + 100);
    }

    // ------------------------------------------------------------ what's on the bars

    fn shown(&self, st: &State, i: &host::Icon) -> bool {
        let exe = i.exe.to_lowercase();
        if let Some(b) = st.cfg.get("tray_shown").get(&exe).and_then(Value::as_bool) {
            return b;
        }
        self.promoted.iter().any(|(p, on)| *on && quiet::same_program(&exe, p))
    }

    fn set_shown(&mut self, st: &mut State, i: &host::Icon, on: bool) {
        let mut v = st.cfg.get("tray_shown").clone();
        if !v.is_object() {
            v = json!({});
        }
        v[i.exe.to_lowercase()] = on.into();
        st.cfg.set("tray_shown", v);
        self.rebuild(st, false);
    }

    fn items(&self, st: &State, b: &Bar) -> Vec<(Item, f32)> {
        let mut v = vec![(Item::Start, 40.0)];
        let own = st.cfg.bool("taskbar_own_apps") && self.bars.len() > 1;
        let mon = b.screen.hmon.0 as isize;
        for g in &self.win.groups {
            let mut g = g.clone();
            let mut elsewhere = None;
            if own {
                let any = g.wins.first().map(|w| w.0);
                g.wins.retain(|w| w.1 == mon);
                if g.wins.is_empty() {
                    if !g.pinned {
                        continue;
                    }
                    elsewhere = any;
                }
            }
            v.push((Item::App(g, elsewhere), SLOT));
        }
        v.push((Item::Gap, 17.0));
        if st.media.has {
            v.push((Item::Media, 158.0));
        }
        if st.timer.running() {
            v.push((Item::Timer, 66.0));
        }
        if b.main {
            v.extend(self.tray.iter().filter(|i| self.shown(st, i)).map(|i| (Item::Tray(i.clone()), 30.0)));
            v.push((Item::More, 26.0));
        }
        let m = crate::ui::canvas::measure;
        let text = st.sys.battery.map(|b| m(&format!("{}%", b.0), 12.0, 500) + 32.0).unwrap_or(0.0);
        v.push((Item::Status, 56.0 + text));
        let (time, date) = clock(st);
        v.push((Item::Clock, m(&time, 13.0, 700).max(m(&date, 11.0, 500)) + 18.0));
        v.push((Item::Desktop, 14.0));
        v
    }

    fn rebuild(&mut self, st: &State, snap: bool) {
        let mag = mag(st);
        let mut want: Vec<(String, From, Vec<u32>)> = Vec::new();
        let mut live = HashSet::new();
        for i in 0..self.bars.len() {
            let items = self.items(st, &self.bars[i]);
            let b = &mut self.bars[i];
            let k = b.surf.scale;
            for (it, _) in &items {
                if let Item::App(g, e) = it {
                    let mut s = vec![px(ICON, k), px(ICON * mag, k), px(16.0, k)];
                    s.dedup();
                    want.push((g.icon.clone(), From::App(g.wins.first().map(|w| w.0).or(*e).unwrap_or(0)), s));
                }
            }
            if b.main {
                for t in &self.tray {
                    let key = tray_key(t);
                    if let Some(p) = &t.px {
                        want.push((key.clone(), From::Tray(p.clone(), t.exe.clone(), t.pid), vec![px(TRAY, k), px(flyout::SIZE, k)]));
                    }
                    live.insert(key);
                }
            }
            let old: Vec<(String, f32)> = b.slots.iter().map(|s| (s.item.key(), s.scale)).collect();
            let under = b.hover.and_then(|h| b.slots.get(h)).map(|s| s.item.key());
            let pressed = b.press.and_then(|p| Some((b.slots.get(p.0)?.item.key(), p.1, p.2)));
            b.slots = items
                .into_iter()
                .map(|(item, w)| {
                    let key = item.key();
                    let scale = old.iter().find(|o| o.0 == key).map(|o| o.1).unwrap_or(1.0);
                    Slot { item, w, scale, r: Rect::new(0.0, 0.0, 0.0, 0.0) }
                })
                .collect();
            let find = |k: &str| b.slots.iter().position(|s| s.item.key() == k);
            b.hover = under.and_then(|k| find(&k));
            b.press = pressed.and_then(|(k, x, y)| Some((find(&k)?, x, y)));
            if snap {
                b.w = b.want_w();
            }
        }
        self.icons.keep_tray(&live);
        self.icons.want(want);
        self.covers(st);
        self.start();
        self.paint(st);
        self.tell_places();
    }

    /// Let the tray know where each icon is drawn: apps open their menus there.
    fn tell_places(&self) {
        let Some(b) = self.bars.iter().find(|b| b.main) else { return };
        let place = |r: Rect| {
            let k = b.surf.scale;
            RECT { left: b.surf.px.left + (r.x * k) as i32, top: b.surf.px.top + (r.y * k) as i32, right: b.surf.px.left + (r.right() * k) as i32, bottom: b.surf.px.top + (r.bottom() * k) as i32 }
        };
        let more = b.slots.iter().find(|s| matches!(s.item, Item::More)).map(|s| place(s.r));
        let fly = self.flyout.as_ref().filter(|f| f.open);
        for t in &self.tray {
            if let Some((f, n)) = fly.and_then(|f| Some((f, f.list.iter().position(|i| (i.hwnd, i.uid) == (t.hwnd, t.uid))?))) {
                host::moved(t.hwnd, t.uid, f.place(n));
                continue;
            }
            let on = b.slots.iter().find(|s| matches!(&s.item, Item::Tray(i) if (i.hwnd, i.uid) == (t.hwnd, t.uid))).map(|s| place(s.r));
            if let Some(r) = on.or(more) {
                host::moved(t.hwnd, t.uid, r);
            }
        }
    }

    pub fn tray_changed(&mut self, st: &mut State) {
        if self.bars.is_empty() {
            return;
        }
        self.tray = host::icons();
        #[cfg(debug_assertions)]
        if crate::config::test_path("apps.txt").is_some_and(|f| f.exists()) {
            self.tray.clear();
        }
        let new: Vec<host::Icon> = self.tray.iter().filter(|t| !self.shown(st, t)).cloned().collect();
        if let Some(f) = self.flyout.as_mut().filter(|f| f.open) {
            // an open flyout keeps its places; new ones come after them
            let had = f.list.len();
            for n in new {
                if self.drag.is_none() && !f.list.iter().any(|i| (i.hwnd, i.uid) == (n.hwnd, n.uid)) {
                    f.list.push(n);
                }
            }
            if f.list.len() > had {
                f.hover = None;
                if let Some(t) = &mut self.tip {
                    t.hide();
                }
            }
            for i in &mut f.list {
                if let Some(n) = self.tray.iter().find(|n| (n.hwnd, n.uid) == (i.hwnd, i.uid)) {
                    *i = n.clone();
                }
            }
            f.paint(st, &self.icons);
        }
        self.rebuild(st, false);
    }

    /// After anything that may show on the bars. Does nothing when it doesn't.
    pub fn sync(&mut self, st: &mut State) {
        if self.bars.is_empty() {
            return;
        }
        st.sys.read_battery();
        let mut h = DefaultHasher::new();
        (st.media.has, &st.media.title, &st.media.artist, st.media.playing, st.art.is_some()).hash(&mut h);
        (st.vol, st.muted, st.sys.battery).hash(&mut h);
        st.timer.running().then(|| st.timer.label()).hash(&mut h);
        let h = h.finish();
        if h != self.seen {
            self.seen = h;
            self.rebuild(st, false);
        }
    }

    /// Slide away from windows that fill the screen, and vanish for full screen.
    fn covers(&mut self, st: &State) {
        let auto = st.cfg.str("taskbar_space") == "autohide";
        let p = cursor();
        let busy = self.flyout.as_ref().is_some_and(|f| f.open) || self.preview.as_ref().is_some_and(|p| p.open()) || self.drag.is_some();
        for b in &mut self.bars {
            let m = b.screen.hmon.0 as isize;
            let on_it = b.mouse.is_some() || busy || (b.hide == Hide::No && within(&b.surf.px, p));
            let to = if self.win.full.contains(&m) {
                Hide::Gone
            } else if auto && self.win.covered.contains(&m) && !on_it {
                Hide::Away
            } else {
                Hide::No
            };
            if to != b.hide {
                b.hide = to;
                if to == Hide::Gone {
                    b.surf.show(false);
                    b.drawn = 0;
                    b.slide = BAR + 6.0; // slides back in afterwards
                }
            }
        }
    }

    // ------------------------------------------------------------ messages

    /// Messages of the hidden main window that are about the taskbar.
    pub fn on_msg(&mut self, st: &mut State, m: u32, wp: WPARAM, lp: LPARAM) -> bool {
        if m == crate::ui::frames::WM_FRAME {
            self.on_frame(st);
            return true;
        }
        #[cfg(debug_assertions)]
        if m == WM_APP + 31 {
            *FAKE.lock().unwrap() = Some((wp.0 as i32, lp.0 as i32));
            return true;
        }
        if self.shell == 0 || m != self.shell {
            return false;
        }
        let h = lp.0;
        match wp.0 as u32 & 0xffff {
            4 | 0x8004 => {
                self.win.active = h;
                self.win.flash.remove(&h);
                host::in_front();
                self.paint(st);
                self.soon(60);
            }
            0x8006 => {
                if h != self.win.active && self.win.flash.insert(h) {
                    self.paint(st);
                }
            }
            // a new title: only matters for a window that had none, so wasn't an app yet
            6 if self.win.knows(h) => {}
            // created, closed, retitled, replaced, in and out of full screen
            1 | 2 | 6 | 13 | 53 | 54 => self.soon(60),
            _ => {}
        }
        true
    }

    pub fn on_timer(&mut self, st: &mut State, id: usize) {
        if !matches!(id, T_PEEK | T_PREVIEW) {
            self.stop_timer(id);
        }
        match id {
            T_WINDOWS => {
                self.win.refresh(&mut st.cfg);
                if self.preview.as_ref().is_some_and(|p| p.open()) {
                    self.refresh_preview(st);
                }
                self.rebuild(st, false);
            }
            T_HOVER => self.on_rest(st),
            T_PREVIEW => {
                if !self.near_preview() {
                    self.stop_timer(T_PREVIEW);
                    if let Some(p) = &mut self.preview {
                        p.hide();
                    }
                    self.timer(T_HIDE, 50);
                }
            }
            T_MINUTE => {
                self.minute();
                host::in_front();
                if self.replaces_windows(st) && self.peek == 0 {
                    winbar::keep_hidden();
                }
                self.tray = host::icons();
                #[cfg(debug_assertions)]
                if crate::config::test_path("apps.txt").is_some_and(|f| f.exists()) {
                    self.tray.clear();
                }
                self.rebuild(st, false);
            }
            T_PEEK => {
                self.peek = if winbar::in_front() { 1 } else { self.peek + 1 };
                if self.peek > 3 {
                    self.peek = 0;
                    self.stop_timer(T_PEEK);
                    if self.replaces_windows(st) {
                        winbar::hide();
                    }
                    host::in_front();
                }
            }
            T_SPACE => {
                self.windows_bar_shown(st);
                self.space(st);
            }
            T_SCREENS => self.apply(st),
            T_HIDE => {
                self.covers(st);
                self.start();
            }
            _ => {}
        }
    }

    pub fn handle(&mut self, st: &mut State, h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        if let Some(i) = self.bars.iter().position(|b| b.surf.hwnd == h) {
            return self.on_bar(st, i, m, wp, lp);
        }
        if self.preview.as_ref().is_some_and(|p| p.surf.hwnd == h) {
            return self.on_preview(st, m, lp);
        }
        if self.flyout.as_ref().is_some_and(|f| f.surf.hwnd == h) {
            return self.on_flyout(st, m, wp, lp);
        }
        None
    }

    fn on_bar(&mut self, st: &mut State, i: usize, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match m {
            WM_MOUSEMOVE => self.on_move(st, i, wp, lp),
            WM_MOUSELEAVE => {
                let b = &mut self.bars[i];
                (b.mouse, b.hover, b.tracking) = (None, None, false);
                if self.drag.is_none() {
                    b.press = None;
                }
                self.stop_timer(T_HOVER);
                self.hide_tip();
                self.timer(T_HIDE, 700);
                self.start();
                self.paint(st);
            }
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
                let b = &mut self.bars[i];
                let (x, _) = b.surf.dip(lp);
                let p = cursor();
                b.press = b.at(x).map(|n| (n, p.x, p.y));
                if m == WM_LBUTTONDOWN && b.press.is_some_and(|p| matches!(b.slots[p.0].item, Item::Tray(_))) {
                    unsafe {
                        SetCapture(b.surf.hwnd);
                    }
                }
            }
            WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP => {
                unsafe {
                    let _ = ReleaseCapture();
                }
                let b = &mut self.bars[i];
                let (x, _) = b.surf.dip(lp);
                let (down, up) = (b.press.take(), b.at(x));
                if let Some(t) = self.drag.take() {
                    self.drop_icon(st, t);
                } else if let (Some((n, ..)), Some(u)) = (down, up) {
                    if n == u {
                        self.on_click(st, i, n, m);
                    }
                }
            }
            WM_MOUSEWHEEL => {
                let mut p = POINT { x: (lp.0 & 0xffff) as i16 as i32, y: ((lp.0 >> 16) & 0xffff) as i16 as i32 };
                let b = &self.bars[i];
                unsafe {
                    let _ = windows::Win32::Graphics::Gdi::ScreenToClient(b.surf.hwnd, &mut p);
                }
                let on = b.at(p.x as f32 / b.surf.scale).map(|n| &b.slots[n].item);
                if matches!(on, Some(Item::Status | Item::Media)) {
                    let d = ((wp.0 >> 16) & 0xffff) as i16 as f32 / 120.0;
                    if let Some(a) = &st.audio {
                        a.set_level((st.vol as f32 + d * 2.0) / 100.0);
                    }
                }
            }
            // something went full screen, or came back
            WM_APPBAR => {
                if wp.0 as u32 == ABN_FULLSCREENAPP {
                    self.soon(60);
                }
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }

    fn hide_tip(&mut self) {
        if let Some(t) = &mut self.tip {
            t.hide();
        }
    }

    fn on_move(&mut self, st: &mut State, i: usize, wp: WPARAM, lp: LPARAM) {
        let b = &mut self.bars[i];
        if !b.tracking {
            b.tracking = true;
            track(b.surf.hwnd);
        }
        let (x, _) = b.surf.dip(lp);
        let p = cursor();
        if let Some((n, px0, py0)) = b.press {
            if self.drag.is_none() && wp.0 & 1 != 0 && (p.x - px0).abs() + (p.y - py0).abs() > 10 {
                if let Some(Item::Tray(t)) = b.slots.get(n).map(|s| &s.item) {
                    self.drag = Some(t.clone());
                }
            }
        }
        if let (Some(t), Some(tip)) = (&self.drag, &mut self.tip) {
            tip.ghost(&self.icons, t, b.surf.scale);
            return;
        }
        b.mouse = Some(x);
        if b.hide == Hide::Away {
            b.hide = Hide::No;
        }
        let hover = b.at(x);
        let changed = hover != b.hover;
        b.hover = hover;
        if changed {
            if let Some(Item::Tray(t)) = hover.map(|h| &b.slots[h].item) {
                host::click(t, Press::Hover); // some apps bring their text up to date now
            }
            self.hide_tip();
            let open = self.preview.as_ref().is_some_and(|p| p.open());
            // once one preview is open the next comes quickly
            self.timer(T_HOVER, if open { 120 } else { 400 });
            self.paint(st);
        }
        self.stop_timer(T_HIDE);
        self.start();
    }

    /// The pointer has rested on something: show its windows or its name.
    fn on_rest(&mut self, st: &State) {
        let Some((i, n)) = self.bars.iter().enumerate().find_map(|(i, b)| b.hover.map(|h| (i, h))) else { return };
        let item = self.bars[i].slots[n].item.clone();
        if let Item::App(g, _) = &item {
            if !g.wins.is_empty() && st.cfg.bool("taskbar_previews") {
                return self.open_preview(st, i, n);
            }
        }
        if let Some(p) = &mut self.preview {
            p.hide();
        }
        let text = match item {
            Item::Start => "Start".into(),
            Item::App(g, _) => g.name,
            Item::Media => format!("{}\n{}", st.media.title, st.media.artist),
            Item::Tray(t) => t.tip,
            Item::More => "Tray apps".into(),
            Item::Status => {
                let net = ["No internet", "Wi-Fi", "Wired network"][self.net as usize];
                let vol = if st.muted { "Muted".to_string() } else { format!("Volume {}%", st.vol) };
                let bat = st.sys.battery.map(|b| format!("\nBattery {}%{}", b.0, if b.1 { ", plugged in" } else { "" })).unwrap_or_default();
                format!("{net}\n{vol}{bat}")
            }
            Item::Clock => {
                let t = crate::util::now_local();
                let day = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"][t.weekday as usize % 7];
                let months = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
                format!("{day}, {} {} {}", t.day, months[(t.month as usize).clamp(1, 12) - 1], t.year)
            }
            Item::Desktop => "Show desktop".into(),
            Item::Timer | Item::Gap => return,
        };
        let at = self.anchor(i, n);
        let k = self.bars[i].surf.scale;
        if let Some(t) = &mut self.tip {
            t.show(st, &text, at, k);
        }
    }

    /// Just above the middle of an item, in pixels.
    fn anchor(&self, i: usize, n: usize) -> (i32, i32) {
        let b = &self.bars[i];
        let (r, k) = (b.slots[n].r, b.surf.scale);
        let up = if b.slots[n].item.grows() { 14.0 } else { 6.0 };
        (b.surf.px.left + ((r.x + r.w / 2.0) * k) as i32, b.surf.px.top + ((HEAD - up) * k) as i32)
    }

    fn on_click(&mut self, st: &mut State, i: usize, n: usize, m: u32) {
        self.hide_tip();
        self.stop_timer(T_HOVER);
        let item = self.bars[i].slots[n].item.clone();
        if let Item::Tray(t) = &item {
            return self.press_tray(t, m);
        }
        match (m, item) {
            (WM_RBUTTONUP, Item::Start) => keys::press(&[VK_LWIN, VK_X]),
            (WM_RBUTTONUP, Item::App(g, _)) => self.app_menu(st, g),
            (WM_RBUTTONUP, _) => {
                let msg = self.msg;
                defer(msg, move || {
                    match crate::tray::menu(msg, &[(1, "Task Manager", false), (2, "Taskbar settings", false)]) {
                        1 => crate::util::open("taskmgr.exe"),
                        2 => {
                            with_app(|a| a.open_settings(Some("Taskbar")));
                        }
                        _ => {}
                    }
                });
            }
            (WM_MBUTTONUP, Item::App(g, _)) => crate::util::open(&g.path),
            (WM_LBUTTONUP, item) => match item {
                Item::Start => keys::press(&[VK_LWIN]),
                Item::App(g, elsewhere) => self.click_app(st, i, n, g, elsewhere, true),
                Item::Media => {
                    let _ = st.cmd.send(Cmd::Toggle);
                }
                Item::Timer => crate::app::post(|a| a.island.open_now(&mut a.st)),
                Item::More => self.toggle_flyout(st, i, n),
                Item::Status => keys::press(&[VK_LWIN, VK_A]), // quick settings
                Item::Clock => keys::press(&[VK_LWIN, VK_N]),  // calendar and notifications
                Item::Desktop => keys::press(&[VK_LWIN, VK_D]),
                Item::Gap | Item::Tray(_) => {}
            },
            _ => {}
        }
    }

    fn click_app(&mut self, st: &State, i: usize, n: usize, g: Group, elsewhere: Option<isize>, mouse: bool) {
        if mouse && g.wins.len() > 1 && st.cfg.bool("taskbar_previews") {
            return self.open_preview(st, i, n); // choose which one
        }
        if let Some(p) = &mut self.preview {
            p.hide();
        }
        match elsewhere {
            Some(h) => wins::activate(h),
            None => self.win.click(&g.wins.iter().map(|w| w.0).collect::<Vec<_>>(), &g.path),
        }
    }

    /// Win+1…9: that app on the main bar.
    pub fn open_nth(&mut self, st: &mut State, nth: usize) {
        let Some(i) = self.bars.iter().position(|b| b.main) else { return };
        let apps = self.bars[i].slots.iter().enumerate().filter_map(|(n, s)| match &s.item {
            Item::App(g, e) => Some((n, g.clone(), *e)),
            _ => None,
        });
        if let Some((n, g, e)) = apps.collect::<Vec<_>>().into_iter().nth(nth.saturating_sub(1)) {
            self.click_app(st, i, n, g, e, false);
        }
    }

    fn app_menu(&mut self, st: &State, g: Group) {
        if let Some(p) = &mut self.preview {
            p.hide();
        }
        let msg = st.msg;
        defer(msg, move || {
            let n = g.wins.len();
            let close = if n == 1 { "Close window".to_string() } else { format!("Close all {n} windows") };
            let mut items = vec![(1, if n > 0 { "New window" } else { "Open" }, false), (2, if g.pinned { "Unpin from the bar" } else { "Pin to the bar" }, false)];
            if n > 0 {
                items.extend([(0, "", false), (3, close.as_str(), false)]);
            }
            match crate::tray::menu(msg, &items) {
                1 => crate::util::open(&g.path),
                2 => {
                    with_app(|a| {
                        a.bars.win.pin(&mut a.st.cfg, &g, !g.pinned);
                        a.bars.win.refresh(&mut a.st.cfg);
                        a.bars.rebuild(&a.st, false);
                    });
                }
                3 => g.wins.iter().for_each(|w| wins::close(w.0)),
                _ => {}
            }
        });
    }

    // ------------------------------------------------------------ previews

    fn open_preview(&mut self, st: &State, i: usize, n: usize) {
        let at = self.anchor(i, n);
        let b = &self.bars[i];
        let Item::App(g, _) = b.slots[n].item.clone() else { return };
        if let Some(p) = &mut self.preview {
            if p.open() && p.group.key == g.key {
                return;
            }
            p.show(st, &self.icons, g, at, b.screen, b.surf.scale);
            self.timer(T_PREVIEW, 280);
        }
    }

    /// A window opened or closed while its app's preview is open.
    fn refresh_preview(&mut self, st: &State) {
        let Some(p) = &mut self.preview else { return };
        let now: Vec<_> = p.group.wins.iter().copied().filter(|w| self.win.knows(w.0)).collect();
        if now.is_empty() {
            p.hide();
        } else if now.len() != p.group.wins.len() {
            let g = Group { wins: now, ..p.group.clone() };
            let (r, k) = (p.surf.px, p.surf.scale);
            let s = screens::all().into_iter().find(|s| within(&s.rect, POINT { x: r.left, y: r.top })).unwrap_or_else(screens::primary);
            p.show(st, &self.icons, g, ((r.left + r.right) / 2, r.bottom), s, k);
        }
    }

    fn near_preview(&self) -> bool {
        let Some(p) = self.preview.as_ref().filter(|p| p.open()) else { return false };
        let r = p.surf.px;
        // including the gap between the preview and the bar
        within(&RECT { left: r.left - 4, top: r.top - 4, right: r.right + 4, bottom: r.bottom + 14 }, cursor())
            || self.bars.iter().any(|b| b.hover.and_then(|h| b.slots.get(h)).is_some_and(|s| matches!(&s.item, Item::App(g, _) if g.key == p.group.key)))
    }

    fn on_preview(&mut self, st: &State, m: u32, lp: LPARAM) -> Option<LRESULT> {
        let p = self.preview.as_mut()?;
        let (x, y) = p.surf.dip(lp);
        match m {
            WM_MOUSEMOVE => {
                let h = p.hit(x, y);
                if h != p.hover {
                    p.hover = h;
                    p.paint(st, &self.icons);
                }
            }
            WM_LBUTTONUP | WM_MBUTTONUP => {
                let (n, cross) = p.hit(x, y)?;
                let h = p.group.wins.get(n)?.0;
                if cross || m == WM_MBUTTONUP {
                    wins::close(h);
                    self.soon(250);
                } else {
                    p.hide();
                    wins::activate(h);
                }
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }

    // ------------------------------------------------------------ tray

    fn press_tray(&mut self, t: &host::Icon, m: u32) {
        let key = format!("{}:{}", t.hwnd, t.uid);
        let p = match m {
            WM_RBUTTONUP => Press::Right,
            WM_MBUTTONUP => Press::Middle,
            _ => {
                let fast = std::time::Duration::from_millis(unsafe { GetDoubleClickTime() } as u64);
                let twice = self.last_click.as_ref().is_some_and(|(t, k)| t.elapsed() < fast && *k == key);
                self.last_click = (!twice).then(|| (Instant::now(), key));
                if twice { Press::Double } else { Press::Left }
            }
        };
        host::click(t, p);
    }

    fn toggle_flyout(&mut self, st: &State, i: usize, n: usize) {
        if !st.cfg.bool("own_tray") {
            return self.peek_windows();
        }
        let at = self.anchor(i, n);
        self.tray = host::icons();
        #[cfg(debug_assertions)]
        if crate::config::test_path("apps.txt").is_some_and(|f| f.exists()) {
            self.tray.clear();
        }
        let list: Vec<host::Icon> = self.tray.iter().filter(|t| !self.shown(st, t)).cloned().collect();
        let k = self.bars[i].surf.scale;
        let Some(f) = &mut self.flyout else { return };
        if f.open {
            return f.hide();
        }
        f.list = list;
        f.show(st, &self.icons, at, k);
        self.tell_places();
    }

    pub fn peek_windows(&mut self) {
        winbar::peek();
        self.peek = 1;
        self.timer(T_PEEK, 500);
    }

    fn on_flyout(&mut self, st: &mut State, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        let f = self.flyout.as_mut()?;
        let tip = self.tip.as_mut()?;
        let (x, y) = f.surf.dip(lp);
        match m {
            WM_MOUSEMOVE => {
                if let Some(t) = &self.drag {
                    tip.ghost(&self.icons, t, f.surf.scale);
                    return Some(LRESULT(0));
                }
                let h = f.hit(x, y);
                if wp.0 & 1 != 0 {
                    // dragged off its place: on its way to the bar
                    if h != f.hover {
                        self.drag = f.hover.and_then(|o| f.list.get(o)).cloned();
                    }
                    return Some(LRESULT(0));
                }
                if h != f.hover {
                    f.hover = h;
                    f.paint(st, &self.icons);
                    track(f.surf.hwnd);
                    match h.and_then(|h| Some((f.place(h), f.list.get(h)?))) {
                        Some((r, t)) => {
                            host::click(t, Press::Hover);
                            // above the whole popup, or it would cover the icons in the row before
                            tip.show(st, &t.tip, ((r.left + r.right) / 2, f.surf.px.top - 6), f.surf.scale);
                        }
                        None => tip.hide(),
                    }
                }
            }
            WM_MOUSELEAVE => {
                if self.drag.is_none() {
                    f.hover = None;
                    f.paint(st, &self.icons);
                    tip.hide();
                }
            }
            WM_LBUTTONDOWN => unsafe {
                f.hover = f.hit(x, y);
                SetCapture(f.surf.hwnd);
            },
            WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP => {
                tip.hide();
                let drag = self.drag.take();
                unsafe {
                    let _ = ReleaseCapture();
                }
                if let Some(t) = drag {
                    f.hide();
                    self.drop_icon(st, t);
                    return Some(LRESULT(0));
                }
                let h = f.hit(x, y)?;
                match f.list.get(h).cloned() {
                    Some(t) => self.press_tray(&t, m),
                    None => {
                        f.hide();
                        self.peek_windows();
                    }
                }
            }
            // a click anywhere else, or the app's own window or menu came up
            WM_ACTIVATE if wp.0 & 0xffff == 0 && self.drag.is_none() => {
                f.hide();
                tip.hide();
                self.tell_places();
                self.timer(T_HIDE, 700);
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }

    /// Let go of a dragged tray icon: on the bar it stays there, anywhere else it goes behind ^.
    fn drop_icon(&mut self, st: &mut State, t: host::Icon) {
        self.hide_tip();
        let p = cursor();
        let on = self.bars.iter().any(|b| {
            let mut r = b.surf.px;
            r.top += (HEAD * b.surf.scale) as i32;
            within(&r, p)
        });
        self.set_shown(st, &t, on);
    }

    // ------------------------------------------------------------ motion

    fn start(&mut self) {
        if let Some(f) = &self.frames {
            if !self.moving {
                self.last = Instant::now();
            }
            self.moving = true;
            f.set(Pace::Full);
        }
    }

    fn on_frame(&mut self, st: &State) {
        let Some(f) = &self.frames else { return };
        f.arrived();
        if !self.moving {
            return;
        }
        let now = Instant::now();
        let dt = (now - self.last).as_secs_f32().min(0.05);
        self.last = now;
        let k = 1.0 - (-dt * 18.0).exp();
        let mag = if st.cfg.bool("taskbar_dock") { mag(st) } else { 1.0 };
        let mut any = false;
        for b in &mut self.bars {
            let mut moving = false;
            let mut ease = |v: &mut f32, to: f32, eps: f32| {
                if *v != to {
                    *v = if (to - *v).abs() > eps { *v + (to - *v) * k } else { to };
                    moving = true;
                }
            };
            for s in b.slots.iter_mut().filter(|s| s.item.grows()) {
                let to = match b.mouse {
                    Some(x) if mag > 1.0 => {
                        let d = (x - s.r.x - s.r.w / 2.0) / (SLOT * 1.35);
                        1.0 + (mag - 1.0) * (-d * d).exp()
                    }
                    _ => 1.0,
                };
                ease(&mut s.scale, to, 0.002);
            }
            let w = b.slots.iter().map(Slot::width).sum::<f32>() + 2.0 * EDGE;
            ease(&mut b.w, w, 0.3);
            ease(&mut b.slide, if b.hide == Hide::Away { BAR + 6.0 } else { 0.0 }, 0.4);
            if moving && b.hide != Hide::Gone {
                any = true;
                b.paint(st, &self.win, &self.icons, self.net);
            }
        }
        if !any {
            self.moving = false;
            if let Some(f) = &self.frames {
                f.set(Pace::Off);
            }
            self.tell_places();
        }
    }

    pub fn paint(&mut self, st: &State) {
        for b in &mut self.bars {
            b.paint(st, &self.win, &self.icons, self.net);
        }
    }
}

fn track(h: HWND) {
    // tests send made-up pointer messages while the real pointer is elsewhere
    if testing() && unsafe { WindowFromPoint(cursor()) } != h {
        return;
    }
    let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
    unsafe {
        let _ = TrackMouseEvent(&mut t);
    }
}

fn mag(st: &State) -> f32 {
    st.cfg.num("taskbar_dock_size").clamp(1.0, 1.8) as f32
}

fn free_space(b: &mut Bar) {
    if b.space {
        b.space = false;
        let mut d = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: b.surf.hwnd, ..Default::default() };
        unsafe {
            SHAppBarMessage(ABM_REMOVE, &mut d);
        }
    }
}

impl Slot {
    fn width(&self) -> f32 {
        self.w * if self.item.grows() { self.scale } else { 1.0 }
    }
}

impl Bar {
    fn want_w(&self) -> f32 {
        self.slots.iter().map(Slot::width).sum::<f32>() + 2.0 * EDGE
    }

    fn at(&self, x: f32) -> Option<usize> {
        self.slots.iter().position(|s| x >= s.r.x && x < s.r.right() && !matches!(s.item, Item::Gap))
    }
}
