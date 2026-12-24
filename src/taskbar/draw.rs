//! What a bar looks like.
use super::icons::Icons;
use super::wins::Windows;
use super::*;
use crate::ui::{icons as glyph, Align};

impl Bar {
    /// Everything that decides how the part right of the apps looks.
    fn right_side(&self, st: &State, ic: &Icons, net: Net) -> u64 {
        let h = &mut DefaultHasher::new();
        let on = self.hover.filter(|i| self.slots.get(*i).is_some_and(|s| !s.item.grows()));
        (on, net as u8, ic.made, st.cfg.str("surface"), st.cfg.str("accent"), st.art_id, st.art.is_some()).hash(h);
        for s in self.slots.iter().filter(|s| !s.item.grows()) {
            s.w.to_bits().hash(h);
            match &s.item {
                Item::Media => (&st.media.title, &st.media.artist, st.media.playing).hash(h),
                Item::Timer => st.timer.label().hash(h),
                Item::Tray(t) => (t.hwnd, t.uid, t.rev).hash(h),
                Item::Status => (st.vol == 0, st.muted, st.sys.battery).hash(h),
                Item::Clock => clock(st).hash(h),
                _ => {}
            }
        }
        h.finish()
    }

    /// Everything that decides how the bar looks.
    fn picture(&self, right: u64, st: &State, win: &Windows) -> u64 {
        let h = &mut DefaultHasher::new();
        (right, self.w.to_bits(), self.slide.to_bits(), self.hide as u8, st.cfg.bool("taskbar_dock")).hash(h);
        (!st.cfg.bool("taskbar_dock")).then_some(self.hover).hash(h);
        for s in &self.slots {
            if let Item::App(g, _) = &s.item {
                (&g.key, &g.icon, state(g, win)).hash(h);
            }
            s.scale.to_bits().hash(h);
        }
        h.finish().max(1)
    }

    pub(super) fn paint(&mut self, st: &State, win: &Windows, ic: &Icons, net: Net) {
        if self.hide == Hide::Gone {
            return;
        }
        let k = self.surf.scale;
        // always an even number of pixels, so the middle stays the middle
        let pw = ((self.w * k / 2.0).ceil() * 2.0) as i32;
        let (w, h) = (pw as f32 / k, BAR + HEAD);
        let x = self.screen.center_x() - pw / 2;
        let ph = (h * k).ceil() as i32;
        let y = self.screen.rect.bottom - ph - crate::island::dy();
        let look = Look::of(st);
        let top = HEAD + self.slide;
        let body = Rect::new((w - self.w) / 2.0, top, self.w, BAR);
        let mut at = body.x + EDGE;
        for s in &mut self.slots {
            if matches!(s.item, Item::Gap) {
                at = (at * k).round() / k; // from here on everything sits on whole pixels
            }
            s.r = Rect::new(at, top, s.width(), BAR);
            at += s.r.w;
        }
        let right = self.right_side(st, ic, net);
        let new = self.picture(right, st, win);
        if std::mem::replace(&mut self.drawn, new) == new {
            return;
        }
        let bordered = look.bg.r + look.bg.g + look.bg.b > 1.5 || look.bg.a < 1.0;
        let moving = self.slots.iter().any(|s| s.scale != 1.0) || self.w.fract() != 0.0;
        if moving && !bordered && self.slide == 0.0 && self.quick((x, y, pw, ph), &look, right, st, win, ic) {
            return;
        }
        let (slots, hover, away) = (&self.slots, self.hover, self.hide == Hide::Away && self.slide >= BAR);
        self.surf.paint(x, y, w, h, |c| {
            if away {
                // nearly nothing, but enough to feel the pointer at the edge
                return c.fill(body.x, h - 3.0, body.w, 3.0, 0.0, Color::BLACK.alpha(0.006));
            }
            c.fill(body.x, body.y, body.w, BAR + RADIUS, RADIUS, look.bg);
            if bordered {
                c.stroke(body.x + 0.5, body.y + 0.5, body.w - 1.0, BAR + RADIUS, RADIUS, 1.0, look.line);
            }
            for (i, s) in slots.iter().enumerate() {
                draw(c, st, win, ic, &look, s, hover == Some(i), k, net);
            }
        });
        // keep the right part for the next time the icons move
        self.right = None;
        if self.slide == 0.0 && !bordered {
            let r = self.right_box(k);
            self.right = self.surf.raw().and_then(|p| p.take(r.0, r.1, r.2, r.3)).map(|p| (right, p));
        }
    }

    /// The part right of the apps, in pixels: x, y, w, h. It starts below the round corner.
    fn right_box(&self, k: f32) -> (i32, i32, i32, i32) {
        let Some(g) = self.slots.iter().position(|s| matches!(s.item, Item::Gap)) else { return (0, 0, 0, 0) };
        let (a, b) = (self.slots[g].r, self.slots[self.slots.len() - 1].r);
        let y = ((HEAD + 7.0) * k).round() as i32;
        ((a.x * k).round() as i32, y, ((b.right() - a.x) * k).floor() as i32, ((HEAD + BAR) * k).floor() as i32 - y)
    }

