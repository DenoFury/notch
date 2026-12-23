//! The island: resting pill, popups, and the open card with five tabs.
mod controls;
pub mod pet;
pub mod popup;
mod shelf;
pub mod tabs;
pub mod widgets;

use crate::app::{defer, with_app, State};
use crate::screens::Screen;
use crate::services::controls as quick;
use crate::services::media::Cmd;
use crate::services::reminders::Reminder;
use crate::ui::{icons, input::Key, Align, Canvas, Color, Hits, Frames, Pace, Rect, Spring, Surface, TextField};
use crate::ui::frames;
use controls::Switch;
use crate::services::pad::Pad;
use popup::{Act, Popup};
use std::collections::VecDeque;
use std::time::Instant;
use windows::Devices::Radios::RadioKind;
use windows::Win32::Foundation::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const G: f32 = 40.0; // room around the island for its glow, the same on every side
const NAV_H: f32 = 40.0;
const NAV_GAP: f32 = 10.0;
const T_POP: usize = 2;
const T_CLOSE: usize = 3;
const T_OPEN: usize = 5;
const T_TICK: usize = 6;
const T_PET: usize = 7;
const WM_LEAVE: u32 = 0x02A3;
const AREA_H: f32 = 196.0; // what the open card has for a tab

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Home,
    Music,
    Shelf,
    Controls,
    Widgets,
}
pub const TABS: [(Tab, &str, &str); 5] = [
    (Tab::Home, "Home", icons::HOME),
    (Tab::Music, "Music", icons::MUSIC),
    (Tab::Shelf, "Shelf", icons::TRAY),
    (Tab::Controls, "Controls", icons::SLIDERS),
    (Tab::Widgets, "Widgets", icons::GRID),
];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit {
    Body,
    Tab(Tab),
    Gear,
    Prev,
    Toggle,
    Next,
    Seek,
    Volume,
    Mute,
    Preset(u32),
    StopTimer,
    Mirror,
    Field,
    PopButton(usize),
    Record,
    CallMute,
    DropReminder(usize),
    // Shelf (indexes into the lists they show)
    ShelfAdd,
    ShelfClear,
    File(usize),
    FileDrop(usize),
    ClipTab(u8),
    ClipField,
    ClipClear,
    Clip(usize),
    ClipPin(usize),
    ClipStar(usize),
    ClipDrop(usize),
    Snip(usize),
    SnipDrop(usize),
    // Controls
    Bright,
    Switch(Switch),
    Shot(bool),
    Snipping,
    Slot(usize),
    // Widgets
    Widget(usize),
    WidgetAdd,
    TodoToggle(usize),
    TodoField,
    Note,
    Calc,
    Phone,
    Web(usize),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode {
    Idle,
    Music,
    Timer,
    Volume,
    Recording,
    Call,
    Download,
    Quiet,
    Popup,
    Open,
}

pub struct Island {
    surf: Surface,
    screen: Screen,
    w: Spring,
    h: Spring,
    r: Spring,
    fade: Spring,
    glow: Spring,
    nav: Spring,
    mode: Mode,
    open: bool,
    tab: Tab,
    show_vol: bool,
    last: Instant,
    animating: bool,
    viz_on: bool,
    tick_on: bool,
    levels: [f32; 4],
    /// Runs while the bars dance; their motion follows real time, not the number of frames.
    phase: f32,
    heard: f32,
    peak: f32,
    loudest: f32,
    /// The glow's colours now, on their way to the cover's.
    tint: [Color; 2],
    frames: Frames,
    hits: Hits<Hit>,
    tracking: bool,
    hover: Option<Hit>,
    drag: Option<(Hit, Rect)>,
    seek_preview: Option<f32>,
    popup: Option<Popup>,
    /// Popups waiting for the current one, or for the card to close.
    queue: VecDeque<Popup>,
    field: TextField,
    tick_ms: u32,
    clip_field: TextField, // search, or a new snippet
    todo_field: TextField,
    clip_tab: u8,
    scroll_files: Spring, // the files, or the widgets
    scroll_clips: Spring,
    mouse: (f32, f32),
    /// A file pressed but not yet released: a click opens it, moving drags it out.
    press: Option<(String, f32, f32)>,
    /// Files are being dragged over the island.
    dropping: bool,
    /// Out of the way while a screenshot is taken.
    hidden: bool,
    /// Something fills this screen: only urgent popups show.
    away: bool,
    pet: pet::Pet,
    /// What the resting island last showed.
    seen: u64,
}

/// Test copies sit lower, next to the installed Notch.
pub fn dy() -> i32 {
    static DY: std::sync::OnceLock<i32> = std::sync::OnceLock::new();
    *DY.get_or_init(|| std::env::var("NOTCH_DY").ok().and_then(|v| v.parse().ok()).unwrap_or(0))
}

fn dims(m: Mode) -> (f32, f32, f32) {
    match m {
        Mode::Idle => (180.0, 32.0, 16.0),
        Mode::Music | Mode::Volume => (310.0, 38.0, 19.0),
        Mode::Timer => (230.0, 38.0, 19.0),
        Mode::Recording => (190.0, 38.0, 19.0),
        Mode::Call => (270.0, 38.0, 19.0),
        Mode::Download => (330.0, 38.0, 19.0),
        Mode::Quiet => (250.0, 38.0, 19.0),
        Mode::Popup => (400.0, 62.0, 26.0), // its content decides
        Mode::Open => (840.0, 272.0, 30.0),
    }
}

impl Drop for Island {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::System::Ole::RevokeDragDrop(self.surf.hwnd);
        }
    }
}

impl Island {
    pub fn new(st: &State, screen: Screen) -> windows_core::Result<Island> {
        let mut surf = Surface::new(true, Default::default())?;
        surf.scale = screen.scale * st.cfg.num("scale").clamp(0.6, 2.0) as f32;
        let (w, h, r) = dims(Mode::Idle);
        let frames = Frames::new(surf.hwnd);
        let mut isl = Island {
            surf,
            screen,
            w: Spring::new(w, 0.3),
            h: Spring::new(h, 0.3),
            r: Spring::new(r, 0.3),
            fade: Spring::smooth(1.0, 0.01),
            glow: Spring::gentle(0.0, 0.004),
            nav: Spring::smooth(0.0, 0.01),
            mode: Mode::Idle,
            open: false,
            tab: Tab::Home,
            show_vol: false,
            last: Instant::now(),
            animating: false,
            viz_on: false,
            tick_on: false,
            levels: [0.0; 4],
            phase: 0.0,
            heard: 0.0,
            peak: 0.0,
            loudest: 0.01,
            tint: [Color::WHITE; 2],
            frames,
            hits: Default::default(),
            tracking: false,
            hover: None,
            drag: None,
            seek_preview: None,
            popup: None,
            queue: VecDeque::new(),
            field: TextField::default(),
            tick_ms: 0,
            clip_field: TextField::default(),
            todo_field: TextField::default(),
            clip_tab: 0,
            scroll_files: Spring::smooth(0.0, 0.3),
            scroll_clips: Spring::smooth(0.0, 0.3),
            mouse: (0.0, 0.0),
            press: None,
            dropping: false,
            hidden: false,
            away: false,
            pet: pet::Pet::default(),
            seen: 0,
        };
        isl.paint(st);
        Ok(isl)
    }

