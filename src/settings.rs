//! The settings window. Every change applies at once.
use crate::app::{defer, with_app, State};
use crate::config::{accent, surface};
use crate::screens::{self, Screen};
use crate::ui::{canvas::wrapped, icons, input::Key, Align, Canvas, Color, Hits, Rect, Surface, TextField};
use serde_json::{json, Value};
use windows::Win32::Foundation::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// How a text setting is written and stored.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fmt {
    Plain,
    Code,         // one currency
    Codes(usize), // several, in capitals
    Minutes,
    Zones,
    Time,
    Date,
    Sites,
    Alerts,
    Pins,
}

#[derive(Clone, Copy)]
enum Kind {
    Switch,
    Choice(&'static [(&'static str, &'static str)]),
    /// from, to, step (as shown), shown = stored x this, unit
    Num(f64, f64, f64, f64, &'static str),
    Text(Fmt, &'static str),
    Surfaces,
    Accents,
    Press(&'static str),
}

struct Row {
    key: &'static str,
    title: &'static str,
    desc: &'static str,
    kind: Kind,
}

struct Page {
    name: &'static str,
    icon: &'static str,
    groups: &'static [(&'static str, &'static [Row])],
}

const fn row(key: &'static str, title: &'static str, desc: &'static str, kind: Kind) -> Row {
    Row { key, title, desc, kind }
}
const fn sw(key: &'static str, title: &'static str, desc: &'static str) -> Row {
    row(key, title, desc, Kind::Switch)
}

static PAGES: [Page; 8] = [
    Page {
        name: "General",
        icon: icons::GEAR,
        groups: &[
            ("", &[
                sw("startup", "Start with Windows", ""),
                sw("hide_in_fullscreen", "Hide in full-screen apps and games", ""),
                sw("hide_from_capture", "Hide from screenshots and screen sharing", "Notch stays on your screen but doesn't show up in screenshots, recordings or shared screens."),
                row("open_delay_ms", "Open delay", "How long the pointer rests on the island before it opens.", Kind::Num(0.0, 1000.0, 20.0, 1.0, " ms")),
                sw("clock_24h", "24-hour clock", ""),
            ]),
            ("WEATHER", &[
                row("city", "City", "Only the city name and its coordinates go to open-meteo.com.", Kind::Text(Fmt::Plain, "e.g. Madrid")),
                sw("fahrenheit", "Fahrenheit", ""),
            ]),
        ],
    },
    Page {
        name: "Island",
        icon: icons::HOME,
        groups: &[
            ("PLACE", &[
                row("shape", "Shape", "", Kind::Choice(&[("Island (floats)", "island"), ("Notch (hangs from the edge)", "notch")])),
                row("position", "Position", "", Kind::Choice(&[("Top centre", "center"), ("Top left", "left"), ("Top right", "right")])),
                row("island_screens", "Show on", "", Kind::Choice(&[("Main screen", "main"), ("Every screen", "all"), ("The screen you're working on", "follow")])),
                row("top_margin", "Distance from the top", "", Kind::Num(0.0, 40.0, 1.0, 1.0, " px")),
                row("scale", "Size", "", Kind::Num(80.0, 140.0, 5.0, 100.0, "%")),
            ]),
            ("LOOK", &[
                row("surface", "Surface", "", Kind::Surfaces),
                row("accent", "Accent", "The last one takes its colour from the album cover.", Kind::Accents),
                sw("glow", "Glow while music plays", "Light around the island in the colours of the cover."),
                sw("show_title_in_pill", "Song title in the closed island", ""),
                row("hud_style", "Volume and brightness bar", "", Kind::Choice(&[("Bar", "bar"), ("Thin", "thin"), ("Segments", "segments"), ("Dots", "dots")])),
                row("pet", "Pet", "A small cat that sits beside the island.", Kind::Choice(&[("None", "none"), ("Grey cat", "cat"), ("Ginger cat", "ginger"), ("Black cat", "black"), ("White cat", "white")])),
            ]),
        ],
    },
    Page {
        name: "Popups",
        icon: icons::BELL,
        groups: &[
            ("SHOW A POPUP FOR", &[
                sw("hud_volume", "Volume", ""),
                sw("hud_brightness", "Brightness", ""),
                sw("hud_battery", "Battery", "Plugged in, unplugged and running low."),
                sw("hud_locks", "Caps Lock and Num Lock", ""),
                sw("hud_privacy", "Microphone and camera in use", "Also an orange or green dot beside the island while an app uses them."),
                sw("hud_audio_device", "Headphones and speakers", "Where sound goes when you connect or switch a device."),
                sw("hud_downloads", "Downloads", "Progress while your browser downloads, then Open and Show."),
                sw("notifications", "Notifications", "New Windows notifications, on the island."),
                row("notification_seconds", "Notifications stay for", "", Kind::Num(2.0, 20.0, 1.0, 1.0, " s")),
            ]),
            ("DO NOT DISTURB", &[
                sw("dnd_schedule", "Turn on by itself", "Between the two times below. Reminders still come through."),
                row("dnd_from", "From", "", Kind::Text(Fmt::Time, "23:00")),
                row("dnd_to", "Until", "", Kind::Text(Fmt::Time, "07:30")),
                sw("dnd_during_events", "During calendar events", "While an event from your calendar link (Widgets page) is on."),
            ]),
        ],
    },
    Page {
        name: "Taskbar",
        icon: icons::LIST,
        groups: &[
            ("", &[
                sw("taskbar", "Notch taskbar", "Start, your pinned and open apps, the song, the timer, the tray icons and the clock."),
                row("taskbar_space", "When a window is maximised", "", Kind::Choice(&[("Hide the bar", "autohide"), ("Float over the window", "float"), ("Keep space for the bar", "reserve")])),
                sw("taskbar_hide_windows", "Hide Windows' own taskbar", "It comes back as it was when you turn this off or Notch closes."),
                sw("own_tray", "Tray icons on the Notch taskbar", "Every app's own icon and menu, without Windows' bar."),
                sw("taskbar_all_screens", "On every screen", ""),
                sw("taskbar_own_apps", "Each screen shows its own apps", "Off, every bar shows every app."),
            ]),
            ("LOOK", &[
                sw("taskbar_previews", "Window previews", "Rest the pointer on an app to see its windows live."),
                sw("taskbar_dock", "Dock effect", "Icons grow as the pointer passes over them."),
                row("taskbar_dock_size", "Dock size", "", Kind::Num(100.0, 180.0, 5.0, 100.0, "%")),
                row("taskbar_scale", "Bar size", "", Kind::Num(80.0, 140.0, 5.0, 100.0, "%")),
            ]),
        ],
    },
    Page {
        name: "Desktop",
        icon: icons::IMAGE,
        groups: &[
            ("DAY CLOCK", &[
                sw("day_clock", "Day clock", "Big time and date on your desktop. Drag it where you like."),
                row("day_clock_size", "Size", "", Kind::Num(40.0, 260.0, 4.0, 1.0, "")),
                row("day_clock_color", "Colour", "", Kind::Choice(&[("White", "#ffffff"), ("Black", "#111114"), ("Green", "#30d158"), ("Soft yellow", "#ffe08a"), ("Sky", "#8fd3ff"), ("Pink", "#ff9ecb")])),
            ]),
            ("WIDGETS", &[sw("desktop_locked", "Lock everything in place", "To put a widget on the desktop, right-click it in the island and choose On the desktop.")]),
            ("VIDEO WALLPAPER", &[
                sw("wallpaper", "Video wallpaper", "Plays behind your desktop icons, muted and looping."),
                row("wallpaper_video", "Video", "", Kind::Press("Choose…")),
                row("wallpaper_screens", "Show on", "", Kind::Choice(&[("Main screen", "main"), ("Every screen", "all")])),
                sw("wallpaper_pause_covered", "Pause while a window covers it", "After two covered minutes it is unloaded and uses nothing."),
                sw("wallpaper_pause_battery", "Pause on battery", ""),
            ]),
        ],
    },
    Page {
        name: "Widgets",
        icon: icons::GRID,
        groups: &[
            ("TIME", &[
                row("world_clocks", "World clocks", "Up to three time zones, with commas between them.", Kind::Text(Fmt::Zones, "America/New_York, Asia/Tokyo")),
                row("countdown_title", "Countdown to", "", Kind::Text(Fmt::Plain, "Holiday")),
                row("countdown_date", "Countdown date", "Like 2027-07-01 or 2027-07-01 18:00.", Kind::Text(Fmt::Date, "2027-07-01")),
                row("ics_url", "Calendar link", "The secret iCal address from Google or Outlook. It is only used to download your events.", Kind::Text(Fmt::Plain, "https://…/basic.ics")),
            ]),
            ("MONEY", &[
                row("tickers", "Prices", "Up to four from Yahoo Finance: BTC-USD, AAPL, EURUSD=X.", Kind::Text(Fmt::Codes(4), "BTC-USD, AAPL")),
                row("price_alerts", "Price alerts", "Checked every five minutes; each one fires once.", Kind::Text(Fmt::Alerts, "BTC-USD>70000, AAPL<180")),
                row("currency_base", "Base currency", "", Kind::Text(Fmt::Code, "EUR")),
                row("currencies", "Exchange rates", "Up to three.", Kind::Text(Fmt::Codes(3), "USD, GBP, TRY")),
            ]),
            ("NETWORK AND PHOTOS", &[
                row("uptime_urls", "Websites to watch", "Up to three, checked every five minutes.", Kind::Text(Fmt::Sites, "example.com")),
                row("ping_host", "Ping", "", Kind::Text(Fmt::Plain, "1.1.1.1")),
                row("web_pins", "Web shortcuts", "Up to four, as name=address.", Kind::Text(Fmt::Pins, "News=bbc.com, github.com")),
                row("photos_dir", "Photos folder", "", Kind::Press("Choose…")),
            ]),
        ],
    },
    Page {
        name: "Tools",
        icon: icons::TIMER,
        groups: &[
            ("MUSIC", &[sw("lyrics", "Synced lyrics", "Looks up the song's title, artist, album and length on lrclib.net, once per song. Off, nothing about what you play leaves your PC.")]),
            ("FOCUS TIMER", &[
                row("timer_presets", "Presets", "Three lengths in minutes.", Kind::Text(Fmt::Minutes, "5, 25, 50")),
                row("focus_min", "Focus", "", Kind::Num(1.0, 120.0, 1.0, 1.0, " min")),
                row("break_min", "Break", "", Kind::Num(1.0, 60.0, 1.0, 1.0, " min")),
            ]),
            ("SCREEN RECORDING", &[sw("record_mic", "Record the microphone too", "Recordings go to Videos \\ Screen recordings.")]),
            ("CLIPBOARD", &[
                sw("clipboard", "Clipboard history", "Kept encrypted for your Windows account. What password managers copy is skipped."),
                sw("clipboard_images", "Keep pictures too", ""),
                row("clipboard_keep", "Entries to keep", "Pinned ones don't count.", Kind::Num(10.0, 500.0, 10.0, 1.0, "")),
                sw("phone_clipboard", "Show recent copies on your phone", "On the page you open with the Send to phone widget."),
            ]),
        ],
    },
    Page {
        name: "About",
        icon: icons::STAR,
        groups: &[
            ("UPDATES", &[
                row("auto_update", "Updates", "They come from the project's GitHub releases and are only installed with the developer's signature.", Kind::Choice(&[("Ask me first", "ask"), ("Install automatically", "auto"), ("Off", "off")])),
                row("update_check", "", "", Kind::Press("Check now")),
            ]),
            ("NOTCH", &[
                row("open_data", "Your settings and data", "", Kind::Press("Open folder")),
                row("open_site", "Source code and releases", "github.com/DenoFury/notch", Kind::Press("Open")),
            ]),
        ],
    },
];

const W: f32 = 780.0;
const H: f32 = 580.0;
const SIDE: f32 = 184.0;
const TOP: f32 = 64.0;

const BG: Color = Color::hex(0x101114);
const SIDE_BG: Color = Color::hex(0x17181c);
const GROUP: Color = Color::hex(0x1c1d22);
const FG: Color = Color::hex(0xf2f2f5);
const SUB: Color = Color::hex(0x9a9aa3);
const RED: Color = Color::hex(0xff6b62);
const SURFACES: [&str; 10] = ["black", "graphite", "glass", "midnight", "ocean", "forest", "plum", "white", "sand", "frost"];
const ACCENTS: [&str; 12] = ["green", "blue", "purple", "pink", "orange", "teal", "red", "yellow", "indigo", "mint", "white", "album"];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hit {
    Bar,
    Close,
    Page(usize),
    Row(&'static str),
    Step(&'static str, i8),
    Pick(&'static str, &'static str),
}

#[derive(Default)]
pub struct Settings {
    win: Option<Win>,
}

struct Win {
    surf: Surface,
    page: usize,
    scroll: f32,
    /// How far the page can scroll, known once it was painted.
    max: f32,
    hits: Hits<Hit>,
    hover: Option<Hit>,
    tracking: bool,
    field: TextField,
    editing: Option<(&'static str, Fmt)>,
    error: Option<(&'static str, &'static str)>,
}

fn find(key: &str) -> Option<&'static Row> {
    PAGES.iter().flat_map(|p| p.groups).flat_map(|g| g.1).find(|r| r.key == key)
}

impl Settings {
    pub fn owns(&self, h: HWND) -> bool {
        self.win.as_ref().is_some_and(|w| w.surf.hwnd == h)
    }

    pub fn open(&mut self, st: &State, screen: &Screen, page: Option<&str>) {
        if self.win.is_none() {
            let Ok(mut surf) = Surface::new(false, WINDOW_EX_STYLE(0)) else { return };
            unsafe {
                // a normal window: in Alt+Tab and on the taskbar, and it takes the keyboard
                SetWindowLongPtrW(surf.hwnd, GWL_EXSTYLE, (WS_EX_LAYERED | WS_EX_APPWINDOW).0 as isize);
                let _ = SetWindowTextW(surf.hwnd, windows_core::w!("Notch settings"));
            }
            crate::tray::window_icon(surf.hwnd);
            surf.scale = screen.scale;
            let (w, h) = ((W * surf.scale) as i32, (H * surf.scale) as i32);
            let (x, y) = ((screen.work.left + screen.work.right - w) / 2, (screen.work.top + screen.work.bottom - h) / 2);
            surf.px = RECT { left: x, top: y.max(screen.work.top), right: x + w, bottom: y + h };
            self.win = Some(Win { surf, page: 0, scroll: 0.0, max: 0.0, hits: Hits::default(), hover: None, tracking: false, field: TextField::default(), editing: None, error: None });
        }
        if let Some(w) = &mut self.win {
            if let Some(i) = page.and_then(|n| PAGES.iter().position(|p| p.name == n)) {
                (w.page, w.scroll) = (i, 0.0);
            }
            w.paint(st);
            unsafe {
                let _ = SetForegroundWindow(w.surf.hwnd);
                let _ = SetFocus(Some(w.surf.hwnd));
            }
        }
    }

    #[cfg(debug_assertions)]
    pub fn dump(&mut self) {
        if let Some(w) = &mut self.win {
            w.surf.dump("settings");
        }
    }

    /// Something it shows may have changed (an update arrived, a switch flipped elsewhere).
    pub fn paint(&mut self, st: &State) {
        if let Some(w) = &mut self.win {
            w.paint(st);
        }
    }

    pub fn handle(&mut self, st: &mut State, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        let w = self.win.as_mut()?;
        let changed = match w.handle(st, m, wp, lp) {
            Out::Pass => return None,
            Out::Close => {
                let c = w.commit(st);
                self.win = None;
                c
            }
            Out::Done(c) => c,
        };
        if let Some(k) = changed {
            crate::app::post(move |a| a.setting_changed(k));
        }
        Some(LRESULT(0))
    }
}

enum Out {
    Pass,
    Close,
    /// A setting that changed, if one did.
    Done(Option<&'static str>),
}

impl Win {
    fn handle(&mut self, st: &mut State, m: u32, wp: WPARAM, lp: LPARAM) -> Out {
        let mut out = None;
        match m {
            WM_MOUSEMOVE => {
                if !self.tracking {
                    self.tracking = true;
                    let mut e = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.surf.hwnd, dwHoverTime: 0 };
                    unsafe {
                        let _ = TrackMouseEvent(&mut e);
                    }
                }
                let (x, y) = self.surf.dip(lp);
                let h = self.hits.at(x, y).map(|h| h.1).filter(|h| *h != Hit::Bar);
                if h != self.hover {
                    self.hover = h;
                    self.paint(st);
                }
            }
            0x02A3 => {
                // WM_MOUSELEAVE
                self.tracking = false;
                if self.hover.take().is_some() {
                    self.paint(st);
                }
            }
            WM_LBUTTONDOWN => {
                let (x, y) = self.surf.dip(lp);
                if self.hits.at(x, y).map(|h| h.1) == Some(Hit::Bar) {
                    let h = self.surf.hwnd;
                    defer(st.msg, move || unsafe {
                        let _ = ReleaseCapture();
                        SendMessageW(h, WM_NCLBUTTONDOWN, Some(WPARAM(HTCAPTION as usize)), None);
                    });
                }
            }
            WM_LBUTTONUP => {
                let (x, y) = self.surf.dip(lp);
                let hit = self.hits.at(x, y).map(|h| h.1);
                let same = matches!((hit, self.editing), (Some(Hit::Row(a)), Some((b, _))) if a == b);
                if !same {
                    out = self.commit(st);
                }
                match hit {
                    Some(Hit::Close) => return Out::Close,
                    Some(Hit::Page(i)) => (self.page, self.scroll, self.error) = (i, 0.0, None),
                    Some(Hit::Row(k)) if !same => out = self.press(st, k).or(out),
                    Some(Hit::Step(k, d)) => out = step(st, k, d as f64).or(out),
                    Some(Hit::Pick(k, v)) => out = st.cfg.set(k, json!(v)).then_some(k).or(out),
                    _ => {}
                }
                self.paint(st);
            }
            WM_MOUSEWHEEL => {
                let d = ((wp.0 >> 16) & 0xffff) as i16 as f32 / 120.0;
                let to = (self.scroll - d * 70.0).clamp(0.0, self.max);
                if to != self.scroll {
                    self.scroll = to;
                    self.paint(st);
                }
            }
            WM_CHAR if self.editing.is_some() => {
                match self.field.on_char(wp.0 as u32) {
                    Key::Enter => out = self.commit(st),
                    Key::Escape => self.editing = None,
                    Key::None if wp.0 == 9 => out = self.commit(st),
                    Key::None => {}
                }
                self.paint(st);
            }
            WM_CHAR if wp.0 == 27 => return Out::Close,
            WM_KEYDOWN if self.editing.is_some() => {
                self.field.on_key(wp.0 as u32);
                self.paint(st);
                return Out::Pass; // let WM_CHAR follow
            }
            WM_KILLFOCUS => {
                out = self.commit(st);
                self.paint(st);
            }
            WM_CLOSE => return Out::Close,
            WM_EXITSIZEMOVE => {
                // it may have landed on a screen with another scale
                let s = screens::at(POINT { x: (self.surf.px.left + self.surf.px.right) / 2, y: self.surf.px.top + 20 });
                if s.scale != self.surf.scale {
                    self.surf.scale = s.scale;
                    self.paint(st);
                }
            }
            WM_MOVE => {
                let (w, h) = (self.surf.px.right - self.surf.px.left, self.surf.px.bottom - self.surf.px.top);
                let (x, y) = ((lp.0 & 0xffff) as i16 as i32, ((lp.0 >> 16) & 0xffff) as i16 as i32);
                self.surf.px = RECT { left: x, top: y, right: x + w, bottom: y + h };
            }
            _ => return Out::Pass,
        }
        Out::Done(out)
    }

    /// Store what was typed. Returns the setting if it changed.
    fn commit(&mut self, st: &mut State) -> Option<&'static str> {
        let (key, fmt) = self.editing.take()?;
        self.field.focused = false;
        if self.field.text == text_of(st.cfg.get(key), fmt) {
            self.error = None;
            return None; // left as it was, with any names it already has
        }
        match parse(fmt, &self.field.text) {
            Ok(v) => {
                self.error = None;
                st.cfg.set(key, v).then_some(key)
            }
            Err(e) => {
                self.error = Some((key, e));
                None
            }
        }
    }

    fn press(&mut self, st: &mut State, key: &'static str) -> Option<&'static str> {
        match find(key)?.kind {
            Kind::Switch if key == "startup" => {
                set_startup(!startup());
                None
            }
            Kind::Switch => {
                let on = !st.cfg.bool(key);
                st.cfg.set(key, on.into()).then_some(key)
            }
            Kind::Text(fmt, _) => {
                self.error = None;
                self.field = TextField::default();
                self.field.insert(&text_of(st.cfg.get(key), fmt));
                self.field.focused = true;
                self.editing = Some((key, fmt));
                None
            }
            Kind::Choice(list) => {
                let now = st.cfg.str(key).to_string();
                let msg = st.msg;
                defer(msg, move || {
                    let items: Vec<(usize, &str, bool)> = list.iter().enumerate().map(|(i, o)| (i + 1, o.0, o.1 == now)).collect();
                    let n = crate::tray::menu(msg, &items);
                    if n > 0 {
                        with_app(|a| {
                            if a.st.cfg.set(key, json!(list[n - 1].1)) {
                                a.setting_changed(key);
                            }
                        });
                    }
                });
                None
            }
            Kind::Press(_) => {
                match key {
                    "open_data" => crate::util::open(&crate::config::data_dir().to_string_lossy()),
                    "open_site" => crate::util::open("https://github.com/DenoFury/notch"),
                    "update_check" => crate::app::post(|a| if a.st.update.ready.is_some() { a.install_update() } else { a.check_updates(true) }),
                    "wallpaper_video" | "photos_dir" => defer(st.msg, move || {
                        if let Some(p) = crate::services::shelf::pick(key == "photos_dir", false).into_iter().next() {
                            with_app(|a| {
                                a.st.cfg.set(key, json!(p));
                                if key == "wallpaper_video" {
                                    a.st.cfg.set("wallpaper", true.into());
                                }
                                a.setting_changed(key);
                            });
                        }
                    }),
                    _ => {}
                }
                None
            }
            _ => None,
        }
    }

    fn paint(&mut self, st: &State) {
        let page = &PAGES[self.page];
        let (px, hits) = (self.surf.px, &mut self.hits);
        hits.clear();
        let (hover, editing, error, field) = (self.hover, self.editing, self.error, &self.field);
        let ac = st.accent();
        let view = Rect::new(SIDE, TOP, W - SIDE, H - TOP);
        let cw = W - SIDE - 48.0;
        // how tall it all is, so the scroll position fits before drawing
        let mut total = 0.0;
        for (name, rows) in page.groups {
            total += if name.is_empty() { 0.0 } else { 26.0 } + rows.iter().map(|r| height(st, r, cw, error)).sum::<f32>() + 18.0;
        }
        self.max = (total + 8.0 - view.h).max(0.0);
        self.scroll = self.scroll.clamp(0.0, self.max);
        let (scroll, max, current) = (self.scroll, self.max, self.page);

        self.surf.paint(px.left, px.top, W, H, |c| {
            c.fill(0.0, 0.0, W, H, 18.0, BG);
            c.layer(0.0, 0.0, W, H, 18.0, 1.0);
            c.fill(0.0, 0.0, SIDE, H, 0.0, SIDE_BG);
            c.text("Settings", 22.0, 20.0, 140.0, 28.0, 19.0, 700, Align::Left, FG);
            hits.add(Rect::new(0.0, 0.0, W, TOP - 2.0), Hit::Bar);
            for (i, p) in PAGES.iter().enumerate() {
                let r = Rect::new(12.0, TOP + i as f32 * 38.0, SIDE - 24.0, 34.0);
                let on = i == current;
                if on || hover == Some(Hit::Page(i)) {
                    c.fill(r.x, r.y, r.w, r.h, 10.0, FG.alpha(if on { 0.1 } else { 0.05 }));
                }
                c.icon(p.icon, r.x + 11.0, r.y + 9.0, 16.0, if on { ac } else { SUB });
                c.text(p.name, r.x + 38.0, r.y, r.w - 44.0, r.h, 13.0, 600, Align::Left, if on { FG } else { FG.alpha(0.75) });
                hits.add(r, Hit::Page(i));
            }
            c.text(&format!("Notch {}", crate::VERSION), 22.0, H - 34.0, 140.0, 18.0, 11.0, 500, Align::Left, SUB.alpha(0.7));

            c.text(page.name, SIDE + 24.0, 20.0, 300.0, 28.0, 19.0, 700, Align::Left, FG);
            let x = Rect::new(W - 50.0, 17.0, 32.0, 32.0);
            if hover == Some(Hit::Close) {
                c.fill(x.x, x.y, x.w, x.h, 16.0, FG.alpha(0.1));
            }
            c.icon(icons::CLOSE, x.x + 8.0, x.y + 8.0, 16.0, SUB);
            hits.add(x, Hit::Close);

            c.clip(view.x, view.y, view.w, view.h);
            let mut y = TOP - scroll;
            let mut p = Pen { st, c, hits, view, hover, editing, error, field, ac };
            for (name, rows) in page.groups {
                if !name.is_empty() {
                    p.c.text(name, SIDE + 28.0, y, cw, 20.0, 10.5, 700, Align::Left, SUB);
                    y += 26.0;
                }
                let h: f32 = rows.iter().map(|r| height(st, r, cw, error)).sum();
                p.c.fill(SIDE + 24.0, y, cw, h, 14.0, GROUP);
                for (i, r) in rows.iter().enumerate() {
                    let rh = height(st, r, cw, error);
                    if i > 0 {
                        p.c.fill(SIDE + 40.0, y, cw - 32.0, 1.0, 0.0, FG.alpha(0.06));
                    }
                    if y + rh > view.y && y < view.bottom() {
                        p.row(r, Rect::new(SIDE + 40.0, y, cw - 32.0, rh));
                    }
                    y += rh;
                }
                y += 18.0;
            }
            c.pop_clip();
            if max > 0.0 {
                let bh = view.h * view.h / (view.h + max);
                c.fill(W - 9.0, view.y + (view.h - bh - 8.0) * scroll / max, 4.0, bh, 2.0, FG.alpha(0.18));
            }
            c.pop_layer();
            c.stroke(0.5, 0.5, W - 1.0, H - 1.0, 17.5, 1.0, FG.alpha(0.12));
        });
    }
}

/// How much room a row's control takes on the right.
fn control(st: &State, r: &Row) -> f32 {
    use crate::ui::canvas::measure;
    match r.kind {
        Kind::Switch => 40.0,
        Kind::Num(..) => 132.0,
        Kind::Text(..) => 232.0,
        Kind::Surfaces => SURFACES.len() as f32 * 27.0,
        Kind::Accents => ACCENTS.len() as f32 * 25.0,
        Kind::Choice(list) => measure(chosen(st, r.key, list), 12.0, 600) + 44.0,
        Kind::Press(l) => measure(label(st, r.key, l), 12.0, 600) + 28.0,
    }
}

fn chosen(st: &State, key: &str, list: &'static [(&'static str, &'static str)]) -> &'static str {
    list.iter().find(|o| o.1 == st.cfg.str(key)).unwrap_or(&list[0]).0
}

fn label(st: &State, key: &str, l: &'static str) -> &'static str {
    if key == "update_check" && st.update.ready.is_some() { "Install" } else { l }
}

/// The line under a title: fixed, or about what is chosen now.
fn under(st: &State, r: &Row) -> String {
    match r.key {
        "wallpaper_video" | "photos_dir" => match st.cfg.str(r.key) {
            "" => "None chosen".to_string(),
            p => std::path::Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(p.into()),
        },
        "update_check" => st.update.status.clone(),
        _ => r.desc.to_string(),
    }
}

fn height(st: &State, r: &Row, cw: f32, error: Option<(&'static str, &'static str)>) -> f32 {
    let d = under(st, r);
    let mut h = 46.0;
    if !d.is_empty() {
        h = 32.0 + wrapped(&d, cw - 32.0 - control(st, r) - 20.0, 11.0, 400) + 11.0;
    }
    if error.is_some_and(|e| e.0 == r.key) { h + 16.0 } else { h }
}

/// What drawing the rows needs.
struct Pen<'a> {
    st: &'a State,
    c: &'a Canvas,
    hits: &'a mut Hits<Hit>,
    view: Rect,
    hover: Option<Hit>,
    editing: Option<(&'static str, Fmt)>,
    error: Option<(&'static str, &'static str)>,
    field: &'a TextField,
    ac: Color,
}

impl Pen<'_> {
    /// Only what is inside the scrolled page can be clicked.
    fn hit(&mut self, r: Rect, h: Hit) {
        let (top, bottom) = (r.y.max(self.view.y), r.bottom().min(self.view.bottom()));
        if bottom > top {
            self.hits.add(Rect::new(r.x, top, r.w, bottom - top), h);
        }
    }

    fn row(&mut self, r: &'static Row, a: Rect) {
        let (st, c) = (self.st, self.c);
        let bad = self.error.filter(|e| e.0 == r.key);
        let a = Rect::new(a.x, a.y, a.w, a.h - if bad.is_some() { 16.0 } else { 0.0 });
        let w = control(st, r);
        let d = under(st, r);
        let title = if r.key == "update_check" { format!("Notch {}", crate::VERSION) } else { r.title.to_string() };
        if d.is_empty() {
            c.text(&title, a.x, a.y, a.w - w - 12.0, a.h, 13.0, 500, Align::Left, FG);
        } else {
            c.text(&title, a.x, a.y + 11.0, a.w - w - 12.0, 19.0, 13.0, 500, Align::Left, FG);
            c.text_wrap(&d, a.x, a.y + 31.0, a.w - w - 20.0, 200.0, 11.0, 400, Align::Left, SUB);
        }
        if let Some((_, e)) = bad {
            c.text(e, a.x, a.bottom() - 6.0, a.w, 16.0, 11.0, 600, Align::Right, RED);
        }
        let (x, cy) = (a.right() - w, a.y + a.h / 2.0);
        let hov = self.hover == Some(Hit::Row(r.key));
        match r.kind {
            Kind::Switch => {
                let on = if r.key == "startup" { startup() } else { st.cfg.bool(r.key) };
                c.fill(x, cy - 11.0, 40.0, 22.0, 11.0, if on { self.ac } else { FG.alpha(if hov { 0.24 } else { 0.18 }) });
                let light = self.ac.r * 0.3 + self.ac.g * 0.6 + self.ac.b * 0.1 > 0.85;
                c.circle(if on { x + 29.0 } else { x + 11.0 }, cy, 8.0, if on && light { Color::BLACK } else { Color::WHITE });
                self.hit(a, Hit::Row(r.key)); // the whole line
            }
            Kind::Choice(list) => {
                let b = Rect::new(x, cy - 15.0, w, 30.0);
                c.fill(b.x, b.y, b.w, b.h, 10.0, FG.alpha(if hov { 0.16 } else { 0.1 }));
                c.text(chosen(st, r.key, list), b.x + 13.0, b.y, b.w - 34.0, b.h, 12.0, 600, Align::Left, FG);
                let (mx, my) = (b.right() - 16.0, cy);
                c.line(mx - 3.5, my - 1.5, mx, my + 2.0, 1.5, SUB);
                c.line(mx, my + 2.0, mx + 3.5, my - 1.5, 1.5, SUB);
                self.hit(b, Hit::Row(r.key));
            }
            Kind::Num(_, _, _, k, unit) => {
                for (d, bx) in [(-1i8, x), (1, x + w - 30.0)] {
                    let b = Rect::new(bx, cy - 15.0, 30.0, 30.0);
                    let h = Hit::Step(r.key, d);
                    c.fill(b.x, b.y, b.w, b.h, 10.0, FG.alpha(if self.hover == Some(h) { 0.18 } else { 0.1 }));
                    c.line(b.x + 10.5, cy, b.x + 19.5, cy, 1.6, FG);
                    if d > 0 {
                        c.line(b.x + 15.0, cy - 4.5, b.x + 15.0, cy + 4.5, 1.6, FG);
                    }
                    self.hit(b, h);
                }
                c.text(&format!("{:.0}{unit}", st.cfg.num(r.key) * k), x + 30.0, cy - 15.0, w - 60.0, 30.0, 12.0, 600, Align::Center, FG);
            }
            Kind::Text(fmt, hint) => {
                let b = Rect::new(x, cy - 15.0, w, 30.0);
                let bg = FG.alpha(if hov { 0.12 } else { 0.08 });
                if self.editing.is_some_and(|e| e.0 == r.key) || bad.is_some() {
                    self.field.draw(c, b.x, b.y, b.w, b.h, hint, FG, SUB.alpha(0.7), bg);
                } else {
                    let f = TextField::of(text_of(st.cfg.get(r.key), fmt));
                    f.draw(c, b.x, b.y, b.w, b.h, hint, FG, SUB.alpha(0.7), bg);
                }
                self.hit(b, Hit::Row(r.key));
            }
            Kind::Press(l) => {
                let b = Rect::new(x, cy - 15.0, w, 30.0);
                let main = r.key == "update_check" && st.update.ready.is_some();
                c.fill(b.x, b.y, b.w, b.h, 15.0, if main { self.ac.alpha(if hov { 0.85 } else { 1.0 }) } else { FG.alpha(if hov { 0.16 } else { 0.1 }) });
                c.text(label(st, r.key, l), b.x, b.y, b.w, b.h, 12.0, 600, Align::Center, if main { Color::BLACK } else { FG });
                self.hit(b, Hit::Row(r.key));
            }
            Kind::Surfaces => {
                for (i, n) in SURFACES.iter().enumerate() {
                    let (bg, ..) = surface(n);
                    let col = Color::rgb(bg[0] as f32 / 255.0, bg[1] as f32 / 255.0, bg[2] as f32 / 255.0);
                    self.dot(r.key, n, x + i as f32 * 27.0 + 14.0, cy, 9.5, col);
                }
            }
            Kind::Accents => {
                for (i, n) in ACCENTS.iter().enumerate() {
                    let cx = x + i as f32 * 25.0 + 13.0;
                    self.dot(r.key, n, cx, cy, 8.5, accent(n).map(Color::hex).unwrap_or(st.art_color));
                    if *n == "album" {
                        c.circle(cx, cy, 2.5, GROUP);
                    }
                }
            }
        }
    }

    fn dot(&mut self, key: &'static str, name: &'static str, cx: f32, cy: f32, r: f32, col: Color) {
        let h = Hit::Pick(key, name);
        self.c.circle(cx, cy, r, col);
        self.c.ring(cx, cy, r, 1.0, FG.alpha(0.22));
        if self.st.cfg.str(key) == name {
            self.c.ring(cx, cy, r + 3.0, 1.8, FG);
        } else if self.hover == Some(h) {
            self.c.ring(cx, cy, r + 3.0, 1.5, FG.alpha(0.35));
        }
        self.hit(Rect::new(cx - 12.5, cy - 13.0, 25.0, 26.0), h);
    }
}

fn step(st: &mut State, key: &'static str, d: f64) -> Option<&'static str> {
    let Kind::Num(lo, hi, by, k, _) = find(key)?.kind else { return None };
    let v = next(st.cfg.num(key) * k, d, by).clamp(lo, hi);
    let v = if k == 1.0 { json!(v as i64) } else { json!((v / k * 1000.0).round() / 1000.0) };
    st.cfg.set(key, v).then_some(key)
}

/// The next round value up or down, from wherever it is now.
fn next(now: f64, d: f64, by: f64) -> f64 {
    by * if d > 0.0 { ((now + 0.001) / by).floor() + 1.0 } else { ((now - 0.001) / by).ceil() - 1.0 }
}

// ------------------------------------------------------------------ text settings

/// A setting as it is typed.
fn text_of(v: &Value, f: Fmt) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a
            .iter()
            .filter_map(|x| match x {
                Value::String(s) if f == Fmt::Zones => Some(s.split_once('|').map(|p| p.1).unwrap_or(s).to_string()),
                Value::String(s) => Some(s.clone()),
                Value::Number(n) => Some(n.to_string()),
                Value::Object(p) => Some(format!("{}={}", p.get("name")?.as_str()?, p.get("url")?.as_str()?)),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join(", "),
        _ => String::new(),
    }
}

fn parse(f: Fmt, s: &str) -> Result<Value, &'static str> {
    let s = s.trim();
    let list = || s.split([',', ';']).map(str::trim).filter(|x| !x.is_empty());
    Ok(match f {
        Fmt::Plain => json!(s),
        Fmt::Code => match s.to_uppercase() {
            c if c.len() == 3 && c.chars().all(|c| c.is_ascii_alphabetic()) => json!(c),
            _ => return Err("Three letters, like EUR"),
        },
        Fmt::Codes(n) => json!(list().take(n).map(str::to_uppercase).collect::<Vec<_>>()),
        Fmt::Minutes => {
            let v: Vec<u32> = list().filter_map(|x| x.parse().ok()).filter(|m| (1..=600).contains(m)).collect();
            if v.len() != 3 || list().count() != 3 {
                return Err("Three numbers, like 5, 25, 50");
            }
            json!(v)
        }
        Fmt::Zones => {
            let mut v = Vec::new();
            for z in list().take(3) {
                let zone = z.replace(' ', "_");
                if crate::services::widgets::zone_time(&zone).is_none() {
                    return Err("One of these isn't a time zone. They look like Europe/Paris");
                }
                v.push(format!("{}|{zone}", zone.rsplit('/').next().unwrap_or(&zone).replace('_', " ")));
            }
            json!(v)
        }
        Fmt::Time => {
            let t = s.replace('.', ":");
            let p = t.split_once(':').unwrap_or((&t, "00"));
            match (p.0.parse::<u32>(), p.1.parse::<u32>()) {
                (Ok(h), Ok(m)) if h < 24 && m < 60 => json!(format!("{h:02}:{m:02}")),
                _ => return Err("A time, like 23:00"),
            }
        }
        Fmt::Date => {
            if !s.is_empty() && crate::island::widgets::date(s).is_none() {
                return Err("A date, like 2027-07-01");
            }
            json!(s)
        }
        Fmt::Sites => json!(list().take(3).map(|u| if u.contains("://") { u.to_string() } else { format!("https://{u}") }).collect::<Vec<_>>()),
        Fmt::Pins => {
            let mut v = Vec::new();
            for p in list().take(4) {
                // an address may hold a = too, but only after a slash
                let (name, url) = p.split_once('=').filter(|n| !n.0.contains('/')).map(|n| (n.0.trim(), n.1.trim())).unwrap_or(("", p));
                let url = if url.contains("://") { url.to_string() } else { format!("https://{url}") };
                let host = url.split_once("://").map(|u| u.1).unwrap_or("").split('/').next().unwrap_or("").trim_start_matches("www.").to_string();
                if !host.contains('.') || !(url.starts_with("https://") || url.starts_with("http://")) || url.contains([' ', '"']) {
                    return Err("Like News=bbc.com, github.com");
                }
                v.push(json!({"name": if name.is_empty() { &host } else { name }, "url": url}));
            }
            json!(v)
        }
        Fmt::Alerts => {
            let v: Vec<String> = list().map(|a| a.to_uppercase().replace(' ', "")).collect();
            if v.iter().any(|a| crate::services::alerts::rule(a).is_none()) {
                return Err("Like BTC-USD>70000");
            }
            json!(v)
        }
    })
}

// ------------------------------------------------------------------ start with Windows

/// The shortcut 2.5 used, so an update keeps the choice. A test copy has its own.
pub fn startup_lnk() -> std::path::PathBuf {
    if std::env::var_os("NOTCH_DATA").is_some() {
        return crate::config::data_dir().join("Startup.lnk");
    }
    std::path::PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join(r"Microsoft\Windows\Start Menu\Programs\Startup\Notch.lnk")
}

pub fn startup() -> bool {
    startup_lnk().exists()
}

pub fn set_startup(on: bool) {
    if let Ok(exe) = std::env::current_exe() {
        set_startup_for(on, &exe);
    }
}

pub fn set_startup_for(on: bool, exe: &std::path::Path) {
    let l = startup_lnk();
    if on {
        crate::util::make_shortcut(&l, exe);
    } else {
        let _ = std::fs::remove_file(&l);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn typed_settings() {
        crate::services::controls::com();
        assert_eq!(parse(Fmt::Time, "7.05"), Ok(json!("07:05")));
        assert_eq!(parse(Fmt::Time, "23"), Ok(json!("23:00")));
        assert!(parse(Fmt::Time, "24:00").is_err() && parse(Fmt::Time, "").is_err());
        assert_eq!(parse(Fmt::Minutes, "5, 25,50"), Ok(json!([5, 25, 50])));
        assert!(parse(Fmt::Minutes, "5, x, 50").is_err());
        assert_eq!(parse(Fmt::Codes(2), "btc-usd, aapl, tsla"), Ok(json!(["BTC-USD", "AAPL"])));
        assert_eq!(parse(Fmt::Sites, "example.com"), Ok(json!(["https://example.com"])));
        assert_eq!(parse(Fmt::Zones, "Asia/Tokyo"), Ok(json!(["Tokyo|Asia/Tokyo"])));
        assert!(parse(Fmt::Zones, "Mars/Base").is_err());
        assert_eq!(text_of(&json!(["Tokyo|Asia/Tokyo", "London|Europe/London"]), Fmt::Zones), "Asia/Tokyo, Europe/London");
        assert!(parse(Fmt::Alerts, "BTC-USD > 70000").is_ok() && parse(Fmt::Alerts, "BTC").is_err());
        assert_eq!(parse(Fmt::Pins, "News=bbc.com, www.github.com/a?b=c"), Ok(json!([{"name": "News", "url": "https://bbc.com"}, {"name": "github.com", "url": "https://www.github.com/a?b=c"}])));
        assert!(parse(Fmt::Pins, "x=file:///c:/a.exe").is_err() && parse(Fmt::Pins, "x=javascript://a.b/").is_err());
        assert!(parse(Fmt::Date, "2027-07-01").is_ok() && parse(Fmt::Date, "soon").is_err());
        assert_eq!((next(96.0, 1.0, 4.0), next(97.0, 1.0, 4.0), next(97.0, -1.0, 4.0), next(100.0, -1.0, 5.0)), (100.0, 100.0, 96.0, 95.0));
        // every setting shown has a default, except the ones that aren't stored
        for r in PAGES.iter().flat_map(|p| p.groups).flat_map(|g| g.1) {
            let not_stored = ["startup", "update_check", "open_data", "open_site"].contains(&r.key);
            assert!(not_stored || crate::config::has_default(r.key), "{} has no default", r.key);
        }
    }
}
