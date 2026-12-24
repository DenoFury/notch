//! Everything the windows share, and the one window procedure that routes to them.
use crate::config::Config;
use crate::events;
use crate::island::Island;
use crate::services::{alerts, audio::Audio, clipboard, controls, devices, lyrics, media, pad, phone, reminders::Reminders, shelf::Shelf, updater, weather::Weather};
use crate::tray::{self, Tray};
use crate::ui::{Color, Image};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, OnceLock};
use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::{AddClipboardFormatListener, RemoveClipboardFormatListener};
use windows::Win32::UI::WindowsAndMessaging::*;

pub const WM_MEDIA: u32 = WM_APP + 1;
pub const WM_VOL: u32 = WM_APP + 2;
pub const WM_JOB: u32 = WM_APP + 3;
pub const WM_DEVICE: u32 = WM_APP + 5;
const WM_DEFER: u32 = WM_APP + 4;
#[cfg(debug_assertions)]
const WM_SAMPLE: u32 = WM_APP + 9;
#[cfg(debug_assertions)]
const WM_DUMP: u32 = WM_APP + 33;
const T_REMIND: usize = 10;
const T_WEATHER: usize = 11;
const T_SAVE: usize = 12;
const T_COPIED: usize = 13;
const T_DND: usize = 14;
const T_SHOT: usize = 15;

/// What the island and other windows read while painting.
pub struct State {
    pub msg: HWND,
    pub cfg: Config,
    pub media: media::MediaInfo,
    pub art: Option<Image>,
    pub art_color: Color,
    pub art_sides: [Color; 2],
    pub art_id: u64,
    media_shared: Arc<Mutex<media::MediaInfo>>,
    pub cmd: Sender<media::Cmd>,
    pub audio: Option<Audio>,
    pub vol: u32,
    pub muted: bool,
    pub sys: crate::services::sys::Sys,
    pub timer: crate::services::timer::Timer,
    pub reminders: Reminders,
    pub weather: Option<Weather>,
    pub lyrics: lyrics::Lines,
    lyrics_key: String,
    pub clips: clipboard::History,
    pub snippets: clipboard::Snippets,
    pub shelf: Shelf,
    /// Pictures the open card shows: "f:<path>" files, "c:<id>" clipboard. Emptied when it closes.
    pub thumbs: HashMap<String, Option<Image>>,
    /// The entry just copied, to say so for a moment.
    pub copied: Option<String>,
    pub quick: controls::Quick,
    pub widgets: crate::services::widgets::Data,
    pub todo: crate::services::widgets::Todo,
    pub bright: Option<u8>,
    /// As Windows last reported it, to notice changes.
    pub screen_bright: Option<u8>,
    pub battery: crate::events::Battery,
    pub locks: [bool; 2], // Caps Lock, Num Lock
    pub lock_down: [bool; 2],
    pub mic: Vec<crate::services::watch::Using>,
    pub cam: Vec<crate::services::watch::Using>,
    pub downloads: crate::services::downloads::Downloads,
    pub rec: Option<crate::services::record::Recorder>,
    /// Notifications that came during Do Not Disturb.
    pub missed: u32,
    pub update: crate::services::updater::Update,
    pub alerts: crate::services::alerts::Alerts,
    /// Today's and tomorrow's, once the calendar was read.
    pub events: Option<Vec<crate::services::calendar::Event>>,
    /// The calendar's link doesn't work.
    pub no_calendar: bool,
    /// The switches, and the screen's brightness, have been read.
    pub known: (bool, bool),
    pub pads: crate::services::pad::Pads,
    pub usage: crate::services::devices::Usage,
    pub phone: Option<crate::services::phone::Phone>,
    /// The island whose card is open: the pictures loaded are for that one.
    pub open_on: isize,
    brightness: Option<controls::Brightness>,
    /// Do Not Disturb was switched off by hand during its hours: leave it off until they end.
    dnd_skip: bool,
}

