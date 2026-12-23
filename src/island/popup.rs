//! Popups, and the resting pills for what's going on right now (recording, call, download).
use super::tabs::Ctx;
use super::Hit;
use crate::services::downloads::human;
use crate::services::reminders::Reminder;
use crate::ui::{canvas::measure, icons, Align, Canvas, Color, Hits, Rect};

/// What a click does.
#[derive(Clone, Debug)]
pub enum Act {
    Dismiss,
    Card,
    Open(String),
    Show(String),
    Snooze(Reminder),
    Focus(u32),
    Break(u32),
    /// Install the update.
    Update,
}

#[derive(Clone, Debug)]
pub struct Popup {
    pub kicker: String,
    pub title: String,
    pub body: String,
    /// Shown large on the right.
    pub value: String,
    pub icon: &'static str,
    pub tint: Option<u32>,
    /// A level instead of text, 0..1.
    pub level: Option<f32>,
    /// Left to right; with `primary`, the last one is the coloured one.
    pub buttons: Vec<(&'static str, Act)>,
    pub primary: bool,
    pub click: Act,
    pub secs: f32,
    /// Closes the card and is never covered by another popup.
    pub urgent: bool,
}

pub const AMBER: u32 = 0xff9f0a;
pub const RED: u32 = 0xff453a;
pub const GREEN: u32 = 0x30d158;

impl Popup {
    pub fn new(icon: &'static str, kicker: impl Into<String>, title: impl Into<String>, secs: f32) -> Popup {
        Popup { kicker: kicker.into(), title: title.into(), body: String::new(), value: String::new(), icon, tint: None, level: None, buttons: Vec::new(), primary: false, click: Act::Dismiss, secs, urgent: false }
    }
    /// Only worth showing at the moment it happens.
    pub fn brief(&self) -> bool {
        self.secs < 3.0
    }
    pub fn size(&self) -> (f32, f32) {
        if self.level.is_some() {
            return (310.0, 46.0);
        }
        let mut text = measure(&self.title, 14.0, 700);
        if self.kicker.is_empty() {
            return ((text + 66.0).clamp(150.0, 420.0).ceil(), 42.0);
        }
        text = text.max(measure(&self.kicker, 11.0, 500)).max(measure(&self.body, 12.0, 400)).min(if self.buttons.is_empty() { 330.0 } else { 220.0 });
        let mut w = 66.0 + text + 24.0;
        w += self.buttons.iter().map(|b| button_w(b.0) + 8.0).sum::<f32>();
        if !self.value.is_empty() {
            w += measure(&self.value, 15.0, 700) + 16.0;
        }
        (w.clamp(250.0, 480.0).ceil(), if self.body.is_empty() { 62.0 } else { 78.0 })
    }
}

fn button_w(label: &str) -> f32 {
    measure(label, 12.0, 600) + 26.0
}

pub fn draw(c: &mut Canvas, ctx: &Ctx, p: &Popup, w: f32, h: f32, hits: &mut Hits<Hit>) {
    let (fg, sub) = (ctx.fg(), ctx.sub());
    let accent = ctx.st.accent();
    let tint = p.tint.map(Color::hex).unwrap_or(accent);
    let cy = h / 2.0;
    if let Some(v) = p.level {
        c.icon(p.icon, 16.0, cy - 9.0, 18.0, fg);
        super::tabs::level(c, ctx, 46.0, w - 64.0, cy, v, accent);
        c.text(&format!("{:.0}%", v * 100.0), w - 60.0, 0.0, 44.0, h, 13.0, 700, Align::Right, fg);
        return;
    }
    if p.kicker.is_empty() {
        c.icon(p.icon, 16.0, cy - 9.0, 18.0, fg);
        c.text(&p.title, 46.0, 0.0, w - 58.0, h, 14.0, 700, Align::Left, fg);
        return;
    }
    c.circle(33.0, cy, 18.0, tint.alpha(0.18));
    c.icon(p.icon, 24.0, cy - 9.0, 18.0, tint);
    let tx = 64.0;
    let mut right = w - 16.0;
    for (i, (label, _)) in p.buttons.iter().enumerate().rev() {
        let bw = button_w(label);
        let r = Rect::new(right - bw, cy - 15.0, bw, 30.0);
        let hov = ctx.hov(Hit::PopButton(i));
        let main = p.primary && i + 1 == p.buttons.len();
        c.fill(r.x, r.y, r.w, r.h, 15.0, if main { accent.alpha(if hov { 0.85 } else { 1.0 }) } else { fg.alpha(if hov { 0.2 } else { 0.12 }) });
        c.text(label, r.x, r.y, r.w, r.h, 12.0, 600, Align::Center, if main { Color::BLACK } else { fg });
        hits.add(r, Hit::PopButton(i));
        right = r.x - 8.0;
    }
    if !p.value.is_empty() {
        let vw = c.measure(&p.value, 15.0, 700) + 1.0;
        c.text(&p.value, right - vw, 0.0, vw, h, 15.0, 700, Align::Right, tint);
        right -= vw + 10.0;
    }
    let y = if p.body.is_empty() { cy - 20.0 } else { cy - 29.0 };
    c.text(&p.kicker, tx, y, right - tx, 17.0, 11.0, 500, Align::Left, sub);
    c.text(&p.title, tx, y + 17.0, right - tx, 21.0, 14.0, 700, Align::Left, fg);
    if !p.body.is_empty() {
        c.text(&p.body, tx, y + 38.0, right - tx, 18.0, 12.0, 400, Align::Left, fg.alpha(0.8));
    }
}

// ------------------------------------------------------------------ resting pills

/// Minutes and seconds, with hours once there are any.
fn clock(s: u64) -> String {
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

pub fn recording(c: &mut Canvas, ctx: &Ctx, w: f32, h: f32, hits: &mut Hits<Hit>) {
    let Some(r) = &ctx.st.rec else { return };
    let hov = ctx.hov(Hit::Record);
    if hov {
        c.fill(11.0, h / 2.0 - 5.0, 10.0, 10.0, 2.0, Color::hex(RED));
    } else {
        c.circle(16.0, h / 2.0, 5.0, Color::hex(RED));
    }
    c.text(if hov { "Stop" } else { "REC" }, 30.0, 0.0, 80.0, h, 13.0, 700, Align::Left, ctx.fg());
    c.text(&clock(r.since.elapsed().as_secs()), w - 96.0, 0.0, 80.0, h, 14.0, 700, Align::Right, ctx.fg());
    hits.add(Rect::new(0.0, 0.0, w, h), Hit::Record);
}

pub fn call(c: &mut Canvas, ctx: &Ctx, w: f32, h: f32, hits: &mut Hits<Hit>) {
    let Some(u) = ctx.st.call() else { return };
    let muted = ctx.st.quick.mic_muted == Some(true);
    c.circle(16.0, h / 2.0, 5.0, if muted { ctx.sub() } else { Color::hex(AMBER) });
    let label = if muted { "Unmute" } else { "Mute" };
    let bw = button_w(label);
    let r = Rect::new(w - bw - 6.0, h / 2.0 - 13.0, bw, 26.0);
    c.text(&format!("In a call · {}", clock(crate::util::since_filetime(u.since))), 30.0, 0.0, r.x - 34.0, h, 13.0, 600, Align::Left, ctx.fg());
    let hov = ctx.hov(Hit::CallMute);
    c.fill(r.x, r.y, r.w, r.h, 13.0, if muted { Color::hex(RED).alpha(if hov { 0.85 } else { 1.0 }) } else { ctx.fg().alpha(if hov { 0.24 } else { 0.16 }) });
    c.text(label, r.x, r.y, r.w, r.h, 12.0, 600, Align::Center, ctx.fg());
    hits.add(r, Hit::CallMute);
}

/// Browsers don't tell how large the file will be, so the ring turns instead of filling up.
pub fn download(c: &mut Canvas, ctx: &Ctx, w: f32, h: f32) {
    let list = &ctx.st.downloads.active;
    let Some(d) = list.last() else { return };
    let cy = h / 2.0;
    c.ring(20.0, cy, 9.0, 3.0, ctx.fg().alpha(0.18));
    c.icon(icons::DOWNLOAD, 15.5, cy - 4.5, 9.0, ctx.st.accent());
    let a0 = d.size as f32 / 1048576.0 * 1.7; // moves only while data arrives
    for i in 0..14 {
        let a = a0 + i as f32 * 0.12;
        c.circle(20.0 + 9.0 * a.cos(), cy + 9.0 * a.sin(), 1.5, ctx.st.accent());
    }
    let info = if list.len() > 1 { format!("{} files · {}/s", list.len(), human(list.iter().map(|d| d.speed).sum())) } else { format!("{} · {}/s", human(d.size as f64), human(d.speed)) };
    let iw = c.measure(&info, 12.0, 500) + 1.0;
    c.text(&d.name, 38.0, 0.0, w - 38.0 - iw - 26.0, h, 13.0, 600, Align::Left, ctx.fg());
    c.text(&info, w - 16.0 - iw, 0.0, iw, h, 12.0, 500, Align::Right, ctx.sub());
}

pub fn quiet(c: &mut Canvas, ctx: &Ctx, w: f32, h: f32) {
    let st = ctx.st;
    c.circle(16.0, h / 2.0, 5.0, Color::hex(0x8e7cff));
    c.text("Do not disturb", 30.0, 0.0, 120.0, h, 13.0, 600, Align::Left, ctx.fg());
    if let Some(t) = st.dnd_until() {
        c.text(&format!("until {t}"), w - 96.0, 0.0, 80.0, h, 12.0, 600, Align::Right, Color::hex(0xb9a6ff));
    }
}
