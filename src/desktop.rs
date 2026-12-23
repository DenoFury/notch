//! Widgets and the big day clock on the desktop. Their windows sit directly above Windows' desktop: under
//! every app, over the icons. They are put back there when the active window changes (Win+D raises the
//! desktop), and nothing is measured or fetched for a widget that is covered.
use crate::app::{defer, with_app, State};
use crate::island::tabs::Ctx;
use crate::island::{widgets::tile, Hit};
use crate::screens::{self, Screen};
use crate::services::pad::Pad;
use crate::services::widgets as w;
use crate::ui::{Align, Color, Hits, Rect, Surface, TextField};
use serde_json::json;
use windows::Win32::Foundation::*;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

// timers on the hidden main window
pub const T_FIRST: usize = 40;
const T_TICK: usize = 40;
const T_PIN: usize = 41;
const T_SETTLED: usize = 42;
const T_SCREENS: usize = 43;
pub const T_LAST: usize = 43;

const W: f32 = 264.0; // of an ordinary widget
const H: f32 = 104.0;
/// The island's tiles, a little larger: they are read from further away.
const ZOOM: f32 = 1.12;
const GAP: f32 = 12.0;
const CLOCK: &str = "dayclock"; // the name 2.5 saves its place under

struct Tile {
    key: &'static str,
    surf: Surface,
    hits: Hits<Hit>,
    hover: Option<Hit>,
    over: bool,
    placed: bool,
}

struct Drag {
    key: &'static str,
    /// The pointer and the window when the button went down.
    from: POINT,
    win: POINT,
    moved: bool,
}

pub struct Desk {
    msg: HWND,
    tiles: Vec<Tile>,
    drag: Option<Drag>,
    field: TextField,
    /// The note or the calculator is being typed in.
    pad: bool,
    hook: HWINEVENTHOOK,
    minute: u32,
    /// What the tiles were last painted from: settings, to-do, fetched data, cover.
    stamp: (u32, u32, u32, u64),
}

unsafe extern "system" fn switched(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    crate::app::post(|a| a.desk.on_switch());
}

fn width(key: &str) -> f32 {
    let n = w::span(key) as f32;
    W * n + (n - 1.0) * GAP / ZOOM
}

fn point(px: &RECT, lp: LPARAM) -> POINT {
    POINT { x: px.left + (lp.0 & 0xffff) as i16 as i32, y: px.top + ((lp.0 >> 16) & 0xffff) as i16 as i32 }
}

impl Desk {
    pub fn new(msg: HWND) -> Desk {
        Desk { msg, tiles: Vec::new(), drag: None, field: TextField::default(), pad: false, hook: HWINEVENTHOOK::default(), minute: u32::MAX, stamp: (u32::MAX, 0, 0, 0) }
    }

    fn typing(&self) -> bool {
        self.field.focused || self.pad
    }

    fn timer(&self, id: usize, ms: u32) {
        unsafe {
            SetTimer(Some(self.msg), id, ms, None);
        }
    }

    fn stamp(st: &State) -> (u32, u32, u32, u64) {
        (st.cfg.rev, st.todo.rev, st.widgets.rev, if st.cfg.str("accent") == "album" { st.art_id } else { 0 })
    }

    /// Called after messages that may have changed something: cheap when nothing did.
    pub fn sync(&mut self, st: &mut State) {
        let now = Self::stamp(st);
        if now == self.stamp || self.drag.as_ref().is_some_and(|d| d.moved) {
            return;
        }
        let settings = now.0 != self.stamp.0;
        self.stamp = now;
        if settings {
            self.apply(st);
        }
        self.paint(st);
    }