impl State {
    pub fn accent(&self) -> Color {
        match crate::config::accent(self.cfg.str("accent")) {
            Some(c) => Color::hex(c),
            None if self.art.is_some() => self.art_color,
            None => Color::hex(0x30d158),
        }
    }
    pub fn dnd(&self) -> bool {
        self.cfg.bool("dnd") || self.cfg.bool("quiet") || (self.dnd_by_itself() && !self.dnd_skip)
    }
    /// When it goes off again, if it is on because of its hours or an event.
    pub fn dnd_until(&self) -> Option<String> {
        if self.dnd_skip || !self.dnd_by_itself() {
            None
        } else if self.in_dnd_hours() {
            Some(self.cfg.str("dnd_to").to_string())
        } else {
            self.in_event().map(|e| e.end.format("%H:%M").to_string())
        }
    }
    fn dnd_by_itself(&self) -> bool {
        self.in_dnd_hours() || (self.cfg.bool("dnd_during_events") && self.in_event().is_some())
    }
    fn in_dnd_hours(&self) -> bool {
        let t = crate::util::now_local();
        self.cfg.bool("dnd_schedule") && controls::in_hours(self.cfg.str("dnd_from"), self.cfg.str("dnd_to"), t.hour as u32 * 60 + t.minute as u32)
    }
    pub fn toggle_dnd(&mut self) {
        let hours = self.dnd_by_itself();
        if self.dnd() {
            self.cfg.set("dnd", false.into());
            self.cfg.set("quiet", false.into());
            self.dnd_skip = hours;
        } else if hours {
            self.dnd_skip = false;
        } else {
            self.cfg.set("dnd", true.into());
        }
        post(|a| a.after_dnd());
    }
    /// Wake up when the hours next start or end.
    pub fn schedule_dnd(&mut self) {
        if !self.dnd_by_itself() {
            self.dnd_skip = false;
        }
        let t = crate::util::now_local();
        let next = controls::until_change(self.cfg.str("dnd_from"), self.cfg.str("dnd_to"), t.hour as u32 * 60 + t.minute as u32);
        let next = next.filter(|_| self.cfg.bool("dnd_schedule")).map(|m| (m * 60).saturating_sub(t.second as u32));
        // an event starting or ending changes it too
        let now = chrono::Local::now().naive_local();
        let events = self.events.iter().flatten().filter(|e| self.cfg.bool("dnd_during_events") && !e.all_day);
        let event = events.flat_map(|e| [e.start, e.end]).filter(|t| *t > now).min().map(|t| (t - now).num_seconds().clamp(0, 3600) as u32);
        unsafe {
            match next.into_iter().chain(event).min() {
                // at most an hour, so sleep and clock changes are caught
                Some(s) => {
                    SetTimer(Some(self.msg), T_DND, s.min(3600) * 1000 + 500, None);
                }
                None => {
                    let _ = KillTimer(Some(self.msg), T_DND);
                }
            }
        }
    }

    pub fn save_clips_soon(&self) {
        unsafe {
            SetTimer(Some(self.msg), T_SAVE, 1500, None);
        }
    }

    fn say_copied(&mut self, key: String) {
        self.copied = Some(key);
        unsafe {
            SetTimer(Some(self.msg), T_COPIED, 1200, None);
        }
    }

    pub fn copy_text(&mut self, t: &str) {
        if clipboard::set_text(self.msg, t) {
            self.say_copied(t.to_string());
        }
    }

    pub fn copy_clip(&mut self, i: usize) {
        let Some(c) = self.clips.items.get(i).cloned() else { return };
        if c.image.is_empty() {
            return self.copy_text(&c.text);
        }
        background(
            move || {
                controls::com();
                let png = clipboard::load_png(&c.image)?;
                let p = crate::services::img::decode(&png, None).ok()?;
                Some((c.image, png, crate::services::img::to_dib(&p)))
            },
            |a, r| {
                if let Some((id, png, dib)) = r {
                    if clipboard::set_image(a.st.msg, &png, &dib) {
                        a.st.say_copied(id);
                        a.island.refresh(&mut a.st);
                    }
                }
            },
        );
    }