    pub fn hwnd(&self) -> HWND {
        self.surf.hwnd
    }

    pub fn monitor(&self) -> windows::Win32::Graphics::Gdi::HMONITOR {
        self.screen.hmon
    }
    pub fn is_open(&self) -> bool {
        self.open
    }
    pub fn screen_rect(&self) -> RECT {
        self.screen.rect
    }
    pub fn hide(&mut self) {
        self.open = false;
        self.hidden = true;
        self.surf.show(false);
    }
    pub fn unhide(&mut self) {
        self.hidden = false;
    }
    /// Nothing but the resting island, so it can move to another screen.
    pub fn idle(&self) -> bool {
        !self.open && !self.show_vol && self.popup.is_none() && !self.dropping
    }
    /// Something fills this screen, or no longer does.
    pub fn set_away(&mut self, st: &mut State, on: bool) {
        if on != self.away {
            self.away = on;
            if on && self.open {
                self.close(st);
            }
            self.refresh(st);
        }
    }
    /// The main island did all the work: only repaint this one when what it shows has changed.
    pub fn sync(&mut self, st: &mut State) {
        let now = st.resting();
        if std::mem::replace(&mut self.seen, now) != now {
            self.refresh(st);
        }
    }

    /// Files dragged over the island: open the shelf to show where they'll land.
    pub fn drag_over(&mut self, st: &mut State, on: bool) {
        self.dropping = on;
        unsafe {
            if on {
                let _ = KillTimer(Some(self.surf.hwnd), T_CLOSE);
                self.popup = None;
                self.open_tab(st, Tab::Shelf);
            } else {
                SetTimer(Some(self.surf.hwnd), T_CLOSE, 350, None);
                self.paint(st);
            }
        }
    }
    pub fn dropped(&mut self, st: &mut State) {
        self.dropping = false;
        self.scroll_files.set(0.0);
        self.refresh(st);
        unsafe {
            // the pointer may already be gone, and then no "mouse left" will come
            SetTimer(Some(self.surf.hwnd), T_CLOSE, 1500, None);
        }
    }

    pub fn open_tab(&mut self, st: &mut State, t: Tab) {
        if self.open && t == Tab::Controls {
            st.read_quick(None);
        }
        self.tab = t;
        self.open_now(st);
    }

    pub fn close(&mut self, st: &mut State) {
        self.open = false;
        self.field.focused = false;
        self.clip_field.focused = false;
        self.clip_field.clear();
        self.todo_field.focused = false;
        self.press = None;
        st.pads.stop(self.surf.hwnd);
        if self.popup.is_none() {
            self.next(st);
        }
        self.refresh(st);
        crate::front::soon(100);
        crate::app::tidy_soon(st.msg);
    }

    /// Pictures and switch states for the tab on screen; nothing is kept once the card closes.
    fn feed(&mut self, st: &mut State) {
        let me = self.surf.hwnd.0 as isize;
        if !self.open {
            if st.open_on == me {
                st.thumbs = Default::default();
                st.open_on = 0;
            }
            return;
        }
        st.open_on = me;
        match self.tab {
            Tab::Shelf => {
                let want = shelf::wanted(st);
                st.load_thumbs(want);
            }
            Tab::Controls => {
                let want = controls::wanted(st);
                st.load_thumbs(want);
            }
            Tab::Widgets => {
                st.sys.sample_more();
                let shown = crate::services::widgets::chosen(st);
                crate::services::widgets::feed(st, &shown);
                let max = widgets::scroll_max(st, AREA_H);
                self.scroll_files.set(self.scroll_files.t.clamp(0.0, max));
                return;
            }
            _ => {}
        }
        let (f, c) = shelf::scroll_max(st, AREA_H, self.clip_tab, &self.clip_field.text);
        self.scroll_files.set(self.scroll_files.t.clamp(0.0, f));
        self.scroll_clips.set(self.scroll_clips.t.clamp(0.0, c));
    }

    /// Hanging from the screen's edge instead of floating under it.
    fn hangs(st: &State) -> bool {
        st.cfg.str("shape") == "notch"
    }

    fn top(st: &State) -> f32 {
        if Self::hangs(st) {
            return 0.0;
        }
        st.cfg.num("top_margin").clamp(0.0, 40.0) as f32
    }

    fn target(&self, st: &State) -> Mode {
        if self.open {
            Mode::Open
        } else if self.popup.is_some() {
            Mode::Popup
        } else if self.show_vol {
            Mode::Volume
        } else if st.rec.is_some() {
            Mode::Recording
        } else if st.call().is_some() {
            Mode::Call
        } else if st.media.has && st.media.playing {
            Mode::Music
        } else if st.timer.running() {
            Mode::Timer
        } else if st.cfg.bool("hud_downloads") && !st.downloads.active.is_empty() {
            Mode::Download
        } else if st.media.has {
            Mode::Music
        } else if st.dnd() {
            Mode::Quiet
        } else {
            Mode::Idle
        }
    }

    /// Re-aim at the current state; animates if anything changes, otherwise one repaint.
    pub fn refresh(&mut self, st: &mut State) {
        let m = self.target(st);
        let (mut w, mut h, mut r) = dims(m);
        if let (Mode::Popup, Some(p)) = (m, &self.popup) {
            (w, h) = p.size();
            r = (h / 2.0).min(26.0);
        }
        // whole pixels at rest keep the edges crisp, and an even width keeps it centred
        let k = self.surf.scale;
        w = (w * k / 2.0).round() * 2.0 / k;
        h = (h * k).round() / k;
        if m != self.mode || (w, h) != (self.w.t, self.h.t) {
            self.mode = m;
            self.w.set(w);
            self.h.set(h);
            self.r.set(r);
            self.fade.jump(0.0);
            self.fade.set(1.0);
        }
        self.glow.set(if st.cfg.bool("glow") && st.media.playing && st.art.is_some() { 1.0 } else { 0.0 });
        self.nav.set(if self.open { 1.0 } else { 0.0 });
        self.mind_pet(st);
        self.feed(st);
        self.kick(st);
    }

    /// The pet is awake while something happens, and blinks now and then until it falls asleep.
    fn mind_pet(&mut self, st: &State) {
        let on = pet::on(st);
        if on && (st.media.playing || self.mode == Mode::Open || self.mode == Mode::Popup) {
            self.pet.wake();
        }
        if on && !self.pet.running && !self.pet.resting() {
            self.pet.running = true;
            unsafe {
                SetTimer(Some(self.surf.hwnd), T_PET, 2500, None);
            }
        }
    }

    fn pet_rect(&self, st: &State) -> Rect {
        let b = self.shape(st).0;
        Rect::new(b.x - pet::W - 3.0, b.bottom() - pet::H, pet::W, pet::H)
    }

    fn paint_pet(&mut self, st: &State) {
        if self.hidden || self.away || self.animating {
            return;
        }
        let r = self.pet_rect(st);
        let (body, nav) = self.shape(st);
        self.with_look(|surf, look| surf.part(Rect::new(r.x - 1.0, r.y - 3.0, r.w + 2.0, r.h + 4.0), |c| draw(c, st, look, body, nav, &mut Hits::default())));
    }

    pub fn move_to(&mut self, st: &mut State, s: Screen) {
        self.screen = s;
        self.place(st);
        self.refresh(st);
    }