    /// Open and close windows to match the settings.
    fn apply(&mut self, st: &mut State) {
        let mut want = w::on_desktop(st);
        if st.cfg.bool("day_clock") {
            want.push(CLOCK);
        }
        self.tiles.retain(|t| want.contains(&t.key));
        let mut new = false;
        for key in want {
            if self.tiles.iter().any(|t| t.key == key) {
                continue;
            }
            let Ok(surf) = Surface::new(false, WINDOW_EX_STYLE(0)) else { continue };
            self.tiles.push(Tile { key, surf, hits: Hits::default(), hover: None, over: false, placed: false });
            new = true;
        }
        if new {
            self.place(st);
            self.paint(st);
            self.pin();
            self.minute = u32::MAX;
            self.tick(st);
        }
        unsafe {
            if self.tiles.is_empty() != self.hook.is_invalid() {
                if self.tiles.is_empty() {
                    let _ = UnhookWinEvent(std::mem::take(&mut self.hook));
                    for t in T_FIRST..=T_LAST {
                        let _ = KillTimer(Some(self.msg), t);
                    }
                } else {
                    self.hook = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(switched), 0, 0, WINEVENT_OUTOFCONTEXT);
                }
            }
        }
    }

    // ------------------------------------------------------------ places

    /// Give every window that has none a place: the saved one, or the first free one.
    fn place(&mut self, st: &mut State) {
        let all = screens::all();
        // the saved places first, so the others can keep clear of them
        let mut order: Vec<usize> = (0..self.tiles.len()).filter(|i| !self.tiles[*i].placed).collect();
        order.sort_by_key(|i| st.cfg.get("desktop_positions").get(self.tiles[*i].key).is_none());
        for i in order {
            let key = self.tiles[i].key;
            let saved = st.cfg.get("desktop_positions").get(key).and_then(|p| Some((p.get(0)?.as_f64()?, p.get(1)?.as_f64()?)));
            let (at, s) = saved.and_then(|p| to_px(p, &all)).unwrap_or_else(|| {
                let s = screens::primary();
                let (ww, wh) = (s.work.right - s.work.left, s.work.bottom - s.work.top);
                let at = if key == CLOCK {
                    POINT { x: s.work.left + ww * 5 / 100, y: s.work.top + wh * 18 / 100 }
                } else {
                    let taken: Vec<RECT> = self.tiles.iter().filter(|t| t.placed).map(|t| t.surf.px).collect();
                    free(&s, &taken, width(key))
                };
                (at, s)
            });
            let t = &mut self.tiles[i];
            t.fit(&s);
            let (tw, th) = ((width(key) * t.surf.scale) as i32, (H * t.surf.scale) as i32);
            // all of it on the screen, also when that got smaller
            let at = POINT { x: at.x.min(s.rect.right - tw).max(s.rect.left), y: at.y.min(s.rect.bottom - th).max(s.rect.top) };
            t.surf.px = RECT { left: at.x, top: at.y, right: at.x + tw, bottom: at.y + th };
            t.placed = true;
            if saved.is_none() {
                self.save(st, key, at, &s); // or the others would move up when one is removed
            }
        }
    }

    pub fn screens_changed(&self) {
        if !self.tiles.is_empty() {
            self.timer(T_SCREENS, 900); // let Windows settle first
        }
    }

    /// Directly above the desktop, whatever happened to the order.
    pub fn pin(&self) {
        unsafe {
            let Ok(desk) = FindWindowW(windows_core::w!("Progman"), None) else { return };
            let mut ours: Vec<HWND> = self.tiles.iter().map(|t| t.surf.hwnd).collect();
            // those already in the block right above it can stay
            let mut above = GetWindow(desk, GW_HWNDPREV);
            while let Ok(h) = above {
                let Some(i) = ours.iter().position(|o| *o == h) else { break };
                ours.remove(i);
                above = GetWindow(h, GW_HWNDPREV);
            }
            for h in ours {
                if let Ok(p) = GetWindow(desk, GW_HWNDPREV) {
                    let _ = SetWindowPos(h, Some(p), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }
            }
        }
    }

    /// Another window became active. The shell keeps reordering for a moment, so look again after it.
    fn on_switch(&self) {
        if !self.tiles.is_empty() && !self.typing() {
            self.pin();
            self.timer(T_PIN, 200);
            self.timer(T_SETTLED, 800);
        }
    }

    // ------------------------------------------------------------ time

    pub fn on_timer(&mut self, st: &mut State, id: usize) {
        unsafe {
            let _ = KillTimer(Some(self.msg), id);
        }
        match id {
            T_TICK => self.tick(st),
            T_PIN if !self.typing() => self.pin(),
            T_SETTLED if !self.typing() => {
                self.pin();
                self.tick(st); // something may have been uncovered
            }
            T_SCREENS => {
                self.tiles.iter_mut().for_each(|t| t.placed = false);
                self.place(st);
                self.paint(st);
                self.pin();
            }
            _ => {}
        }
    }

    /// Every minute; every two seconds while the System widget can be seen.
    pub fn tick(&mut self, st: &mut State) {
        if self.tiles.is_empty() {
            return;
        }
        let t = crate::util::now_local();
        let minute = (t.day as u32 * 24 + t.hour as u32) * 60 + t.minute as u32;
        let seen: Vec<&'static str> = self.tiles.iter().filter(|t| t.visible()).map(|t| t.key).collect();
        let system = self.tiles.iter().any(|t| t.key == "system");
        // once at the start too, so it doesn't say 0% when it is first uncovered
        if seen.contains(&"system") || (system && self.minute == u32::MAX) {
            st.sys.sample();
            st.sys.sample_more();
        }
        if minute != self.minute {
            self.minute = minute;
            self.paint(st);
        } else if seen.contains(&"system") {
            self.paint_one(st, "system");
        }
        w::feed(st, &seen);
        let left = (60 - t.second.min(59) as u32) * 1000 + 40;
        self.timer(T_TICK, if system { left.min(2000) } else { left });
    }

    // ------------------------------------------------------------ mouse and keys

    pub fn owns(&self, h: HWND) -> bool {
        self.tiles.iter().any(|t| t.surf.hwnd == h)
    }

    pub fn handle(&mut self, st: &mut State, h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        let i = self.tiles.iter().position(|t| t.surf.hwnd == h)?;
        let key = self.tiles[i].key;
        match m {
            WM_MOUSEMOVE => {
                if self.drag.is_some() {
                    self.drag_to(i, point(&self.tiles[i].surf.px, lp), st.cfg.bool("desktop_locked"));
                    return Some(LRESULT(0));
                }
                let t = &mut self.tiles[i];
                let (x, y) = t.surf.dip(lp);
                let hover = t.hits.at(x, y).map(|h| h.1);
                if hover != t.hover || !t.over {
                    if !t.over {
                        let mut e = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                        unsafe {
                            let _ = TrackMouseEvent(&mut e);
                        }
                    }
                    let repaint = hover != t.hover || key == CLOCK;
                    (t.hover, t.over) = (hover, true);
                    if repaint {
                        self.paint_one(st, key);
                    }
                }
            }
            0x02A3 => {
                // WM_MOUSELEAVE
                let t = &mut self.tiles[i];
                let repaint = t.hover.is_some() || key == CLOCK;
                (t.hover, t.over) = (None, false);
                if repaint {
                    self.paint_one(st, key);
                }
            }
            WM_LBUTTONDOWN => {
                let px = self.tiles[i].surf.px;
                self.drag = Some(Drag { key, from: point(&px, lp), win: POINT { x: px.left, y: px.top }, moved: false });
                unsafe {
                    SetCapture(h);
                }
            }
            WM_LBUTTONUP => {
                let moved = self.drop(st);
                unsafe {
                    let _ = ReleaseCapture();
                }
                if !moved {
                    let (x, y) = self.tiles[i].surf.dip(lp);
                    let hit = self.tiles[i].hits.at(x, y);
                    self.click(st, i, hit, (x, y));
                }
            }
            WM_CAPTURECHANGED => {
                self.drop(st);
            }
            WM_RBUTTONUP => self.menu(st, key),
            WM_CHAR | WM_KEYDOWN if st.pads.typing(h) => {
                if crate::services::pad::key(st, h, m, wp) {
                    if !st.pads.typing(h) {
                        self.pad = false;
                        self.pin();
                    }
                    self.paint_one(st, key);
                }
                return (m == WM_CHAR).then_some(LRESULT(0));
            }
            WM_MOUSEWHEEL if key == "note" => {
                st.pads.note.wheel(((wp.0 >> 16) & 0xffff) as i16 as f32 / 120.0);
                self.paint_one(st, key);
            }
            WM_KILLFOCUS if self.pad => {
                self.pad = false;
                st.pads.stop(h);
                self.pin();
                self.paint_one(st, key);
            }
            WM_CHAR if self.field.focused => {
                match self.field.on_char(wp.0 as u32) {
                    crate::ui::input::Key::Enter => {
                        st.todo.add(&self.field.text);
                        self.field.clear();
                    }
                    crate::ui::input::Key::Escape => {
                        self.field.clear();
                        self.field.focused = false;
                        self.pin();
                    }
                    _ => {}
                }
                self.paint_one(st, key);
            }
            WM_KEYDOWN if self.field.focused => {
                self.field.on_key(wp.0 as u32);
                self.paint_one(st, key);
                return None; // let WM_CHAR follow
            }
            WM_KILLFOCUS if self.field.focused => {
                self.field.focused = false;
                self.pin();
                self.paint_one(st, key);
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }

    fn click(&mut self, st: &mut State, i: usize, hit: Option<(Rect, Hit)>, (x, y): (f32, f32)) {
        let h = self.tiles[i].surf.hwnd;
        match hit.map(|h| h.1) {
            Some(n @ (Hit::Note | Hit::Calc)) => {
                self.pad = true;
                st.pads.start(h, if n == Hit::Note { Pad::Note } else { Pad::Calc });
                if let (Hit::Note, Some((r, _))) = (n, hit) {
                    st.pads.note.click(x - r.x, y - r.y);
                }
                self.paint_one(st, self.tiles[i].key);
            }
            Some(Hit::Phone) => crate::app::post(|a| a.toggle_phone()),
            Some(Hit::Web(n)) => {
                if let Some((_, url)) = w::sites(st).into_iter().nth(n) {
                    let r = self.tiles[i].surf.px;
                    let s = screens::at(POINT { x: r.left, y: r.top });
                    w::open_site(&url, POINT { x: s.center_x(), y: s.work.top + (60.0 * s.scale) as i32 }, s.scale);
                }
            }
            Some(Hit::TodoToggle(n)) => st.todo.toggle(n), // `sync` repaints
            Some(Hit::TodoField) => {
                self.field.focused = true;
                unsafe {
                    let _ = SetForegroundWindow(h);
                    let _ = SetFocus(Some(h));
                }
                self.paint_one(st, "todo");
            }
            _ => {}
        }
    }

    fn drag_to(&mut self, i: usize, p: POINT, locked: bool) {
        let Some(d) = &mut self.drag else { return };
        let (dx, dy) = (p.x - d.from.x, p.y - d.from.y);
        if !d.moved && (locked || dx.abs().max(dy.abs()) < 5) {
            return;
        }
        d.moved = true;
        let (win, key) = (d.win, d.key);
        let px = self.tiles[i].surf.px;
        let r = RECT { left: win.x + dx, top: win.y + dy, right: win.x + dx + px.right - px.left, bottom: win.y + dy + px.bottom - px.top };
        let others: Vec<RECT> = self.tiles.iter().filter(|t| t.key != key).map(|t| t.surf.px).collect();
        let s = screens::at(p);
        let at = snap(r, &others, s.work, s.scale);
        self.tiles[i].surf.move_to(at.x, at.y);
    }

    /// The button went up, or the drag was interrupted: keep the place. Returns whether it had moved.
    fn drop(&mut self, st: &mut State) -> bool {
        let Some(d) = self.drag.take().filter(|d| d.moved) else { return false };
        let Some(t) = self.tiles.iter_mut().find(|t| t.key == d.key) else { return true };
        let s = screens::at(POINT { x: t.surf.px.left + 20, y: t.surf.px.top + 20 });
        t.fit(&s); // the other screen may have another scale
        let at = POINT { x: t.surf.px.left, y: t.surf.px.top };
        self.save(st, d.key, at, &s); // `sync` repaints
        true
    }

    fn save(&self, st: &mut State, key: &str, at: POINT, s: &Screen) {
        let (x, y) = from_px(at, s);
        let mut all = st.cfg.get("desktop_positions").clone();
        if !all.is_object() {
            all = json!({});
        }
        all[key] = json!([x, y]);
        st.cfg.set("desktop_positions", all);
    }

    fn menu(&mut self, st: &State, key: &'static str) {
        let (msg, locked) = (self.msg, st.cfg.bool("desktop_locked"));
        let size = st.cfg.num("day_clock_size") as i64;
        defer(msg, move || {
            let mut items = vec![(1, "Lock everything in place", locked), (0, "", false)];
            if key == CLOCK {
                items.extend([(11, "Small", size <= 80), (12, "Medium", (81..=120).contains(&size)), (13, "Large", size > 120), (0, "", false), (3, "Hide the day clock", false)]);
            } else {
                if key == "todo" {
                    items.push((2, "Clear finished", false));
                }
                if w::has_settings(key) {
                    items.push((4, "Settings…", false));
                }
                items.push((3, "Remove from the desktop", false));
            }
            let n = crate::tray::menu(msg, &items);
            with_app(|a| {
                match n {
                    1 => {
                        a.st.cfg.set("desktop_locked", (!locked).into());
                    }
                    2 => a.st.todo.clear_done(),
                    4 => return a.open_settings(Some(w::page(key))),
                    3 if key == CLOCK => {
                        a.st.cfg.set("day_clock", false.into());
                    }
                    3 => w::pin(&mut a.st, key, false),
                    11..=13 => {
                        a.st.cfg.set("day_clock_size", [64, 96, 144][n - 11].into());
                    }
                    _ => return,
                }
                a.desk.sync(&mut a.st);
            });
        });
    }

    // ------------------------------------------------------------ painting

    fn paint(&mut self, st: &State) {
        for t in &mut self.tiles {
            t.paint(st, &self.field);
        }
    }

    /// Debug builds: write every window's pixels to the test folder, to look at without the rest of the screen.
    #[cfg(debug_assertions)]
    pub fn dump(&mut self) {
        for t in &mut self.tiles {
            let r = t.surf.px;
            let (w, h) = (r.right - r.left, r.bottom - r.top);
            let px = t.surf.raw().and_then(|p| p.take(0, 0, w, h));
            if let (Some(p), Some(f)) = (px, crate::config::test_path(&format!("{}.{}.{}.{w}.{h}.raw", t.key, r.left, r.top))) {
                let _ = std::fs::write(f, &p.px);
            }
        }
    }

    fn paint_one(&mut self, st: &State, key: &str) {
        if let Some(t) = self.tiles.iter_mut().find(|t| t.key == key) {
            t.paint(st, &self.field);
        }
    }
}

impl Tile {
    fn fit(&mut self, s: &Screen) {
        self.surf.scale = s.scale * if self.key == CLOCK { 1.0 } else { ZOOM };
    }

    /// Is any of it on show? Looks at the middle and near the corners.
    fn visible(&self) -> bool {
        #[cfg(debug_assertions)]
        if crate::config::test_path("uncovered").is_some_and(|f| f.exists()) {
            return true;
        }
        let r = self.surf.px;
        let (dx, dy) = ((r.right - r.left) / 6, (r.bottom - r.top) / 6);
        let mid = POINT { x: (r.left + r.right) / 2, y: (r.top + r.bottom) / 2 };
        [mid, POINT { x: r.left + dx, y: r.top + dy }, POINT { x: r.right - dx, y: r.top + dy }, POINT { x: r.left + dx, y: r.bottom - dy }, POINT { x: r.right - dx, y: r.bottom - dy }]
            .into_iter()
            .any(|p| unsafe { WindowFromPoint(p) } == self.surf.hwnd)
    }

    fn paint(&mut self, st: &State, field: &TextField) {
        let (x, y) = (self.surf.px.left, self.surf.px.top);
        if self.key == CLOCK {
            return self.paint_clock(st, x, y);
        }
        let blank = TextField::default();
        let ctx = Ctx { st, hover: self.hover, seek: None, levels: [0.0; 4], field: &blank, clip_field: &blank, todo_field: field, clip_tab: 0, scroll: (0.0, 0.0), dropping: false };
        let (key, hits, tw) = (self.key, &mut self.hits, width(self.key));
        hits.clear();
        let name = st.cfg.str("surface");
        let (b, ..) = crate::config::surface(name);
        // see-through, but never so much that the text gets lost in a busy wallpaper
        let bg = if name == "black" { Color::hex(0x0a0c14).alpha(0.84) } else { Color::rgb(b[0] as f32 / 255.0, b[1] as f32 / 255.0, b[2] as f32 / 255.0).alpha(0.88) };
        self.surf.paint(x, y, tw, H, |c| {
            c.fill(0.0, 0.0, tw, H, 16.0, bg);
            if key == "weather" {
                c.fill(0.0, 0.0, tw, H, 16.0, Color::hex(0x3b6fc4).alpha(0.2));
            }
            c.stroke(0.5, 0.5, tw - 1.0, H - 1.0, 15.5, 1.0, ctx.fg().alpha(0.07));
            let all = Rect::new(0.0, 0.0, tw, H);
            tile(c, &ctx, key, Rect::new(16.0, 14.0, tw - 32.0, H - 28.0), all, all, hits);
        });
    }

    fn paint_clock(&mut self, st: &State, x: i32, y: i32) {
        const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
        const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
        let locked = st.cfg.bool("desktop_locked");
        let s = st.cfg.num("day_clock_size").clamp(40.0, 260.0) as f32;
        let small = (s * 0.21).max(13.0);
        let col = u32::from_str_radix(st.cfg.str("day_clock_color").trim_start_matches('#'), 16).map(Color::hex).unwrap_or(Color::WHITE);
        let t = crate::util::now_local();
        let time = if st.cfg.bool("clock_24h") { format!("{:02}:{:02}", t.hour, t.minute) } else { format!("{}:{:02}", (t.hour + 11) % 12 + 1, t.minute) };
        let date = format!("{}, {} {}", DAYS[t.weekday as usize % 7], t.day, MONTHS[(t.month as usize).clamp(1, 12) - 1]);
        // tight spacing, as large type needs
        let mut glyphs = Vec::new();
        let mut tw = 0.0;
        for ch in time.chars() {
            let g = ch.to_string();
            let gw = crate::ui::canvas::measure(&g, s, 700);
            glyphs.push((g, tw, gw));
            tw += gw - s * 0.02;
        }
        let pad = (s * 0.22).max(22.0);
        let w = (tw.max(crate::ui::canvas::measure(&date, small, 500)) + 2.0 * pad + 4.0).ceil();
        let h = (pad * 1.6 + s * 1.08 + small * 1.4).ceil();
        let over = self.over;
        let k = self.surf.scale;
        self.surf.paint_then(
            x,
            y,
            w,
            h,
            |c| {
                for (g, gx, gw) in &glyphs {
                    // the colon sits between the digits, not on their baseline
                    let up = if g == ":" { s * 0.05 } else { 0.0 };
                    c.text(g, pad + gx, pad - s * 0.2 - up, gw + s * 0.2, s * 1.4, s, 700, Align::Left, col);
                }
                c.text(&date, pad + s * 0.035, pad + s * 1.02, w, small * 1.5, small, 500, Align::Left, col.alpha(0.94));
            },
            |p| {
                // soft shadows keep it readable on a bright wallpaper
                p.shadow(&[((s * k * 0.05).round() as usize, (s * k * 0.03).round() as i32, 0.4), (1, 1, 0.22)]);
                if !locked {
                    // all of it can be grabbed, not only the figures
                    p.plate(18.0 * k, if over { 0.16 } else { 0.004 });
                }
            },
        );
    }
}

// ---------------------------------------------------------------- sums

/// Saved places are as 2.5 writes them: a screen's corner in pixels, then distance in scaled units.
fn to_px(p: (f64, f64), all: &[Screen]) -> Option<(POINT, Screen)> {
    all.iter().find_map(|s| {
        let (dx, dy) = (p.0 - s.rect.left as f64, p.1 - s.rect.top as f64);
        let k = s.scale as f64;
        let on = |d: f64, len: i32| d + 20.0 >= 0.0 && (d + 20.0) * k < len as f64;
        (on(dx, s.rect.right - s.rect.left) && on(dy, s.rect.bottom - s.rect.top))
            .then(|| (POINT { x: s.rect.left + (dx * k).round() as i32, y: s.rect.top + (dy * k).round() as i32 }, *s))
    })
}

fn from_px(p: POINT, s: &Screen) -> (i32, i32) {
    let f = |v: i32, o: i32| o + ((v - o) as f32 / s.scale).round() as i32;
    (f(p.x, s.rect.left), f(p.y, s.rect.top))
}

fn meets(a: &RECT, b: &RECT) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}

/// The first free place in a column down the right side, then the next column.
fn free(s: &Screen, taken: &[RECT], width: f32) -> POINT {
    let k = s.scale;
    let (w, h, gap) = ((width * k * ZOOM).ceil() as i32, (H * k * ZOOM).ceil() as i32, (GAP * k) as i32);
    let (right, top) = (s.work.right - (40.0 * k) as i32, s.work.top + (90.0 * k) as i32);
    let rows = ((s.work.bottom - top - gap) / (h + gap)).max(1);
    for n in 0..rows * 6 {
        let (x, y) = (right - w - (n / rows) * (w + gap), top + (n % rows) * (h + gap));
        let r = RECT { left: x, top: y, right: x + w, bottom: y + h };
        if !taken.iter().any(|t| meets(t, &r)) {
            return POINT { x, y };
        }
    }
    POINT { x: right - w, y: top }
}

/// Line up with the other windows and the screen's margins when close to them.
fn snap(r: RECT, others: &[RECT], work: RECT, scale: f32) -> POINT {
    let (near, gap, edge) = ((9.0 * scale) as i32, (GAP * scale) as i32, (40.0 * scale) as i32);
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    let mut xs = vec![work.left + edge, work.right - edge - w];
    let mut ys = vec![work.top + edge, work.bottom - edge - h];
    for o in others {
        xs.extend([o.left, o.right - w, o.right + gap, o.left - gap - w]);
        ys.extend([o.top, o.bottom - h, o.bottom + gap, o.top - gap - h]);
    }
    let best = |v: i32, l: Vec<i32>| l.into_iter().filter(|c| (c - v).abs() <= near).min_by_key(|c| (c - v).abs()).unwrap_or(v);
    POINT { x: best(r.left, xs), y: best(r.top, ys) }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn screen(x: i32, w: i32, h: i32, scale: f32) -> Screen {
        let rect = RECT { left: x, top: 0, right: x + w, bottom: h };
        Screen { hmon: Default::default(), rect, work: RECT { bottom: h - 48, ..rect }, scale, primary: x == 0 }
    }
    #[test]
    fn places() {
        let all = [screen(0, 2560, 1440, 1.0), screen(-2880, 2880, 1800, 1.5)];
        for (p, i) in [((100.0, 200.0), 0), ((-2000.0, 300.0), 1)] {
            let (px, s) = to_px(p, &all).unwrap();
            assert_eq!(s.rect.left, all[i].rect.left);
            assert_eq!(from_px(px, &s), (p.0 as i32, p.1 as i32), "saved and read back the same");
        }
        assert_eq!(to_px((-2000.0, 300.0), &all).unwrap().0, POINT { x: -1560, y: 450 });
        assert!(to_px((9000.0, 0.0), &all).is_none(), "that screen is gone");

        let s = all[0];
        let mut taken: Vec<RECT> = Vec::new();
        for _ in 0..12 {
            let p = free(&s, &taken, W);
            let r = RECT { left: p.x, top: p.y, right: p.x + 295, bottom: p.y + 116 };
            assert!(!taken.iter().any(|t| meets(t, &r)) && r.bottom <= s.work.bottom && r.left > 0);
            taken.push(r);
        }

        let other = RECT { left: 500, top: 100, right: 800, bottom: 220 };
        let at = |x, y| snap(RECT { left: x, top: y, right: x + 300, bottom: y + 120 }, &[other], s.work, 1.0);
        assert_eq!(at(506, 238), POINT { x: 500, y: 232 }, "below it, same left edge");
        assert_eq!(at(650, 400), POINT { x: 650, y: 400 }, "far from everything: left alone");
    }
}