    /// Load the pictures in `want` that aren't here yet, one by one, off the UI thread.
    pub fn load_thumbs(&mut self, want: Vec<String>) {
        let new: Vec<String> = want.into_iter().filter(|k| !self.thumbs.contains_key(k)).collect();
        if new.is_empty() {
            return;
        }
        for k in &new {
            self.thumbs.insert(k.clone(), None);
        }
        std::thread::spawn(move || {
            unsafe {
                use windows::Win32::System::Com::*;
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            }
            for k in new {
                let p = match k.split_at(2) {
                    ("f:", path) => crate::services::img::file_thumb(path, 96),
                    (_, id) => clipboard::thumb(id, 240, 130),
                };
                post(move |a| {
                    // still wanted? the card may have closed meanwhile
                    if let Some(slot) = a.st.thumbs.get_mut(&k) {
                        *slot = p.and_then(|p| Image::from_bgra(&p.px, p.w, p.h));
                        a.island.paint(&a.st);
                    }
                });
            }
        });
    }

    pub fn set_brightness(&mut self, v: u8) {
        self.bright = Some(v);
        self.brightness.get_or_insert_with(controls::Brightness::start).set(v);
    }

    /// Re-read Wi-Fi, Bluetooth and the rest after running `first` (a change to make).
    pub fn read_quick(&self, first: Option<Box<dyn FnOnce() + Send>>) {
        background(
            move || {
                if let Some(f) = first {
                    f();
                    std::thread::sleep(std::time::Duration::from_millis(500)); // radios take a moment to report
                }
                controls::read()
            },
            |a, q| {
                a.st.quick = q;
                a.st.known.0 = true;
                a.island.paint(&a.st);
            },
        );
        // the screen is much slower to answer
        background(controls::brightness, |a, b| {
            a.st.bright = b;
            a.st.known.1 = true;
            a.island.paint(&a.st);
        });
    }
    /// Re-arm the reminder timer for the next one due.
    pub fn schedule_reminders(&self) {
        unsafe {
            match self.reminders.next_ms() {
                Some(ms) => {
                    SetTimer(Some(self.msg), T_REMIND, ms, None);
                }
                None => {
                    let _ = KillTimer(Some(self.msg), T_REMIND);
                }
            }
        }
    }
}

// ---------------------------------------------------------------- background jobs

type Done = Box<dyn FnOnce(&mut App) + Send>;
static JOBS: OnceLock<(Mutex<Vec<Done>>, isize)> = OnceLock::new();

thread_local! {
    static DEFERRED: RefCell<Vec<Box<dyn FnOnce()>>> = const { RefCell::new(Vec::new()) };
}

/// Run `f` on the UI thread once nothing is borrowed: for menus, dialogs and drags, which run their
/// own message loop and would otherwise make the app miss events until they end.
pub fn defer(msg: HWND, f: impl FnOnce() + 'static) {
    DEFERRED.with(|d| d.borrow_mut().push(Box::new(f)));
    unsafe {
        let _ = PostMessageW(Some(msg), WM_DEFER, WPARAM(0), LPARAM(0));
    }
}

/// A while after the island was last closed, give back the memory it used.
const T_TIDY: usize = 25;

pub fn tidy_soon(msg: HWND) {
    unsafe {
        SetTimer(Some(msg), T_TIDY, 5000, None);
    }
}

/// Run `f` on the UI thread, from any thread.
pub fn post(f: impl FnOnce(&mut App) + Send + 'static) {
    if let Some((q, hwnd)) = JOBS.get() {
        q.lock().unwrap().push(Box::new(f));
        unsafe {
            let _ = PostMessageW(Some(HWND(*hwnd as _)), WM_JOB, WPARAM(0), LPARAM(0));
        }
    }
}

/// Run `work` on a worker thread, then `done` with its result on the UI thread.
pub fn background<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static, done: impl FnOnce(&mut App, T) + Send + 'static) {
    std::thread::spawn(move || {
        let r = work();
        post(move |a| done(a, r));
    });
}

