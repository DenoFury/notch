//! What's inside the island: the resting pills and the tabs of the open card.
use super::Hit;
use crate::app::State;
use crate::services::lyrics;
use crate::ui::{icons, Align, Canvas, Color, Hits, Rect, TextField};

pub struct Ctx<'a> {
    pub st: &'a State,
    pub hover: Option<Hit>,
    pub seek: Option<f32>,
    pub levels: [f32; 4],
    pub field: &'a TextField,
    pub clip_field: &'a TextField,
    pub todo_field: &'a TextField,
    pub clip_tab: u8,
    pub scroll: (f32, f32),
    pub dropping: bool,
}

impl Ctx<'_> {
    pub fn fg(&self) -> Color {
        Color::hex(crate::config::surface(self.st.cfg.str("surface")).1)
    }
    /// A light surface with dark text?
    pub fn light(&self) -> bool {
        matches!(self.st.cfg.str("surface"), "white" | "sand" | "frost")
    }
    pub fn sub(&self) -> Color {
        Color::hex(crate::config::surface(self.st.cfg.str("surface")).2)
    }
    pub fn line(&self) -> Color {
        Color::hex(crate::config::surface(self.st.cfg.str("surface")).3)
    }
    pub fn tile(&self) -> Color {
        self.fg().alpha(0.07)
    }
    pub fn hov(&self, h: Hit) -> bool {
        self.hover == Some(h)
    }
}

const WEEKDAYS: [&str; 7] = ["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"];
const WEEKDAYS_LONG: [&str; 7] = ["SUNDAY", "MONDAY", "TUESDAY", "WEDNESDAY", "THURSDAY", "FRIDAY", "SATURDAY"];
const MONTHS: [&str; 12] = ["JANUARY", "FEBRUARY", "MARCH", "APRIL", "MAY", "JUNE", "JULY", "AUGUST", "SEPTEMBER", "OCTOBER", "NOVEMBER", "DECEMBER"];