    pub fn place(&mut self, st: &State) {
        self.surf.scale = self.screen.scale * st.cfg.num("scale").clamp(0.6, 2.0) as f32;
        self.paint(st);
    }

    pub fn open_now(&mut self, st: &mut State) {
        if !self.open && self.tab == Tab::Controls {
            st.read_quick(None);
        }
        self.open = true;
        self.show_vol = false;
        // a popup makes room, and comes back afterwards if it still had something to say
        if let Some(p) = self.popup.take().filter(|p| !p.brief()) {
            self.queue.push_front(p);
        }
        self.refresh(st);
    }

    /// Show a popup now, or once what's on screen allows it.
    pub fn show(&mut self, st: &mut State, p: Popup) {
        let covered = self.popup.as_ref().is_some_and(|c| c.urgent || (!c.brief() && !p.urgent && !p.brief() && c.kicker != p.kicker));
        if covered || (self.open && !p.urgent) {
            if !p.brief() && self.queue.len() < 6 {
                self.queue.push_back(p);
            }
            return;
        }
        // something short, like Caps Lock, only borrows the place of a longer one
        if let Some(c) = self.popup.take().filter(|c| !c.brief() && c.kicker != p.kicker) {
            self.queue.push_front(c);
        }
        self.put(st, p);
    }

    fn put(&mut self, st: &mut State, p: Popup) {
        unsafe {
            SetTimer(Some(self.surf.hwnd), T_POP, (p.secs * 1000.0) as u32, None);
        }
        if p.urgent && self.open {
            self.open = false;
            self.field.focused = false;
            self.clip_field.focused = false;
            self.todo_field.focused = false;
        }
        self.show_vol = false;
        self.popup = Some(p);
        if self.mode == Mode::Popup {
            self.fade.jump(0.0); // same shape, new content
            self.fade.set(1.0);
        }
        self.refresh(st);
    }

    fn next(&mut self, st: &mut State) {
        if let Some(p) = self.queue.pop_front() {
            self.put(st, p);
        }
    }

    fn end_popup(&mut self, st: &mut State) {
        self.popup = None;
        self.next(st);
        self.refresh(st);
        crate::front::soon(100); // it may have waited to move to another screen
    }

    /// Is a reminder still waiting for an answer?
    pub fn reminding(&self) -> bool {
        self.popup.as_ref().is_some_and(|p| p.buttons.iter().any(|b| matches!(b.1, Act::Snooze(_))))
    }

    pub fn popup_reminder(&mut self, st: &mut State, r: Reminder) {
        let mut p = Popup::new(icons::BELL, "Reminder", r.what.clone(), 120.0);
        p.buttons = vec![("Snooze 10m", Act::Snooze(r)), ("Done", Act::Dismiss)];
        p.primary = true;
        p.urgent = true;
        p.click = Act::Card;
        self.show(st, p);
    }

    pub fn popup_file(&mut self, st: &mut State, kicker: &str, icon: &'static str, path: String) {
        let mut p = Popup::new(icon, kicker, crate::services::shelf::name(&path), 5.0);
        p.click = Act::Open(path.clone());
        p.buttons = vec![("Open", Act::Open(path.clone())), ("Show", Act::Show(path))];
        self.show(st, p);
        self.refresh(st);
    }

    fn act(&mut self, st: &mut State, a: Act) {
        match a {
            Act::Dismiss => {}
            Act::Card => {
                self.popup = None;
                return self.open_now(st);
            }
            Act::Open(f) => crate::util::open(&f),
            Act::Show(f) => crate::services::shelf::show_in_folder(&f),
            Act::Snooze(r) => {
                st.reminders.snooze(&r, 10.0);
                st.schedule_reminders();
            }
            Act::Focus(m) => st.timer.start(m, false),
            Act::Break(m) => st.timer.start(m, true),
            Act::Update => crate::app::post(|a| a.install_update()),
        }
        self.end_popup(st);
    }

    pub fn popup_volume(&mut self, st: &mut State) {
        if !self.open {
            self.show_vol = true;
            unsafe {
                SetTimer(Some(self.surf.hwnd), T_POP, 1500, None);
            }
        }
        self.refresh(st);
    }

    fn kick(&mut self, st: &State) {
        let moving = [self.w, self.h, self.r, self.fade, self.glow, self.nav, self.scroll_files, self.scroll_clips].iter().any(|s| s.moving()) || self.tint_moving(st);
        if moving && !self.animating {
            self.animating = true;
            self.last = Instant::now();
            self.frames.set(Pace::Full);
        }
        if !moving {
            self.paint(st);
        }
        self.timers(st);
    }

    /// Run the visualiser and the 1-second tick only while something on screen needs them.
    fn timers(&mut self, st: &State) {
        let viz = st.media.playing && self.mode == Mode::Music && !self.animating && st.audio.is_some();
        if viz != self.viz_on {
            self.viz_on = viz;
            if viz {
                self.last = Instant::now();
            } else if !self.animating {
                self.levels = [0.0; 4];
            }
        }
        self.frames.set(if self.animating { Pace::Full } else if viz { Pace::Calm } else { Pace::Off });
        // lyrics need finer steps than the clock
        let ms = if self.open && self.tab == Tab::Music && st.media.playing && !st.lyrics.is_empty() {
            250
        } else if self.open || st.timer.running() || matches!(self.mode, Mode::Recording | Mode::Call | Mode::Download) {
            1000
        } else {
            0
        };
        if ms != self.tick_ms {
            self.tick_ms = ms;
            unsafe {
                if ms > 0 {
                    SetTimer(Some(self.surf.hwnd), T_TICK, ms, None);
                } else {
                    let _ = KillTimer(Some(self.surf.hwnd), T_TICK);
                }
            }
        }
        let _ = self.tick_on;
    }