pub struct App {
    pub msg: HWND,
    pub st: State,
    /// The island in use; with one on every screen, `more` holds the others.
    pub island: Island,
    pub more: Vec<Island>,
    pub front: crate::front::Front,
    pub settings: crate::settings::Settings,
    pub wallpaper: crate::wallpaper::Wallpaper,
    /// The settings the minute timer was last checked for.
    usage_rev: u32,
    pub bars: crate::taskbar::Bars,
    pub desk: crate::desktop::Desk,
    tray: Tray,
    taskbar_created: u32,
    shot_all: bool,
    pub chimes: u32,
    _devices: Option<crate::services::audio::DeviceWatch>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

pub fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

pub fn install(app: App) {
    APP.with(|a| *a.borrow_mut() = Some(app));
    with_app(|a| a.started());
}

pub fn uninstall() {
    let app = APP.with(|a| a.borrow_mut().take());
    if let Some(mut a) = app {
        unsafe {
            let _ = RemoveClipboardFormatListener(a.msg);
        }
        a.bars.shutdown();
        a.wallpaper.stop();
        a.st.pads.save();
        a.st.phone = None;
        if a.st.clips.dirty {
            a.st.clips.save();
        }
        if let Some(r) = a.st.rec.take() {
            r.finish(); // so the video plays
        }
    }
}

pub extern "system" fn wndproc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if m == WM_MOUSEACTIVATE && unsafe { GetWindowLongPtrW(h, GWL_EXSTYLE) } & WS_EX_NOACTIVATE.0 as isize != 0 {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    if m == WM_DEFER {
        for f in DEFERRED.with(|d| std::mem::take(&mut *d.borrow_mut())) {
            f();
        }
        return LRESULT(0);
    }
    if let Some(Some(r)) = with_app(|a| a.handle(h, m, wp, lp)) {
        return r;
    }
    unsafe { DefWindowProcW(h, m, wp, lp) }
}

impl App {
    pub fn new(msg: HWND) -> windows_core::Result<App> {
        let _ = JOBS.set((Mutex::new(Vec::new()), msg.0 as isize));
        let cfg = Config::load();
        let media_shared = Arc::new(Mutex::new(media::MediaInfo::default()));
        let cmd = media::start(msg.0 as isize, media_shared.clone());
        let audio = Audio::new(msg.0 as isize).map_err(|e| crate::log::write(&format!("audio: {e:?}"))).ok();
        let (vol, muted) = audio.as_ref().map(|a| a.level()).unwrap_or((0, false));
        let st = State {
            msg,
            cfg,
            media: Default::default(),
            art: None,
            art_color: Color::WHITE,
            art_sides: [Color::WHITE; 2],
            art_id: 0,
            media_shared,
            cmd,
            audio,
            vol,
            muted,
            sys: Default::default(),
            timer: Default::default(),
            reminders: Reminders::load(),
            weather: None,
            lyrics: Vec::new(),
            lyrics_key: String::new(),
            clips: clipboard::History::load(),
            snippets: clipboard::Snippets::load(),
            shelf: Shelf::load(),
            thumbs: HashMap::new(),
            copied: None,
            quick: Default::default(),
            widgets: Default::default(),
            todo: crate::services::widgets::Todo::load(),
            bright: None,
            screen_bright: None,
            battery: Default::default(),
            locks: crate::events::lock_states(),
            lock_down: [false; 2],
            mic: Vec::new(),
            cam: Vec::new(),
            downloads: crate::services::downloads::Downloads {
                folder: crate::config::test_path("downloads").or_else(|| controls::known_folder(&windows::Win32::UI::Shell::FOLDERID_Downloads)).unwrap_or_default(),
                active: Vec::new(),
            },
            rec: None,
            missed: 0,
            update: Default::default(),
            alerts: Default::default(),
            events: None,
            no_calendar: false,
            known: (false, false),
            pads: crate::services::pad::Pads::load(),
            usage: crate::services::devices::Usage::load(),
            phone: None,
            open_on: 0,
            brightness: None,
            dnd_skip: false,
        };
        crate::ui::surface::hide_from_capture(st.cfg.bool("hide_from_capture"));
        let island = Island::new(&st, crate::screens::primary())?;
        let taskbar_created = unsafe { RegisterWindowMessageW(windows_core::w!("TaskbarCreated")) };
        Ok(App { msg, st, island, more: Vec::new(), front: Default::default(), settings: Default::default(), wallpaper: Default::default(), usage_rev: u32::MAX, bars: crate::taskbar::Bars::new(msg), desk: crate::desktop::Desk::new(msg), tray: Tray::new(msg), taskbar_created, shot_all: false, chimes: 0, _devices: crate::services::audio::DeviceWatch::new(msg.0 as isize).ok() })
    }