    /// A frame while the icons grow or the bar gets wider, without Direct2D. False when it can't.
    fn quick(&mut self, at: (i32, i32, i32, i32), look: &Look, right: u64, st: &State, win: &Windows, ic: &Icons) -> bool {
        let k = self.surf.scale;
        let rest = px(ICON, k);
        let grown = px(ICON * mag(st), k);
        let Some((_, side)) = self.right.as_ref().filter(|r| r.0 == right) else { return false };
        let mut icons = Vec::new();
        for s in &self.slots {
            if let Item::App(g, _) = &s.item {
                match ic.pixels(&g.icon, if s.scale > 1.001 { grown } else { rest }) {
                    Some(p) => icons.push(p),
                    None => return false,
                }
            }
        }
        let (slots, r, w) = (&self.slots, self.right_box(k), self.w);
        self.surf.compose(at.0, at.1, at.2, at.3, |c| {
            c.clear();
            c.fill((at.2 as f32 - w * k) / 2.0, HEAD * k, w * k, (BAR + RADIUS) * k, RADIUS * k, look.bg);
            c.put(side, r.0, r.1);
            let mut n = 0;
            for s in slots.iter().filter(|s| s.item.grows()) {
                for (q, rad, col) in shapes(s, look, win) {
                    c.fill(q.x * k, q.y * k, q.w * k, q.h * k, rad * k, col);
                }
                if matches!(s.item, Item::App(..)) {
                    let (cx, cy, size) = icon_place(s);
                    let p = icons[n];
                    n += 1;
                    let f = size * k / p.w.max(p.h) as f32;
                    let (mut w, mut h) = (p.w as f32 * f, p.h as f32 * f);
                    let (mut x, mut y) = (cx * k - w / 2.0, cy * k - h / 2.0);
                    if s.scale <= 1.001 {
                        (x, y, w, h) = (x.round(), y.round(), p.w as f32, p.h as f32);
                    }
                    c.scaled(p, x, y, w, h);
                }
            }
        });
        true
    }
}

/// Open here, in front, asking for attention.
fn state(g: &Group, win: &Windows) -> (bool, bool, bool) {
    (!g.wins.is_empty(), g.wins.iter().any(|w| w.0 == win.active), g.wins.iter().any(|w| win.flash.contains(&w.0)))
}

/// An app's icon: middle and size. It grows upwards, with a little lift.
fn icon_place(s: &Slot) -> (f32, f32, f32) {
    let (cx, cy) = (s.r.x + s.r.w / 2.0, s.r.y + s.r.h / 2.0);
    let size = ICON * s.scale;
    (cx, cy - 1.0 + ICON / 2.0 - size / 2.0 - 8.0 * (s.scale - 1.0), size)
}

/// The plain shapes of the Start button and the mark under an open app: place, corner, colour.
fn shapes(s: &Slot, look: &Look, win: &Windows) -> Vec<(Rect, f32, Color)> {
    let r = s.r;
    let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    match &s.item {
        Item::Start => {
            let z = 26.0 * s.scale;
            let (g, y) = (z * 0.115, cy + 13.0 - z / 2.0 - 5.0 * (s.scale - 1.0));
            let q = (z - g) / 2.0;
            [(0.0, 0.0), (q + g, 0.0), (0.0, q + g), (q + g, q + g)].map(|(dx, dy)| (Rect::new(cx - z / 2.0 + dx, y - z / 2.0 + dy, q, q), 3.0 * s.scale, look.accent)).to_vec()
        }
        Item::App(g, _) => match state(g, win) {
            (false, ..) => Vec::new(),
            (_, front, calls) => {
                let (w, col) = if front { (14.0, look.accent) } else if calls { (14.0, Color::hex(0xff9f0a)) } else { (4.0, look.fg.alpha(0.55)) };
                vec![(Rect::new(cx - w / 2.0, r.bottom() - 7.0, w, 3.0), 1.5, col)]
            }
        },
        _ => Vec::new(),
    }
}