fn mmss(s: f64) -> String {
    let s = s.max(0.0) as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

pub fn days_in_month(y: u16, m: u16) -> u16 {
    match m {
        2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Album art, or a calm placeholder.
fn art(c: &Canvas, ctx: &Ctx, x: f32, y: f32, size: f32, r: f32) {
    match &ctx.st.art {
        Some(img) => c.image(img, x, y, size, size, r, 1.0),
        None => {
            c.fill(x, y, size, size, r, ctx.fg().alpha(0.08));
            c.icon(icons::MUSIC, x + size / 2.0 - size * 0.18, y + size / 2.0 - size * 0.18, size * 0.36, ctx.sub());
        }
    }
}

/// Previous / play-pause / next, centred on `cy`, starting at `x`. Returns the width used.
fn controls(c: &Canvas, ctx: &Ctx, x: f32, cy: f32, big: f32, hits: &mut Hits<Hit>) -> f32 {
    let fg = ctx.fg();
    let side = big * 0.45;
    let gap = big * 0.4;
    let pr = Rect::new(x, cy - side / 2.0 - 6.0, side + 12.0, side + 12.0);
    if ctx.hov(Hit::Prev) {
        c.circle(pr.x + pr.w / 2.0, cy, pr.w / 2.0, fg.alpha(0.1));
    }
    c.icon_fill(icons::PREV, pr.x + 6.0, pr.y + 6.0, side, fg);
    hits.add(pr, Hit::Prev);
    let px = pr.right() + gap;
    let pl = Rect::new(px, cy - big / 2.0, big, big);
    c.circle(px + big / 2.0, cy, big / 2.0, if ctx.hov(Hit::Toggle) { fg.alpha(0.85) } else { fg });
    let ic = big * 0.42;
    let icon = if ctx.st.media.playing { icons::PAUSE } else { icons::PLAY };
    let nudge = if ctx.st.media.playing { 0.0 } else { big * 0.04 };
    c.icon_fill(icon, px + (big - ic) / 2.0 + nudge, cy - ic / 2.0, ic, if ctx.light() { Color::WHITE } else { Color::BLACK });
    hits.add(pl, Hit::Toggle);
    let nr = Rect::new(pl.right() + gap, pr.y, pr.w, pr.h);
    if ctx.hov(Hit::Next) {
        c.circle(nr.x + nr.w / 2.0, cy, nr.w / 2.0, fg.alpha(0.1));
    }
    c.icon_fill(icons::NEXT, nr.x + 6.0, nr.y + 6.0, side, fg);
    hits.add(nr, Hit::Next);
    nr.right() - x
}

/// A thin bar you can drag. `hit` is recorded a little taller than drawn so it's easy to grab.
pub fn bar(c: &Canvas, ctx: &Ctx, r: Rect, frac: f32, color: Color, hit: Hit, hits: &mut Hits<Hit>) {
    let grow = if ctx.hov(hit) { 1.5 } else { 0.0 };
    let (y, h) = (r.y - grow / 2.0, r.h + grow);
    c.fill(r.x, y, r.w, h, h / 2.0, ctx.fg().alpha(0.16));
    c.fill(r.x, y, r.w * frac.clamp(0.0, 1.0), h, h / 2.0, color);
    hits.add(Rect::new(r.x - 4.0, r.y - 8.0, r.w + 8.0, r.h + 16.0), hit);
}

fn progress(ctx: &Ctx) -> f32 {
    let m = &ctx.st.media;
    if let Some(f) = ctx.seek {
        return f;
    }
    if m.duration > 0.0 { (m.now() / m.duration) as f32 } else { 0.0 }
}

// ------------------------------------------------------------------ resting pills

pub fn pill_music(c: &mut Canvas, ctx: &Ctx, w: f32, h: f32) {
    let st = ctx.st;
    let a = h - 12.0;
    art(c, ctx, 6.0, 6.0, a, 8.0);
    let tx = a + 16.0;
    let mut tw = w - tx - 46.0;
    if st.timer.running() {
        // the timer keeps its place while music plays
        c.text(&st.timer.label(), w - 98.0, 0.0, 52.0, h, 13.0, 700, Align::Right, st.accent());
        tw -= 54.0;
    }
    if st.cfg.bool("show_title_in_pill") {
        let title = &st.media.title;
        let ttw = c.measure(title, 13.0, 600).min(tw);
        c.text(title, tx, 0.0, ttw + 1.0, h, 13.0, 600, Align::Left, ctx.fg());
        if !st.media.artist.is_empty() && ttw + 30.0 < tw {
            c.text(&format!("·  {}", st.media.artist), tx + ttw + 8.0, 0.0, tw - ttw - 8.0, h, 13.0, 500, Align::Left, ctx.sub());
        }
    }
    let (b, col) = bars(st, &ctx.levels, w, h);
    for r in b {
        c.fill(r.x, r.y, r.w, r.h, 1.5, col);
    }
}

/// The dancing bars at the right end of a `w`×`h` pill, and their colour.
pub fn bars(st: &State, levels: &[f32; 4], w: f32, h: f32) -> ([Rect; 4], Color) {
    let bar = |i: usize| {
        let bh = if st.media.playing { 4.0 + 12.0 * levels[i].min(1.0) } else { 3.0 };
        Rect::new(w - 36.0 + i as f32 * 6.0, h / 2.0 - bh / 2.0, 3.0, bh)
    };
    ([bar(0), bar(1), bar(2), bar(3)], if st.art.is_some() { st.art_color } else { st.accent() })
}

pub fn pill_timer(c: &mut Canvas, ctx: &Ctx, w: f32, h: f32) {
    let st = ctx.st;
    let cy = h / 2.0;
    c.ring(22.0, cy, 8.0, 3.0, ctx.fg().alpha(0.18));
    c.arc(22.0, cy, 8.0, 3.0, 1.0 - st.timer.progress(), st.accent());
    c.text(st.timer.name(), 40.0, 0.0, 100.0, h, 13.0, 600, Align::Left, ctx.fg());
    c.text(&st.timer.label(), w - 80.0, 0.0, 64.0, h, 14.0, 700, Align::Right, ctx.fg());
}

/// How loud or bright, in the style chosen in settings.
pub fn level(c: &Canvas, ctx: &Ctx, x0: f32, x1: f32, cy: f32, v: f32, col: Color) {
    let (w, v, back) = (x1 - x0, v.clamp(0.0, 1.0), ctx.fg().alpha(0.16));
    match ctx.st.cfg.str("hud_style") {
        "thin" => {
            c.fill(x0, cy - 1.25, w, 2.5, 1.25, back);
            c.fill(x0, cy - 1.25, w * v, 2.5, 1.25, col);
            c.circle(x0 + (w * v).clamp(4.0, w - 4.0), cy, 4.0, col);
        }
        "segments" => {
            let bw = (w - 9.0 * 4.0) / 10.0;
            for i in 0..10 {
                let x = x0 + i as f32 * (bw + 4.0);
                c.fill(x, cy - 4.0, bw, 8.0, 2.0, back);
                c.fill(x, cy - 4.0, bw * (v * 10.0 - i as f32).clamp(0.0, 1.0), 8.0, 2.0, col);
            }
        }
        "dots" => {
            for i in 0..12 {
                let x = x0 + 3.5 + i as f32 * (w - 7.0) / 11.0;
                let on = (v * 12.0 - i as f32).clamp(0.0, 1.0);
                c.circle(x, cy, 3.0, back);
                c.circle(x, cy, 3.0 + 0.5 * on, col.alpha(on));
            }
        }
        _ => {
            c.fill(x0, cy - 3.0, w, 6.0, 3.0, back);
            c.fill(x0, cy - 3.0, w * v, 6.0, 3.0, col);
        }
    }
}

pub fn pill_volume(c: &mut Canvas, ctx: &Ctx, w: f32, h: f32) {
    let st = ctx.st;
    let cy = h / 2.0;
    c.icon(if st.muted || st.vol == 0 { icons::MUTE } else { icons::SPEAKER }, 14.0, cy - 9.0, 18.0, ctx.fg());
    let (x0, x1) = (44.0, w - 62.0);
    let frac = if st.muted { 0.0 } else { st.vol as f32 / 100.0 };
    level(c, ctx, x0, x1, cy, frac, ctx.fg());
    let label = if st.muted { "Muted".to_string() } else { format!("{}%", st.vol) };
    c.text(&label, w - 58.0, 0.0, 44.0, h, 13.0, 700, Align::Right, ctx.fg());
}

// ------------------------------------------------------------------ Home

pub fn home(c: &mut Canvas, ctx: &Ctx, a: Rect, hits: &mut Hits<Hit>) {
    let st = ctx.st;
    let (fg, sub) = (ctx.fg(), ctx.sub());
    let accent = st.accent();
    let mut x = a.x;

    // music
    if st.media.has {
        if st.cfg.bool("glow") && st.media.playing && st.art.is_some() {
            c.glow(Rect::new(x, a.y, 96.0, 96.0), 18.0, 26.0, st.art_sides, 0.4);
        }
        art(c, ctx, x, a.y, 96.0, 18.0);
        let tx = x + 108.0;
        c.text(&st.media.title, tx, a.y, 128.0, 22.0, 15.0, 700, Align::Left, fg);
        c.text(&st.media.artist, tx, a.y + 22.0, 128.0, 18.0, 12.0, 400, Align::Left, sub);
        bar(c, ctx, Rect::new(tx, a.y + 52.0, 128.0, 3.0), progress(ctx), fg, Hit::Seek, hits);
        controls(c, ctx, tx - 4.0, a.y + 82.0, 34.0, hits);
    } else {
        c.fill(x, a.y, 96.0, 96.0, 18.0, ctx.tile());
        c.icon(icons::MUSIC, x + 36.0, a.y + 36.0, 24.0, sub);
        c.text("Nothing playing", x + 108.0, a.y, 128.0, 22.0, 14.0, 600, Align::Left, fg);
        c.text_wrap("Play something in Spotify, a browser or any media app.", x + 108.0, a.y + 24.0, 128.0, 60.0, 12.0, 400, Align::Left, sub);
    }
    x += 264.0;
    c.fill(x - 14.0, a.y, 1.0, a.h, 0.0, ctx.line());

    // calendar strip
    let t = crate::util::now_local();
    c.text(&format!("{} · {}", WEEKDAYS_LONG[t.weekday as usize % 7], MONTHS[(t.month as usize + 11) % 12]), x, a.y, 196.0, 16.0, 11.0, 600, Align::Left, sub);
    for i in -2i32..=2 {
        let wd = ((t.weekday as i32 + i).rem_euclid(7)) as usize;
        let mut d = t.day as i32 + i;
        let dim = days_in_month(t.year, t.month) as i32;
        let prev_dim = days_in_month(if t.month == 1 { t.year - 1 } else { t.year }, if t.month == 1 { 12 } else { t.month - 1 }) as i32;
        if d < 1 {
            d += prev_dim;
        } else if d > dim {
            d -= dim;
        }
        let cx = x + 18.0 + (i + 2) as f32 * 40.0;
        c.text(WEEKDAYS[wd], cx - 18.0, a.y + 22.0, 36.0, 12.0, 9.0, 600, Align::Center, sub);
        let today = i == 0;
        c.text(&d.to_string(), cx - 18.0, a.y + 34.0, 36.0, 26.0, if today { 20.0 } else { 14.0 }, 700, Align::Center, if today { Color::hex(0x5b8cff) } else { sub.alpha(0.8) });
    }
    c.fill(x, a.y + 70.0, 182.0, 40.0, 10.0, ctx.tile());
    // the next two events, or that there are none
    let now = chrono::Local::now().naive_local();
    let next: Vec<_> = st.events.iter().flatten().filter(|e| e.end > now && e.start.date() == now.date() || e.all_day && e.start <= now && e.end > now).take(2).collect();
    if next.is_empty() {
        c.text(if st.has_calendar() { "No more events today" } else { "Add your calendar in settings" }, x + 12.0, a.y + 70.0, 162.0, 40.0, 12.0, 500, Align::Left, sub);
    }
    for (i, e) in next.iter().enumerate() {
        let y = if next.len() == 1 { a.y + 81.0 } else { a.y + 73.0 + i as f32 * 17.0 };
        let on = !e.all_day && e.start <= now;
        let at = super::widgets::event_time(st, e, now);
        let tw = c.measure(&at, 11.0, 700) + 8.0;
        c.text(&at, x + 12.0, y, tw, 18.0, 11.0, 700, Align::Left, if on { accent } else { Color::hex(0x5b8cff) });
        c.text(&e.title, x + 12.0 + tw, y, 162.0 - tw, 18.0, 12.0, 500, Align::Left, fg);
    }
    x += 210.0;
    c.fill(x - 14.0, a.y, 1.0, a.h, 0.0, ctx.line());

    // reminders, and the focus timer presets underneath
    let colw = a.right() - 106.0 - x - 14.0;
    let rem = &st.reminders.items;
    c.text("REMINDERS", x, a.y, colw, 16.0, 11.0, 600, Align::Left, sub);
    if !rem.is_empty() {
        c.text(&format!("{} upcoming", rem.len()), x, a.y, colw, 16.0, 11.0, 500, Align::Right, sub);
    }
    let mut ry = a.y + 22.0;
    for (i, r) in rem.iter().take(2).enumerate() {
        let when = chrono::TimeZone::timestamp_opt(&chrono::Local, r.when as i64, 0).single();
        let today = chrono::Local::now().date_naive();
        let label = match when {
            Some(t) if t.date_naive() == today => t.format("%H:%M").to_string(),
            Some(t) => t.format("%a %H:%M").to_string(),
            None => String::new(),
        };
        let row = Rect::new(x, ry, colw, 20.0);
        let lw = c.measure(&label, 12.0, 700) + 8.0;
        c.text(&label, x, ry, lw, 20.0, 12.0, 700, Align::Left, accent);
        c.text(&r.what, x + lw, ry, colw - lw - 20.0, 20.0, 12.0, 500, Align::Left, fg);
        if ctx.hov(Hit::DropReminder(i)) {
            c.icon(icons::CLOSE, row.right() - 14.0, ry + 3.0, 14.0, sub);
        }
        hits.add(row, Hit::DropReminder(i));
        ry += 22.0;
    }
    if rem.is_empty() {
        c.text("Nothing coming up", x, ry, colw, 20.0, 12.0, 400, Align::Left, sub);
        ry += 22.0;
    }
    let fr = Rect::new(x, ry + 6.0, colw, 30.0);
    ctx.field.draw(c, fr.x, fr.y, fr.w, fr.h, "20m tea · 19:30 call mum", fg, sub, ctx.tile());
    hits.add(fr, Hit::Field);

    let by = a.bottom() - 30.0;
    if st.timer.running() {
        let r = Rect::new(x, by, colw, 30.0);
        c.fill(r.x, r.y, r.w, r.h, 15.0, accent.alpha(if ctx.hov(Hit::StopTimer) { 0.8 } else { 1.0 }));
        c.text(&format!("{} {}  ·  Stop", st.timer.name(), st.timer.label()), r.x, r.y, r.w, r.h, 12.0, 700, Align::Center, Color::BLACK);
        hits.add(r, Hit::StopTimer);
    } else {
        let presets: Vec<u32> = st.cfg.get("timer_presets").as_array().map(|v| v.iter().filter_map(|n| n.as_u64()).map(|n| n as u32).take(4).collect()).unwrap_or_default();
        let n = presets.len().max(1) as f32;
        let bw = (colw - 6.0 * (n - 1.0)) / n;
        for (i, m) in presets.iter().enumerate() {
            let r = Rect::new(x + i as f32 * (bw + 6.0), by, bw, 30.0);
            c.fill(r.x, r.y, r.w, r.h, 15.0, if ctx.hov(Hit::Preset(*m)) { fg.alpha(0.16) } else { ctx.tile() });
            c.icon(icons::TIMER, r.x + r.w / 2.0 - 22.0, r.y + 8.0, 14.0, sub);
            c.text(&format!("{m}m"), r.x + 14.0, r.y, r.w - 14.0, r.h, 12.0, 700, Align::Center, fg);
            hits.add(r, Hit::Preset(*m));
        }
    }
    x = a.right() - 92.0;
    c.fill(x - 14.0, a.y, 1.0, a.h, 0.0, ctx.line());

    // mirror and system
    let m = Rect::new(x, a.y, 92.0, 92.0);
    c.circle(m.x + 46.0, m.y + 46.0, 46.0, if ctx.hov(Hit::Mirror) { fg.alpha(0.14) } else { ctx.tile() });
    c.icon(icons::CAMERA, m.x + 36.0, m.y + 24.0, 20.0, fg.alpha(0.85));
    c.text("Mirror", m.x, m.y + 50.0, 92.0, 16.0, 11.0, 600, Align::Center, fg.alpha(0.85));
    hits.add(m, Hit::Mirror);
    let s = &st.sys;
    let mut lines = vec![format!("CPU {:.0}%", s.cpu), format!("RAM {:.0}%", s.ram)];
    if let Some((b, ch)) = s.battery {
        lines.push(format!("Battery {b}%{}", if ch { " ⚡" } else { "" }));
    }
    for (i, l) in lines.iter().enumerate() {
        c.text(l, x, a.y + 104.0 + i as f32 * 17.0, 92.0, 16.0, 11.0, 500, Align::Center, sub);
    }
}

// ------------------------------------------------------------------ Music

pub fn music(c: &mut Canvas, ctx: &Ctx, a: Rect, hits: &mut Hits<Hit>) {
    let st = ctx.st;
    let (fg, sub) = (ctx.fg(), ctx.sub());
    let size = a.h - 20.0;
    if st.cfg.bool("glow") && st.media.playing && st.art.is_some() {
        c.glow(Rect::new(a.x, a.y, size, size), 24.0, 34.0, st.art_sides, 0.42);
    }
    art(c, ctx, a.x, a.y, size, 24.0);
    let x = a.x + size + 22.0;
    let w = a.right() - x;
    if !st.media.has {
        c.text("Nothing playing", x, a.y, w, 28.0, 20.0, 700, Align::Left, fg);
        return;
    }
    let tw = c.measure(&st.media.title, 20.0, 700).min(w * 0.7);
    c.text(&st.media.title, x, a.y, tw + 1.0, 28.0, 20.0, 700, Align::Left, fg);
    c.text(&st.media.artist, x + tw + 12.0, a.y + 3.0, w - tw - 12.0, 24.0, 13.0, 400, Align::Left, sub);
    // synced lyrics: the line before and after dim, the current one highlighted
    let ly = &st.lyrics;
    let mid = a.y + 40.0 + (a.h - 40.0 - 74.0) / 2.0;
    if !ly.is_empty() {
        let cur = lyrics::current(ly, st.media.now());
        let line = |i: Option<usize>| i.and_then(|i| ly.get(i)).map(|l| l.1.as_str()).unwrap_or("");
        let hi = if st.art.is_some() { st.art_color } else { st.accent() };
        c.text(line(cur.and_then(|i| i.checked_sub(1))), x, mid - 34.0, w, 22.0, 14.0, 600, Align::Left, sub.alpha(0.7));
        let now_line = match cur {
            Some(_) => line(cur),
            None => "♪",
        };
        c.text(now_line, x, mid - 12.0, w, 26.0, 17.0, 700, Align::Left, hi);
        c.text(line(Some(cur.map(|i| i + 1).unwrap_or(0))), x, mid + 14.0, w, 22.0, 14.0, 600, Align::Left, sub.alpha(0.7));
    } else if !st.media.album.is_empty() {
        c.text(&st.media.album, x, a.y + 30.0, w, 20.0, 12.0, 500, Align::Left, sub);
    }

    let py = a.bottom() - 64.0;
    bar(c, ctx, Rect::new(x, py, w, 4.0), progress(ctx), fg, Hit::Seek, hits);
    let m = &st.media;
    let now = if let Some(f) = ctx.seek { f as f64 * m.duration } else { m.now() };
    if m.duration > 0.0 {
        c.text(&mmss(now), x, py + 6.0, 60.0, 16.0, 11.0, 500, Align::Left, sub);
        c.text(&format!("-{}", mmss(m.duration - now)), x + w - 60.0, py + 6.0, 60.0, 16.0, 11.0, 500, Align::Right, sub);
    }
    let cy = a.bottom() - 18.0;
    controls(c, ctx, x - 4.0, cy, 40.0, hits);
    let vx = x + w - 150.0;
    let mr = Rect::new(vx - 30.0, cy - 12.0, 24.0, 24.0);
    c.icon(if st.muted || st.vol == 0 { icons::MUTE } else { icons::SPEAKER }, mr.x + 3.0, mr.y + 3.0, 18.0, if ctx.hov(Hit::Mute) { fg } else { sub });
    hits.add(mr, Hit::Mute);
    bar(c, ctx, Rect::new(vx, cy - 2.0, 150.0, 4.0), if st.muted { 0.0 } else { st.vol as f32 / 100.0 }, fg, Hit::Volume, hits);
}