    /// Notch's own icon, again: the tray it was in is a new one.
    pub fn show_icon(&mut self) {
        self.tray.add();
    }

    fn started(&mut self) {
        self.st.schedule_reminders();
        self.st.schedule_dnd();
        self.fetch_weather();
        self.listen();
        self.bars.apply(&mut self.st);
        self.desk.sync(&mut self.st);
        crate::services::shelf::accept_drops(self.island.hwnd());
        self.place_islands();
        self.watch_front();
        self.start_updates();
        self.watch_alerts();
        self.fetch_events();
        self.sync_wallpaper();
        unsafe {
            let _ = AddClipboardFormatListener(self.msg);
            SetTimer(Some(self.msg), T_WEATHER, 15 * 60 * 1000, None);
        }
    }

    fn on_clipboard(&mut self) {
        if !self.st.cfg.bool("clipboard") || clipboard::is_ours(self.msg) {
            return;
        }
        let keep = self.st.cfg.num("clipboard_keep").clamp(1.0, 500.0) as usize;
        match clipboard::take(self.st.cfg.bool("clipboard_images")) {
            Some(clipboard::Taken::Text(t)) => {
                self.st.clips.add_text(t, keep);
                self.clips_changed();
            }
            Some(pic) => self.keep_picture(pic),
            None => {}
        }
    }

    fn keep_picture(&mut self, pic: clipboard::Taken) {
        background(
            move || {
                controls::com();
                clipboard::store_image(pic)
            },
            |a, c| {
                if let Some(c) = c {
                    let keep = a.st.cfg.num("clipboard_keep").clamp(1.0, 500.0) as usize;
                    a.st.clips.add(c, keep);
                    a.clips_changed();
                }
            },
        );
    }

    fn clips_changed(&mut self) {
        self.st.save_clips_soon();
        if self.island.is_open() {
            self.island.refresh(&mut self.st);
        }
    }

    /// Screenshot of the island's screen, or of all of them. The island gets out of the picture first.
    pub fn take_shot(&mut self, all: bool) {
        self.shot_all = all;
        self.island.hide();
        if all {
            self.more.iter_mut().for_each(|i| i.hide());
        }
        unsafe {
            SetTimer(Some(self.msg), T_SHOT, 200, None);
        }
    }

    fn shoot(&mut self) {
        let r = if self.shot_all {
            unsafe {
                let (x, y) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
                RECT { left: x, top: y, right: x + GetSystemMetrics(SM_CXVIRTUALSCREEN), bottom: y + GetSystemMetrics(SM_CYVIRTUALSCREEN) }
            }
        } else {
            self.island.screen_rect()
        };
        background(
            move || controls::screenshot(r),
            |a, s| {
                a.island.unhide();
                for i in &mut a.more {
                    i.unhide();
                    i.refresh(&mut a.st);
                }
                match s {
                    Some((path, png, dib)) => {
                        clipboard::set_image(a.msg, &png, &dib);
                        a.st.shelf.add(&[path.clone()]);
                        if a.st.cfg.bool("clipboard") && a.st.cfg.bool("clipboard_images") {
                            a.keep_picture(clipboard::Taken::Png(png));
                        }
                        a.island.popup_file(&mut a.st, "Screenshot saved and copied", crate::ui::icons::SCREENSHOT, path);
                    }
                    None => {
                        crate::log::write("screenshot failed");
                        a.island.refresh(&mut a.st);
                    }
                }
            },
        );
    }

    fn fetch_weather(&self) {
        let (city, f) = (self.st.cfg.str("city").to_string(), self.st.cfg.bool("fahrenheit"));
        background(
            move || crate::services::weather::fetch(&city, f),
            |a, w| {
                a.st.weather = Some(w);
                a.st.widgets.rev += 1;
                a.island.paint(&a.st);
            },
        );
    }