#[allow(clippy::too_many_arguments)]
fn draw(c: &Canvas, st: &State, win: &Windows, ic: &Icons, look: &Look, s: &Slot, on: bool, k: f32, net: Net) {
    let r = s.r;
    let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    let lit = |pad: f32, v: f32| c.fill(r.x + pad, r.y + v, r.w - 2.0 * pad, r.h - 2.0 * v, 8.0, look.fg.alpha(0.1));
    let snap = |v: f32| (v * k).round() / k;
    for (q, rad, col) in shapes(s, look, win) {
        c.fill(q.x, q.y, q.w, q.h, rad, col);
    }
    match &s.item {
        Item::Start => {}
        Item::App(g, _) => {
            if on && !st.cfg.bool("taskbar_dock") {
                lit(1.0, 6.0);
            }
            let (x, y, size) = icon_place(s);
            let made = if s.scale > 1.001 { px(ICON * mag(st), k) } else { px(ICON, k) };
            if !ic.draw(c, &g.icon, made, x, y, size, k) {
                c.fill(x - size / 2.0, y - size / 2.0, size, size, 9.0, look.fg.alpha(0.1));
                c.text(&first(&g.name), x - size / 2.0, y - size / 2.0, size, size, 15.0, 600, Align::Center, look.fg);
            }
        }
        Item::Gap => c.fill(snap(cx), cy - 13.0, 1.0, 26.0, 0.0, look.fg.alpha(0.2)),
        Item::Media => {
            if on {
                lit(-1.0, 8.0);
            }
            let x = snap(r.x + 4.0);
            match &st.art {
                Some(a) => c.image(a, x, cy - 15.0, 30.0, 30.0, 7.0, if on { 0.5 } else { 1.0 }),
                None => c.icon(glyph::MUSIC, x + 6.0, cy - 9.0, 18.0, look.accent),
            }
            if on && st.art.is_some() {
                c.icon_fill(if st.media.playing { glyph::PAUSE } else { glyph::PLAY }, x + 7.0, cy - 8.0, 16.0, Color::WHITE);
            }
            c.text(&st.media.title, x + 38.0, cy - 16.0, r.w - 46.0, 17.0, 12.0, 600, Align::Left, look.fg);
            c.text(&st.media.artist, x + 38.0, cy, r.w - 46.0, 15.0, 11.0, 500, Align::Left, look.sub);
        }
        Item::Timer => {
            c.icon(glyph::TIMER, r.x + 2.0, cy - 8.0, 16.0, look.accent);
            c.text(&st.timer.label(), r.x + 21.0, cy - 10.0, r.w - 22.0, 20.0, 13.0, 600, Align::Left, look.fg);
        }
        Item::Tray(t) => {
            if on {
                lit(1.0, 13.0);
            }
            if !ic.draw(c, &tray_key(t), px(TRAY, k), cx, cy, TRAY, k) && t.px.is_none() {
                c.text(&first(&t.tip), r.x, cy - 10.0, r.w, 20.0, 13.0, 600, Align::Center, look.fg);
            }
        }
        Item::More => {
            if on {
                lit(0.0, 13.0);
            }
            c.icon(glyph::CHEVRON_UP, cx - 8.0, cy - 8.0, 16.0, if on { look.fg } else { look.sub });
        }
        Item::Status => {
            if on {
                lit(0.0, 13.0);
            }
            let x = r.x + 7.0;
            let icon = if net == Net::Cable { glyph::GLOBE } else { glyph::WIFI };
            c.icon(icon, x, cy - 8.5, 17.0, look.fg.alpha(if net == Net::Off { 0.35 } else { 0.95 }));
            c.icon(if st.muted || st.vol == 0 { glyph::MUTE } else { glyph::SPEAKER }, x + 24.0, cy - 8.0, 16.0, look.fg.alpha(0.95));
            if let Some((p, plugged)) = st.sys.battery {
                let (x, w, h) = (x + 49.0, 20.0, 10.0);
                c.stroke(x, cy - h / 2.0, w, h, 3.0, 1.2, look.fg.alpha(0.6));
                c.fill(x + w + 1.2, cy - 2.0, 1.6, 4.0, 0.8, look.fg.alpha(0.6));
                let col = if plugged { Color::hex(0x30d158) } else if p <= 20 { Color::hex(0xff453a) } else { look.fg };
                c.fill(x + 2.0, cy - h / 2.0 + 2.0, ((w - 4.0) * p as f32 / 100.0).max(1.5), h - 4.0, 1.5, col);
                c.text(&format!("{p}%"), x + w + 6.0, cy - 9.0, 40.0, 18.0, 12.0, 500, Align::Left, look.fg.alpha(0.9));
            }
        }
        Item::Clock => {
            if on {
                lit(0.0, 8.0);
            }
            let (time, date) = clock(st);
            c.text(&time, r.x, cy - 17.0, r.w - 8.0, 18.0, 13.0, 700, Align::Right, look.fg);
            c.text(&date, r.x, cy + 1.0, r.w - 8.0, 15.0, 11.0, 500, Align::Right, look.sub);
        }
        Item::Desktop => {
            let h = if on { 26.0 } else { 20.0 };
            c.fill(snap(cx + 1.0), cy - h / 2.0, 1.5, h, 0.75, look.fg.alpha(if on { 0.7 } else { 0.25 }));
        }
    }
}

fn first(s: &str) -> String {
    s.chars().take(1).collect()
}