    pub fn handle(&mut self, st: &mut State, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match m {
            WM_TIMER => self.on_timer(st, wp.0),
            frames::WM_FRAME => self.on_frame(st),
            WM_MOUSEMOVE => self.on_move(st, lp),
            WM_LEAVE => {
                self.tracking = false;
                self.press = None;
                if self.hover.take().is_some() {
                    self.paint(st);
                }
                unsafe {
                    let _ = KillTimer(Some(self.surf.hwnd), T_OPEN);
                    if self.open && self.drag.is_none() {
                        SetTimer(Some(self.surf.hwnd), T_CLOSE, 350, None);
                    }
                }
            }
            WM_LBUTTONDOWN => self.on_down(st, lp),
            WM_LBUTTONUP => self.on_up(st, lp),
            WM_MOUSEWHEEL => {
                let d = ((wp.0 >> 16) & 0xffff) as i16 as f32 / 120.0;
                if self.open && matches!(self.tab, Tab::Shelf | Tab::Widgets) {
                    let left = self.tab == Tab::Widgets || self.mouse.0 < G + 20.0 + 316.0;
                    let s = if left { &mut self.scroll_files } else { &mut self.scroll_clips };
                    if self.hover == Some(Hit::Note) && st.pads.typing(self.surf.hwnd) {
                        st.pads.note.wheel(d);
                        self.paint(st);
                        return Some(LRESULT(0));
                    }
                    let row = if self.tab == Tab::Widgets { 102.0 } else if left { 84.0 } else { 72.0 };
                    let to = s.t - d * row;
                    s.set(to);
                    self.refresh(st); // keeps it within the list
                    return Some(LRESULT(0));
                }
                // anywhere else on the island, scrolling is the volume
                if let Some(a) = &st.audio {
                    a.set_level((st.vol as f32 + d * 2.0) / 100.0);
                }
            }
            WM_RBUTTONUP => self.on_right(st, lp),
            WM_CHAR | WM_KEYDOWN if st.pads.typing(self.surf.hwnd) => {
                if crate::services::pad::key(st, self.surf.hwnd, m, wp) {
                    self.paint(st);
                }
                return (m == WM_CHAR).then_some(LRESULT(0)); // WM_CHAR follows the key
            }
            WM_CHAR if self.todo_field.focused => {
                match self.todo_field.on_char(wp.0 as u32) {
                    Key::Enter => {
                        st.todo.add(&self.todo_field.text);
                        self.todo_field.clear();
                    }
                    Key::Escape => {
                        self.todo_field.clear();
                        self.todo_field.focused = false;
                    }
                    Key::None => {}
                }
                self.paint(st);
            }
            WM_KEYDOWN if self.todo_field.focused => {
                self.todo_field.on_key(wp.0 as u32);
                self.paint(st);
                return None;
            }
            WM_CHAR if self.clip_field.focused => {
                let snippets = self.clip_tab == shelf::SNIPPETS;
                match self.clip_field.on_char(wp.0 as u32) {
                    Key::Enter if snippets => {
                        st.snippets.add(&self.clip_field.text);
                        self.clip_field.clear();
                    }
                    Key::Escape => {
                        self.clip_field.clear();
                        self.clip_field.focused = false;
                    }
                    _ => {}
                }
                self.refresh(st);
            }
            WM_KEYDOWN if self.clip_field.focused => {
                self.clip_field.on_key(wp.0 as u32);
                self.refresh(st);
                return None;
            }
            WM_CHAR if self.field.focused => {
                match self.field.on_char(wp.0 as u32) {
                    Key::Enter => {
                        let t = self.field.text.trim().to_string();
                        if !t.is_empty() {
                            st.reminders.add(&t);
                            st.schedule_reminders();
                        }
                        self.field.clear();
                    }
                    Key::Escape => self.field.focused = false,
                    Key::None => {}
                }
                self.paint(st);
            }
            WM_KEYDOWN if self.field.focused => {
                self.field.on_key(wp.0 as u32);
                self.paint(st);
                return None; // let WM_CHAR follow
            }
            WM_KILLFOCUS => {
                if st.pads.stop(self.surf.hwnd) || self.field.focused || self.clip_field.focused || self.todo_field.focused {
                    self.todo_field.focused = false;
                    self.field.focused = false;
                    self.clip_field.focused = false;
                    self.paint(st);
                }
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }

    fn tint_moving(&self, st: &State) -> bool {
        st.art.is_some() && self.tint.iter().zip(&st.art_sides).any(|(a, b)| (a.r - b.r).abs() + (a.g - b.g).abs() + (a.b - b.b).abs() > 0.004)
    }

    /// One frame, in step with the screen: move everything by the time that really passed.
    fn on_frame(&mut self, st: &mut State) {
        self.frames.arrived();
        if !self.animating && !self.viz_on {
            return;
        }
        let now = Instant::now();
        let dt = (now - self.last).as_secs_f32().min(0.05);
        self.last = now;
        if st.media.playing && self.mode == Mode::Music {
            self.phase += dt;
            // asking Windows for the level is the dearest part, and twelve times a second is enough
            if self.phase - self.heard > 0.08 {
                self.heard = self.phase;
                let p = st.audio.as_ref().map(|a| a.peak()).unwrap_or(0.0);
                #[cfg(debug_assertions)]
                let p = if st.media.app == "made up" { 0.6 + 0.4 * (self.phase * 5.0).sin() } else { p };
                // measured against the loudest of the last seconds, so quiet listening dances too
                self.loudest = p.max(self.loudest * 0.985).max(0.01);
                self.peak = (p / self.loudest).powf(1.4);
            }
            if pet::on(st) && self.pet.dance(self.phase, self.peak) {
                self.paint_pet(st);
            }
            let peak = self.peak;
            for (i, l) in self.levels.iter_mut().enumerate() {
                let f = [7.1, 9.7, 8.3, 11.3][i];
                let wave = 0.5 + 0.3 * (self.phase * f + i as f32 * 1.9).sin() + 0.2 * (self.phase * f * 1.71 + i as f32).sin();
                let to = peak * (0.3 + 0.7 * wave);
                let rate = if to > *l { 22.0 } else { 9.0 }; // up quickly, down softly
                *l += (to - *l) * (1.0 - (-dt * rate).exp());
            }
        }
        if self.animating {
            let mut moving = false;
            for s in [&mut self.w, &mut self.h, &mut self.r, &mut self.glow, &mut self.nav, &mut self.scroll_files, &mut self.scroll_clips] {
                moving |= s.step(dt);
            }
            moving |= self.fade.step(dt * 1.5);
            if self.glow.v < 0.02 && st.art.is_some() {
                self.tint = st.art_sides; // nothing to see yet: start in the right colour
            } else if self.tint_moving(st) {
                let k = 1.0 - (-dt * 4.0).exp();
                for (a, b) in self.tint.iter_mut().zip(st.art_sides) {
                    *a = a.mix(b, k);
                }
                moving = true;
            }
            self.animating = moving;
            if !moving {
                self.paint(st); // the final position
            }
        }
        if self.animating {
            self.paint(st);
        } else {
            self.paint_bars(st);
            self.timers(st);
        }
    }

    fn on_timer(&mut self, st: &mut State, id: usize) {
        let kill = |h: HWND, id: usize| unsafe {
            let _ = KillTimer(Some(h), id);
        };
        match id {
            T_TICK => {
                if self.open {
                    st.sys.sample();
                    if self.tab == Tab::Widgets {
                        self.feed(st);
                    }
                }
                if self.mode == Mode::Download {
                    st.downloads.measure();
                }
                if st.timer.finished() {
                    let rest = st.timer.rest;
                    crate::app::post(move |a| a.on_timer_done(rest));
                    self.refresh(st);
                }
                self.paint(st);
                self.timers(st);
            }
            T_POP => {
                if self.popup.is_some() && self.under_pointer(st) {
                    unsafe {
                        SetTimer(Some(self.surf.hwnd), T_POP, 1000, None); // still being read
                    }
                    return;
                }
                kill(self.surf.hwnd, T_POP);
                self.show_vol = false;
                self.end_popup(st);
            }
            T_CLOSE => {
                kill(self.surf.hwnd, T_CLOSE);
                if self.open && !st.pads.typing(self.surf.hwnd) && !self.field.focused && !self.clip_field.focused && !self.todo_field.focused && !self.dropping && !self.under_pointer(st) {
                    self.close(st);
                }
            }
            T_PET => {
                let next = if pet::on(st) { self.pet.next() } else { None };
                self.pet.running = next.is_some();
                unsafe {
                    match next {
                        Some(ms) => {
                            SetTimer(Some(self.surf.hwnd), T_PET, ms, None);
                        }
                        None => {
                            let _ = KillTimer(Some(self.surf.hwnd), T_PET);
                        }
                    }
                }
                self.paint_pet(st);
            }
            T_OPEN => {
                kill(self.surf.hwnd, T_OPEN);
                st.sys.sample();
                self.open_now(st);
            }
            _ => {}
        }
    }

    /// Where the top of the window is above the island: room for the glow, up to the screen's edge.
    fn pad(&self, st: &State) -> f32 {
        (Self::top(st) + dy() as f32 / self.surf.scale).min(G)
    }

    /// The window's width in pixels: always even, so its middle is the screen's middle.
    fn width_px(&self) -> i32 {
        (((self.w.v + 2.0 * G) * self.surf.scale / 2.0).ceil() * 2.0) as i32
    }

    /// The island shape and (when open) the nav pill, in surface DIPs.
    fn shape(&self, st: &State) -> (Rect, Rect) {
        let (w, h) = (self.w.v, self.h.v);
        let sw = self.width_px() as f32 / self.surf.scale;
        let top = self.pad(st);
        // exactly in the middle even at half pixels, so nothing wobbles while it grows
        let body = Rect::new((sw - w) / 2.0, top, w, h);
        let nw = TABS.len() as f32 * 44.0 + 8.0;
        let nav = Rect::new((sw - nw) / 2.0, top + h + NAV_GAP, nw, NAV_H);
        (body, nav)
    }

    fn inside(&self, st: &State, x: f32, y: f32) -> bool {
        let (body, nav) = self.shape(st);
        body.contains(x, y) || (self.open && self.nav.v > 0.5 && nav.contains(x, y))
    }

    /// Is the real pointer on the island right now?
    fn under_pointer(&self, st: &State) -> bool {
        let mut p = POINT::default();
        unsafe {
            if GetCursorPos(&mut p).is_err() {
                return false;
            }
        }
        let k = self.surf.scale;
        self.inside(st, (p.x - self.surf.px.left) as f32 / k, (p.y - self.surf.px.top) as f32 / k)
    }

    fn on_move(&mut self, st: &mut State, lp: LPARAM) {
        if !self.tracking {
            self.tracking = true;
            let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.surf.hwnd, dwHoverTime: 0 };
            unsafe {
                // tests send made-up pointer messages while the real pointer is elsewhere
                let mut p = POINT::default();
                let _ = GetCursorPos(&mut p);
                if dy() == 0 || WindowFromPoint(p) == self.surf.hwnd {
                    let _ = TrackMouseEvent(&mut tme);
                }
            }
        }
        let (x, y) = self.surf.dip(lp);
        self.mouse = (x, y);
        if let Some((path, px, py)) = &self.press {
            if (x - px).hypot(y - py) > 6.0 {
                let (path, hwnd) = (path.clone(), self.surf.hwnd);
                self.press = None;
                defer(st.msg, move || crate::services::shelf::drag_out(hwnd, &path));
            }
            return;
        }
        if let Some((hit, r)) = self.drag {
            self.drag_to(st, hit, r, x);
            return;
        }
        let inside = self.inside(st, x, y);
        unsafe {
            if inside {
                if pet::on(st) && self.pet.wake() {
                    self.mind_pet(st);
                }
                let _ = KillTimer(Some(self.surf.hwnd), T_CLOSE);
                // a button on the resting island: the card must not open over it
                let button = matches!(self.hits.at(x, y), Some((_, Hit::Record | Hit::CallMute)));
                if button {
                    let _ = KillTimer(Some(self.surf.hwnd), T_OPEN);
                }
                if !button && !self.open && !self.show_vol && self.popup.is_none() {
                    let delay = st.cfg.num("open_delay_ms").clamp(0.0, 2000.0) as u32;
                    SetTimer(Some(self.surf.hwnd), T_OPEN, delay.max(1), None);
                }
            } else {
                let _ = KillTimer(Some(self.surf.hwnd), T_OPEN);
                if self.open {
                    SetTimer(Some(self.surf.hwnd), T_CLOSE, 350, None);
                }
            }
        }
        let hov = if inside { self.hits.at(x, y).map(|h| h.1).filter(|h| *h != Hit::Body) } else { None };
        if hov != self.hover {
            self.hover = hov;
            self.paint(st);
        }
    }

    fn on_down(&mut self, st: &mut State, lp: LPARAM) {
        let (x, y) = self.surf.dip(lp);
        self.mouse = (x, y);
        if let Some((_, Hit::File(i))) = self.hits.at(x, y) {
            self.press = st.shelf.items.get(i).map(|f| (f.0.clone(), x, y));
        }
        if let Some((r, hit @ (Hit::Seek | Hit::Volume | Hit::Bright))) = self.hits.at(x, y) {
            self.drag = Some((hit, r));
            unsafe {
                SetCapture(self.surf.hwnd);
            }
            self.drag_to(st, hit, r, x);
        }
    }

    fn drag_to(&mut self, st: &mut State, hit: Hit, r: Rect, x: f32) {
        // the grab area is 4 wider than the bar on both sides
        let f = ((x - r.x - 4.0) / (r.w - 8.0)).clamp(0.0, 1.0);
        match hit {
            Hit::Volume => {
                if let Some(a) = &st.audio {
                    a.set_level(f);
                }
            }
            Hit::Bright => {
                st.set_brightness((f * 100.0).round() as u8);
                self.paint(st);
            }
            Hit::Seek => {
                self.seek_preview = Some(f);
                self.paint(st);
            }
            _ => {}
        }
    }

    fn on_up(&mut self, st: &mut State, lp: LPARAM) {
        let (x, y) = self.surf.dip(lp);
        self.press = None;
        if let Some((hit, _)) = self.drag.take() {
            unsafe {
                let _ = ReleaseCapture();
            }
            if hit == Hit::Seek {
                if let Some(f) = self.seek_preview.take() {
                    if st.media.duration > 0.0 {
                        let secs = f as f64 * st.media.duration;
                        let _ = st.cmd.send(Cmd::Seek(secs));
                        st.media.position = secs;
                        st.media.at = Some(Instant::now());
                    }
                }
                self.paint(st);
            }
            return;
        }
        if !self.inside(st, x, y) {
            return;
        }
        let Some((place, hit)) = self.hits.at(x, y) else { return };
        if let Some(p) = self.popup.clone() {
            let a = match hit {
                Hit::PopButton(i) => p.buttons.get(i).map(|b| b.1.clone()).unwrap_or(Act::Dismiss),
                _ => p.click,
            };
            return self.act(st, a);
        }
        if hit == Hit::Record {
            return crate::app::post(|a| a.toggle_recording());
        }
        if hit == Hit::CallMute {
            return crate::app::post(|a| a.toggle_call_mute());
        }
        if !self.open {
            self.open_now(st);
            return;
        }
        if hit != Hit::Field && self.field.focused {
            self.field.focused = false;
        }
        if hit != Hit::ClipField && self.clip_field.focused {
            self.clip_field.focused = false;
        }
        if hit != Hit::TodoField && self.todo_field.focused {
            self.todo_field.focused = false;
        }
        if !matches!(hit, Hit::Note | Hit::Calc) && st.pads.stop(self.surf.hwnd) {
            self.paint(st);
        }
        match hit {
            Hit::Tab(t) => {
                if t != self.tab {
                    self.scroll_files.jump(0.0);
                    self.scroll_clips.jump(0.0);
                }
                self.tab = t;
                if t == Tab::Controls {
                    st.read_quick(None);
                }
                self.refresh(st);
            }
            Hit::Prev => {
                let _ = st.cmd.send(Cmd::Prev);
            }
            Hit::Next => {
                let _ = st.cmd.send(Cmd::Next);
            }
            Hit::Toggle => {
                let _ = st.cmd.send(Cmd::Toggle);
                // show it right away; the media event confirms it
                st.media.position = st.media.now();
                st.media.at = Some(Instant::now());
                st.media.playing = !st.media.playing;
                self.refresh(st);
            }
            Hit::Mute => {
                if let Some(a) = &st.audio {
                    a.set_mute(!st.muted);
                }
            }
            Hit::Preset(m) => {
                st.timer.start(m, false);
                self.refresh(st);
            }
            Hit::StopTimer => {
                st.timer.stop();
                self.refresh(st);
            }
            Hit::Mirror => crate::util::open("microsoft.windows.camera:"),
            Hit::Field => {
                self.field.focused = true;
                self.take_keys();
                self.paint(st);
            }
            Hit::ClipField => {
                self.clip_field.focused = true;
                self.take_keys();
                self.paint(st);
            }
            Hit::ClipTab(t) => {
                self.clip_tab = t;
                self.clip_field.clear();
                self.scroll_clips.jump(0.0);
                self.refresh(st);
            }
            Hit::ShelfAdd => {
                self.close(st);
                defer(st.msg, || {
                    let p = crate::services::shelf::pick(false, true);
                    if !p.is_empty() {
                        with_app(|a| {
                            a.st.shelf.add(&p);
                            a.island.refresh(&mut a.st);
                        });
                    }
                });
            }
            Hit::ShelfClear => {
                st.shelf.clear();
                self.refresh(st);
            }
            Hit::File(i) => {
                if let Some(f) = st.shelf.items.get(i) {
                    crate::util::open(&f.0);
                    self.close(st);
                }
            }
            Hit::FileDrop(i) => {
                if let Some(f) = st.shelf.items.get(i).cloned() {
                    st.shelf.remove(&f.0);
                }
                self.refresh(st);
            }
            Hit::Clip(i) => {
                st.copy_clip(i);
                self.paint(st);
            }
            Hit::ClipPin(_) | Hit::ClipDrop(_) | Hit::ClipClear => {
                match hit {
                    Hit::ClipPin(i) => st.clips.pin(i),
                    Hit::ClipDrop(i) => st.clips.remove(i),
                    _ => st.clips.clear(),
                }
                st.save_clips_soon();
                self.refresh(st);
            }
            Hit::ClipStar(i) => {
                if let Some(t) = st.clips.items.get(i).map(|c| c.text.clone()) {
                    match st.snippets.items.iter().position(|s| s.0 == t.trim()) {
                        Some(n) => st.snippets.remove(n),
                        None => st.snippets.add(&t),
                    }
                }
                self.paint(st);
            }
            Hit::Snip(i) => {
                if let Some(t) = st.snippets.items.get(i).map(|s| s.0.clone()) {
                    st.copy_text(&t);
                }
                self.paint(st);
            }
            Hit::SnipDrop(i) => {
                st.snippets.remove(i);
                self.refresh(st);
            }
            Hit::TodoToggle(i) => {
                st.todo.toggle(i);
                self.paint(st);
            }
            Hit::TodoField => {
                self.todo_field.focused = true;
                self.take_keys();
                self.paint(st);
            }
            Hit::Note | Hit::Calc => {
                st.pads.start(self.surf.hwnd, if hit == Hit::Note { Pad::Note } else { Pad::Calc });
                if hit == Hit::Note {
                    st.pads.note.click(x - place.x, y - place.y);
                }
                self.paint(st);
            }
            Hit::Phone => crate::app::post(|a| a.toggle_phone()),
            Hit::Web(i) => {
                if let Some((_, url)) = crate::services::widgets::sites(st).into_iter().nth(i) {
                    let k = self.surf.scale;
                    let below = POINT { x: self.surf.px.left + (self.surf.px.right - self.surf.px.left) / 2, y: self.screen.rect.top + ((Self::top(st) + 60.0) * k) as i32 };
                    crate::services::widgets::open_site(&url, below, self.screen.scale);
                    self.close(st);
                }
            }
            Hit::WidgetAdd => {
                use crate::services::widgets as w;
                let have = w::chosen(st);
                let msg = st.msg;
                defer(msg, move || {
                    let items: Vec<(usize, &str, bool)> = w::ALL.iter().enumerate().filter(|(_, a)| !have.contains(&a.0)).map(|(i, a)| (i + 1, a.1, false)).collect();
                    let n = crate::tray::menu(msg, &items);
                    if n > 0 {
                        with_app(|a| {
                            w::add(&mut a.st, w::ALL[n - 1].0);
                            a.island.refresh(&mut a.st);
                        });
                    }
                });
            }
            Hit::Record => crate::app::post(|a| a.toggle_recording()),
            Hit::Switch(s) => self.flip(st, s),
            Hit::Shot(all) => defer(st.msg, move || {
                with_app(|a| a.take_shot(all));
            }),
            Hit::Snipping => {
                self.close(st);
                crate::util::open("ms-screenclip:");
            }
            Hit::Slot(i) => match controls::slots(st).get(i).cloned().flatten() {
                Some(p) => {
                    crate::util::open(&p);
                    self.close(st);
                }
                None => {
                    self.close(st);
                    defer(st.msg, move || pick_slot(i, false));
                }
            },
            Hit::DropReminder(i) => {
                if let Some(r) = st.reminders.items.get(i).cloned() {
                    st.reminders.remove(&r);
                    st.schedule_reminders();
                }
                self.paint(st);
            }
            Hit::Gear => {
                let page = if self.tab == Tab::Widgets { Some("Widgets") } else { None };
                self.close(st);
                crate::app::post(move |a| a.open_settings(page));
            }
            _ => {}
        }
    }

    /// Typing needs the keyboard, which the island otherwise never takes.
    fn take_keys(&self) {
        unsafe {
            let _ = SetForegroundWindow(self.surf.hwnd);
            let _ = SetFocus(Some(self.surf.hwnd));
        }
    }

    fn flip(&mut self, st: &mut State, s: Switch) {
        // show it right away, then apply it and read back what really happened
        let turn = |v: &mut Option<bool>| {
            let on = !v.unwrap_or(false);
            *v = Some(on);
            on
        };
        match s {
            Switch::Wifi => {
                let on = turn(&mut st.quick.wifi);
                st.quick.wifi_name.clear();
                st.read_quick(Some(Box::new(move || quick::set_radio(RadioKind::WiFi, on))));
            }
            Switch::Bluetooth => {
                let on = turn(&mut st.quick.bluetooth);
                st.read_quick(Some(Box::new(move || quick::set_radio(RadioKind::Bluetooth, on))));
            }
            Switch::Night => {
                let on = turn(&mut st.quick.night);
                st.read_quick(Some(Box::new(move || quick::set_night_light(on))));
            }
            Switch::Mic => {
                let on = turn(&mut st.quick.mic_muted);
                st.read_quick(Some(Box::new(move || quick::set_mic_muted(on))));
            }
            Switch::Mute => {
                if let Some(a) = &st.audio {
                    a.set_mute(!st.muted);
                }
            }
            Switch::Dnd => st.toggle_dnd(),
        }
        self.paint(st);
    }

    fn on_right(&mut self, st: &mut State, lp: LPARAM) {
        let (x, y) = self.surf.dip(lp);
        let msg = st.msg;
        match self.hits.at(x, y).map(|h| h.1) {
            Some(Hit::File(i)) => {
                let Some(path) = st.shelf.items.get(i).map(|f| f.0.clone()) else { return };
                defer(msg, move || {
                    match crate::tray::menu(msg, &[(1, "Open", false), (2, "Show in folder", false), (3, "Copy path", false), (0, "", false), (4, "Remove from shelf", false)]) {
                        1 => crate::util::open(&path),
                        2 => crate::services::shelf::show_in_folder(&path),
                        3 => {
                            with_app(|a| a.st.copy_text(&path));
                        }
                        4 => {
                            with_app(|a| {
                                a.st.shelf.remove(&path);
                                a.island.refresh(&mut a.st);
                            });
                        }
                        _ => {}
                    }
                });
            }
            Some(h @ (Hit::Widget(_) | Hit::TodoToggle(_) | Hit::TodoField | Hit::Note | Hit::Calc | Hit::Phone | Hit::Web(_))) => {
                use crate::services::widgets as w;
                let shown = w::chosen(st);
                let key = match h {
                    Hit::Widget(i) => shown.get(i).copied(),
                    Hit::Note => Some("note"),
                    Hit::Calc => Some("calc"),
                    Hit::Phone => Some("phone"),
                    Hit::Web(_) => Some("web"),
                    _ => Some("todo"),
                };
                let Some(key) = key else { return };
                let first = shown.first() == Some(&key);
                let out = w::on_desktop(st).contains(&key);
                defer(msg, move || {
                    let mut items = Vec::new();
                    if !first {
                        items.push((1, "Move earlier", false));
                    }
                    if key == "todo" {
                        items.push((2, "Clear finished", false));
                    }
                    items.push((4, "On the desktop", out));
                    if w::has_settings(key) {
                        items.push((5, "Settings…", false));
                    }
                    items.push((3, "Remove", false));
                    let n = crate::tray::menu(msg, &items);
                    with_app(|a| {
                        match n {
                            1 => w::earlier(&mut a.st, key),
                            2 => a.st.todo.clear_done(),
                            3 => w::remove(&mut a.st, key),
                            4 => w::pin(&mut a.st, key, !out),
                            5 => return a.open_settings(Some(w::page(key))),
                            _ => return,
                        }
                        a.island.refresh(&mut a.st);
                        a.desk.sync(&mut a.st);
                    });
                });
            }
            Some(Hit::Slot(i)) => {
                let filled = controls::slots(st)[i].is_some();
                defer(msg, move || {
                    let mut items = vec![(1, "Choose app or file…", false), (2, "Choose folder…", false)];
                    if filled {
                        items.push((3, "Clear slot", false));
                    }
                    match crate::tray::menu(msg, &items) {
                        1 => pick_slot(i, false),
                        2 => pick_slot(i, true),
                        3 => set_slot(i, None),
                        _ => {}
                    }
                });
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------ painting

    /// Only the few pixels under the music bars: cheap enough to do all the time.
    fn paint_bars(&mut self, st: &State) {
        if self.hidden || self.mode != Mode::Music {
            return;
        }
        let (b, _) = self.shape(st);
        let (mut bars, col) = tabs::bars(st, &self.levels, b.w, b.h);
        for r in &mut bars {
            r.x += b.x;
            r.y += b.y;
        }
        self.surf.pills(Rect::new(b.right() - 38.0, b.y + b.h / 2.0 - 9.5, 26.0, 19.0), &bars, col);
    }

    /// What a frame needs, next to the surface it goes to.
    fn with_look(&mut self, f: impl FnOnce(&mut Surface, &Look)) {
        let look = Look { mode: self.mode, tab: self.tab, hover: self.hover, levels: self.levels, seek: self.seek_preview, fade: self.fade.v, glow: self.glow.v, tint: self.tint, nav: self.nav.v, r: self.r.v, field: &self.field, clip_field: &self.clip_field, todo_field: &self.todo_field, clip_tab: self.clip_tab, scroll: (self.scroll_files.v, self.scroll_clips.v), dropping: self.dropping, popup: self.popup.as_ref(), pet: &self.pet };
        f(&mut self.surf, &look);
    }

    #[cfg(debug_assertions)]
    pub fn dump(&mut self, name: &str) {
        self.surf.dump(name);
    }

    pub fn paint(&mut self, st: &State) {
        if self.hidden {
            return;
        }
        if self.away && !self.popup.as_ref().is_some_and(|p| p.urgent) {
            if self.surf.visible() {
                self.surf.show(false);
            }
            return;
        }
        let (body, nav) = self.shape(st);
        let pw = self.width_px();
        let sw = (pw as f32 - 0.05) / self.surf.scale;
        let sh = (body.bottom() + G).max(if self.nav.v > 0.01 { nav.bottom() + 4.0 } else { 0.0 });
        // the island keeps its distance to the side it's on while it grows
        let (side, bw) = ((12.0 * self.surf.scale).round() as i32, (body.w * self.surf.scale) as i32);
        let x = match st.cfg.str("position") {
            "left" => self.screen.rect.left + side - (pw - bw) / 2,
            "right" => self.screen.rect.right - side - (pw + bw) / 2,
            _ => self.screen.center_x() - pw / 2,
        };
        let y = self.screen.rect.top + dy() + ((Self::top(st) - self.pad(st)) * self.surf.scale).round() as i32;
        let mut hits = std::mem::take(&mut self.hits);
        hits.clear();
        self.with_look(|surf, look| surf.paint(x, y, sw, sh, |c| draw(c, st, look, body, nav, &mut hits)));
        self.hits = hits;
    }
}

/// What one frame needs from the island (copied, so painting doesn't borrow it).
struct Look<'a> {
    mode: Mode,
    tab: Tab,
    hover: Option<Hit>,
    levels: [f32; 4],
    seek: Option<f32>,
    fade: f32,
    glow: f32,
    tint: [Color; 2],
    nav: f32,
    r: f32,
    field: &'a TextField,
    clip_field: &'a TextField,
    todo_field: &'a TextField,
    clip_tab: u8,
    scroll: (f32, f32),
    dropping: bool,
    popup: Option<&'a Popup>,
    pet: &'a pet::Pet,
}

/// The empty island and the light around it.
pub fn base(c: &mut Canvas, st: &State, body: Rect, rad: f32, glow: f32, tint: [Color; 2]) {
    let (bg, _, _, _) = crate::config::surface(st.cfg.str("surface"));
    let bg = Color { r: bg[0] as f32 / 255.0, g: bg[1] as f32 / 255.0, b: bg[2] as f32 / 255.0, a: bg[3] as f32 / 255.0 };
    // hanging: the same shape, with its upper corners above the screen's edge
    let hang = if Island::hangs(st) { rad } else { 0.0 };
    let body = Rect::new(body.x, body.y - hang, body.w, body.h + hang);
    if hang > 0.0 {
        c.clip(body.x - G, body.y + hang, body.w + 2.0 * G, body.h + G);
    }
    c.glow(body, rad, G, [Color::BLACK; 2], 0.3 * (1.0 - glow));
    c.glow(body, rad, G, tint, 0.4 * glow);
    c.fill(body.x, body.y, body.w, body.h, rad, bg);
    if glow > 0.01 {
        // the lit edge
        c.stroke(body.x - 0.5, body.y - 0.5, body.w + 1.0, body.h + 1.0, rad + 0.5, 1.0, tint[0].mix(tint[1], 0.5).alpha(0.16 * glow));
    }
    if hang > 0.0 {
        c.pop_clip();
    }
}

fn draw(c: &mut Canvas, st: &State, me: &Look, body: Rect, nav: Rect, hits: &mut Hits<Hit>) {
        let rad = me.r.max(4.0);
        base(c, st, body, rad, me.glow, me.tint);
        hits.add(body, Hit::Body);

        let hang = if Island::hangs(st) { rad } else { 0.0 };
        c.layer(body.x, body.y - hang, body.w, body.h + hang, rad, me.fade.clamp(0.0, 1.0));
        c.translate(body.x, body.y);
        let ctx = tabs::Ctx { st, hover: me.hover, seek: me.seek, levels: me.levels, field: me.field, clip_field: me.clip_field, todo_field: me.todo_field, clip_tab: me.clip_tab, scroll: me.scroll, dropping: me.dropping };
        let mut local = Hits::default();
        match me.mode {
            Mode::Idle => {}
            Mode::Music => tabs::pill_music(c, &ctx, body.w, body.h),
            Mode::Timer => tabs::pill_timer(c, &ctx, body.w, body.h),
            Mode::Volume => tabs::pill_volume(c, &ctx, body.w, body.h),
            Mode::Recording => popup::recording(c, &ctx, body.w, body.h, &mut local),
            Mode::Call => popup::call(c, &ctx, body.w, body.h, &mut local),
            Mode::Download => popup::download(c, &ctx, body.w, body.h),
            Mode::Quiet => popup::quiet(c, &ctx, body.w, body.h),
            Mode::Popup => {
                if let Some(p) = me.popup {
                    popup::draw(c, &ctx, p, body.w, body.h, &mut local)
                }
            }
            Mode::Open => draw_open(c, me, &ctx, body.w, &mut local),
        }
        c.translate(-body.x, -body.y);
        c.pop_layer();
        for (r, h) in local.drain() {
            hits.add(Rect::new(r.x + body.x, r.y + body.y, r.w, r.h), h);
        }

        if pet::on(st) {
            me.pet.draw(c, st, Rect::new(body.x - pet::W - 3.0, body.bottom() - pet::H, pet::W, pet::H));
        }

        // microphone and camera in use: small dots beside the island
        if me.mode != Mode::Open {
            let mut dx = body.right() + 9.0;
            for (on, col) in [(!st.mic.is_empty() && me.mode != Mode::Call, popup::AMBER), (!st.cam.is_empty(), popup::GREEN)] {
                if on {
                    c.circle(dx, body.y + body.h / 2.0, 3.5, Color::hex(col));
                    dx += 11.0;
                }
            }
        }

        if me.nav > 0.01 {
            let a = me.nav.clamp(0.0, 1.0);
            let ny = nav.y - (1.0 - a) * 12.0;
            c.fill(nav.x, ny, nav.w, nav.h, nav.h / 2.0, Color::rgb(0.235, 0.235, 0.26).alpha(0.94 * a));
            for (i, (t, label, icon)) in TABS.iter().enumerate() {
                let bx = nav.x + 4.0 + i as f32 * 44.0;
                let r = Rect::new(bx, ny + 4.0, 40.0, 32.0);
                let on = *t == me.tab;
                let hov = me.hover == Some(Hit::Tab(*t));
                if on || hov {
                    c.fill(r.x, r.y, r.w, r.h, 16.0, if on { Color::BLACK.alpha(a) } else { Color::WHITE.alpha(0.08 * a) });
                }
                c.icon(icon, r.x + 12.0, r.y + 8.0, 16.0, Color::WHITE.alpha(a * if on { 1.0 } else { 0.75 }));
                let _ = label;
                hits.add(r, Hit::Tab(*t));
            }
        }
    }

fn draw_open(c: &mut Canvas, me: &Look, ctx: &tabs::Ctx, w: f32, hits: &mut Hits<Hit>) {
        let st = ctx.st;
        let (_, fg, sub, _) = crate::config::surface(st.cfg.str("surface"));
        let (fg, sub) = (Color::hex(fg), Color::hex(sub));
        // header: tabs, status, settings
        let mut x = 20.0;
        for (t, label, _) in TABS {
            let tw = c.measure(label, 13.0, 600) + 26.0;
            let r = Rect::new(x, 14.0, tw, 30.0);
            let on = t == me.tab;
            if on {
                c.fill(r.x, r.y, r.w, r.h, 15.0, fg.alpha(0.1));
            } else if ctx.hover == Some(Hit::Tab(t)) {
                c.fill(r.x, r.y, r.w, r.h, 15.0, fg.alpha(0.05));
            }
            c.text(label, r.x, r.y, r.w, r.h, 13.0, 600, Align::Center, if on { fg } else { sub });
            hits.add(r, Hit::Tab(t));
            x += tw + 4.0;
        }
        let g = Rect::new(w - 52.0, 13.0, 32.0, 32.0);
        if ctx.hover == Some(Hit::Gear) {
            c.circle(g.x + 16.0, g.y + 16.0, 16.0, fg.alpha(0.08));
        }
        c.icon(icons::GEAR, g.x + 7.0, g.y + 7.0, 18.0, sub);
        hits.add(g, Hit::Gear);
        let mut rx = g.x - 8.0;
        if st.dnd() {
            let label = match st.dnd_until() {
                Some(t) => format!("Do not disturb · until {t}"),
                None => "Do not disturb".into(),
            };
            let tw = c.measure(&label, 11.0, 600) + 1.0;
            c.text(&label, rx - tw, 14.0, tw, 30.0, 11.0, 600, Align::Right, Color::hex(0xb9a6ff));
            rx -= tw + 12.0;
        }
        if let Some(wt) = st.weather.as_ref().filter(|w| w.error.is_empty()) {
            let label = format!("{}° {}", wt.temp, wt.place);
            let tw = c.measure(&label, 12.0, 500);
            c.text(&label, rx - tw, 14.0, tw, 30.0, 12.0, 500, Align::Right, sub);
        }

        let area = Rect::new(20.0, 56.0, w - 40.0, AREA_H);
        match me.tab {
            Tab::Home => tabs::home(c, ctx, area, hits),
            Tab::Music => tabs::music(c, ctx, area, hits),
            Tab::Shelf => shelf::draw(c, ctx, area, hits),
            Tab::Controls => controls::draw(c, ctx, area, hits),
            Tab::Widgets => widgets::draw(c, ctx, area, hits),
        }
    }

fn set_slot(i: usize, path: Option<String>) {
    with_app(|a| {
        let mut s = controls::slots(&a.st);
        s[i] = path;
        a.st.cfg.set("launcher_slots", serde_json::json!(s));
        a.island.refresh(&mut a.st);
    });
}

fn pick_slot(i: usize, folder: bool) {
    if let Some(p) = crate::services::shelf::pick(folder, false).into_iter().next() {
        set_slot(i, Some(p));
    }
}