    fn handle(&mut self, h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        let r = self.route(h, m, wp, lp);
        if matches!(m, WM_TIMER | WM_JOB | WM_VOL | WM_MEDIA | WM_LBUTTONUP | WM_POWERBROADCAST) {
            self.bars.sync(&mut self.st);
        }
        if matches!(m, WM_TIMER | WM_JOB | WM_MEDIA | WM_LBUTTONUP | WM_CHAR) {
            self.desk.sync(&mut self.st);
        }
        if matches!(m, WM_TIMER | WM_JOB | WM_VOL | WM_MEDIA | WM_LBUTTONUP) {
            for i in &mut self.more {
                i.sync(&mut self.st);
            }
            // count the minutes only for someone who looks at them
            if self.usage_rev != self.st.cfg.rev {
                self.usage_rev = self.st.cfg.rev;
                unsafe {
                    if crate::services::widgets::used(&self.st, "screentime") {
                        SetTimer(Some(self.msg), devices::T_USAGE, 60_000, None);
                    } else {
                        let _ = KillTimer(Some(self.msg), devices::T_USAGE);
                    }
                }
            }
        }
        r
    }

    pub fn open_settings(&mut self, page: Option<&str>) {
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
        }
        self.settings.open(&self.st, &crate::screens::at(p), page);
    }

    /// A setting was changed in the settings window: make it so.
    pub fn setting_changed(&mut self, key: &'static str) {
        match key {
            "city" | "fahrenheit" => {
                self.st.weather = None;
                self.fetch_weather();
            }
            k if k.starts_with("taskbar") || k == "own_tray" => self.bars.apply(&mut self.st),
            k if k.starts_with("dnd_") => {
                self.st.schedule_dnd();
                self.after_dnd();
            }
            "ics_url" => {
                self.st.events = None;
                self.fetch_events();
            }
            "hud_locks" => {
                self.st.locks = events::lock_states();
                events::hear_locks(self.msg, self.st.cfg.bool(key));
            }
            "notifications" => crate::services::watch::NOTIFICATIONS.store(self.st.cfg.bool(key), std::sync::atomic::Ordering::Relaxed),
            "hide_from_capture" => crate::ui::surface::hide_from_capture(self.st.cfg.bool(key)),
            "tickers" | "currency_base" | "currencies" | "photos_dir" | "ping_host" => self.st.widgets.again(),
            "price_alerts" | "uptime_urls" => self.watch_alerts(),
            "lyrics" => {
                self.st.lyrics_key.clear();
                self.on_media();
            }
            "hide_in_fullscreen" => self.step_aside(),
            "island_screens" => self.place_islands(),
            k if k.starts_with("wallpaper") => self.sync_wallpaper(),
            _ => {}
        }
        for i in std::iter::once(&mut self.island).chain(&mut self.more) {
            i.place(&self.st); // its size and place
            i.refresh(&mut self.st);
        }
        self.desk.sync(&mut self.st);
        self.bars.paint(&self.st);
        self.settings.paint(&self.st);
    }

    fn route(&mut self, h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        if h == self.island.hwnd() {
            return self.island.handle(&mut self.st, m, wp, lp);
        }
        if let Some(i) = self.more.iter().position(|m| m.hwnd() == h) {
            if !matches!(m, WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONUP | WM_MOUSEWHEEL) {
                return self.more[i].handle(&mut self.st, m, wp, lp);
            }
            self.use_island(h);
            return self.island.handle(&mut self.st, m, wp, lp);
        }
        if self.settings.owns(h) {
            return self.settings.handle(&mut self.st, m, wp, lp);
        }
        if self.desk.owns(h) {
            return self.desk.handle(&mut self.st, h, m, wp, lp);
        }
        if h != self.msg {
            return self.bars.handle(&mut self.st, h, m, wp, lp);
        }
        if self.bars.on_msg(&mut self.st, m, wp, lp) {
            return Some(LRESULT(0));
        }
        match m {
            WM_MEDIA => self.on_media(),
            WM_JOB => {
                let jobs: Vec<Done> = JOBS.get().map(|(q, _)| std::mem::take(&mut *q.lock().unwrap())).unwrap_or_default();
                for j in jobs {
                    j(self);
                }
            }
            WM_VOL => {
                let (v, mu) = (wp.0 as u32, lp.0 != 0);
                if v != self.st.vol || mu != self.st.muted {
                    self.st.vol = v;
                    self.st.muted = mu;
                    if self.st.cfg.bool("hud_volume") {
                        self.island.popup_volume(&mut self.st);
                    } else {
                        self.island.refresh(&mut self.st);
                    }
                }
            }
            WM_TIMER => match wp.0 {
                T_REMIND => {
                    for r in self.st.reminders.take_due() {
                        self.island.popup_reminder(&mut self.st, r);
                        self.ring();
                    }
                    self.st.schedule_reminders();
                }
                T_WEATHER => {
                    self.fetch_weather();
                    if self.st.has_calendar() {
                        self.fetch_events();
                    }
                }
                updater::T_UPDATE => self.on_update_timer(),
                alerts::T_ALERTS => self.check_alerts(),
                crate::front::T_FRONT => {
                    self.once(crate::front::T_FRONT);
                    self.on_front();
                }
                phone::T_PHONE => self.on_phone_timer(),
                T_TIDY => unsafe {
                    let _ = KillTimer(Some(self.msg), T_TIDY);
                    crate::util::tidy_memory();
                },
                pad::T_NOTE => {
                    self.once(pad::T_NOTE);
                    self.st.pads.save();
                }
                devices::T_USAGE => {
                    self.st.usage.minute(self.st.media.playing, self.front.full.is_some());
                    self.st.widgets.rev += 1;
                }
                T_SAVE => {
                    self.once(T_SAVE);
                    if self.st.clips.dirty {
                        self.st.clips.save();
                    }
                }
                T_COPIED => {
                    self.once(T_COPIED);
                    self.st.copied = None;
                    self.island.paint(&self.st);
                }
                T_DND => {
                    self.st.schedule_dnd();
                    self.after_dnd();
                }
                T_SHOT => {
                    self.once(T_SHOT);
                    self.shoot();
                }
                events::T_CHIME => self.on_chime(),
                events::T_DEVICE => {
                    self.once(events::T_DEVICE);
                    self.on_device();
                }
                events::T_RECORD => {
                    self.once(events::T_RECORD);
                    self.record();
                }
                t @ crate::desktop::T_FIRST..=crate::desktop::T_LAST => self.desk.on_timer(&mut self.st, t),
                t @ crate::taskbar::T_FIRST..=crate::taskbar::T_LAST => self.bars.on_timer(&mut self.st, t),
                _ => {}
            },
            tray::WM_TRAY => match (lp.0 & 0xffff) as u32 {
                WM_LBUTTONUP => self.island.open_now(&mut self.st),
                WM_RBUTTONUP => {
                    let (msg, dnd, clock) = (self.msg, self.st.dnd(), self.st.cfg.bool("day_clock"));
                    defer(msg, move || {
                        let cmd = Tray::menu(msg, dnd, clock);
                        with_app(|a| match cmd {
                            tray::CMD_QUIT => unsafe { PostQuitMessage(0) },
                            tray::CMD_OPEN => a.island.open_now(&mut a.st),
                            tray::CMD_CLOCK => {
                                a.st.cfg.set("day_clock", (!clock).into());
                                a.desk.sync(&mut a.st);
                            }
                            tray::CMD_SETTINGS => a.open_settings(None),
                            tray::CMD_DND => {
                                a.st.toggle_dnd();
                                a.island.refresh(&mut a.st);
                            }
                            _ => {}
                        });
                    });
                }
                _ => {}
            },
            WM_CLIPBOARDUPDATE => self.on_clipboard(),
            WM_TIMECHANGE => self.desk.tick(&mut self.st),
            WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
                if m == WM_DISPLAYCHANGE {
                    self.place_islands();
                    self.bars.screens_changed();
                    self.desk.screens_changed();
                }
            }
            // Windows is signing out or shutting down: its taskbar must be back before we're ended
            // Setup asks it to close
            WM_CLOSE => unsafe { PostQuitMessage(0) },
            WM_ENDSESSION => {
                if wp.0 != 0 {
                    self.st.pads.save();
                    self.bars.shutdown();
                }
            }
            WM_DEVICE => unsafe {
                SetTimer(Some(self.msg), events::T_DEVICE, 600, None);
            },
            WM_INPUT => {
                self.on_raw_key(lp);
                return None; // Windows cleans up after it
            }
            #[cfg(debug_assertions)]
            WM_DUMP => {
                self.desk.dump();
                self.settings.dump();
                self.bars.dump();
                self.island.dump("island");
                for (i, m) in self.more.iter_mut().enumerate() {
                    m.dump(&format!("island{}", i + 2));
                }
            }
            #[cfg(debug_assertions)]
            WM_SAMPLE => self.sample(wp.0),
            WM_POWERBROADCAST => {
                if wp.0 == PBT_POWERSETTINGCHANGE as usize && lp.0 != 0 {
                    self.on_power_setting(lp);
                }
                // back from sleep: reminders may be overdue, weather is stale
                if wp.0 == 0x12 {
                    self.st.schedule_reminders();
                    self.st.schedule_dnd();
                    self.fetch_weather();
                    if self.st.has_calendar() {
                        self.fetch_events();
                    }
                    self.desk.tick(&mut self.st);
                }
            }
            _ if m == self.taskbar_created && m != 0 => {
                self.tray.add();
                self.bars.explorer_said(&mut self.st);
                self.desk.pin();
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }

    fn once(&self, timer: usize) {
        unsafe {
            let _ = KillTimer(Some(self.msg), timer);
        }
    }

    #[cfg(debug_assertions)]
    pub fn made_up(&mut self, playing: bool) {
        let m = media::made_up(playing);
        if let Some(a) = &m.art {
            self.st.art_color = Color::rgb(a.color[0], a.color[1], a.color[2]);
            self.st.art_sides = a.sides.map(|c| Color::rgb(c[0], c[1], c[2]));
            self.st.art = Image::from_bgra(&a.px, media::ART, media::ART);
            self.st.art_id = m.art_id;
        }
        let lines = ["City lights are fading slow", "Radio hums a tune we know", "Windows down, the night is wide", "Take the long way, stay and ride", "Every mile a little lighter", "Every star a little brighter"];
        self.st.lyrics = lines.iter().enumerate().map(|(i, l)| (74.0 + i as f64 * 6.0, l.to_string())).collect();
        self.st.media = m;
        self.island.refresh(&mut self.st);
        self.bars.paint(&self.st);
    }

    fn on_media(&mut self) {
        #[cfg(debug_assertions)]
        if self.st.media.app == "made up" {
            return;
        }
        let info = self.st.media_shared.lock().unwrap().clone();
        if info.art_id != self.st.art_id {
            self.st.art_id = info.art_id;
            self.st.art = info.art.as_ref().and_then(|a| {
                self.st.art_color = Color::rgb(a.color[0], a.color[1], a.color[2]);
                self.st.art_sides = a.sides.map(|c| Color::rgb(c[0], c[1], c[2]));
                Image::from_bgra(&a.px, media::ART, media::ART)
            });
        }
        let key = format!("{}\u{1}{}", info.title, info.artist);
        if key != self.st.lyrics_key {
            self.st.lyrics_key = key.clone();
            self.st.lyrics.clear();
            if info.has && self.st.cfg.bool("lyrics") {
                let (t, ar, al, d) = (info.title.clone(), info.artist.clone(), info.album.clone(), info.duration);
                background(
                    move || lyrics::fetch(&t, &ar, &al, d),
                    move |a, lines| {
                        if a.st.lyrics_key == key {
                            a.st.lyrics = lines;
                            a.island.refresh(&mut a.st);
                        }
                    },
                );
            }
        }
        self.st.media = info;
        self.island.refresh(&mut self.st);
        self.bars.paint(&self.st);
    }
}
