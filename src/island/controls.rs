//! The Controls tab: sliders, switches, screenshots and app slots.
use super::tabs::{bar, Ctx};
use super::Hit;
use crate::app::State;
use crate::ui::{icons, Align, Canvas, Color, Hits, Rect};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Switch {
    Wifi,
    Bluetooth,
    Night,
    Mute,
    Mic,
    Dnd,
}

pub fn slots(st: &State) -> Vec<Option<String>> {
    let mut v: Vec<Option<String>> = st.cfg.get("launcher_slots").as_array().map(|a| a.iter().map(|p| p.as_str().filter(|s| !s.is_empty()).map(String::from)).collect()).unwrap_or_default();
    v.resize(6, None);
    v
}

pub fn wanted(st: &State) -> Vec<String> {
    slots(st).into_iter().flatten().map(|p| format!("f:{p}")).collect()
}

pub fn draw(c: &mut Canvas, ctx: &Ctx, a: Rect, hits: &mut Hits<Hit>) {
    let st = ctx.st;
    let (fg, sub) = (ctx.fg(), ctx.sub());

    // sliders
    let half = (a.w - 24.0) / 2.0;
    let vol = if st.muted { 0.0 } else { st.vol as f32 / 100.0 };
    for (label, x, value, hit) in [("Volume", a.x, Some(vol), Hit::Volume), ("Brightness", a.x + half + 24.0, st.bright.map(|b| b as f32 / 100.0), Hit::Bright)] {
        c.text(label, x, a.y, 76.0, 20.0, 12.0, 500, Align::Left, sub);
        let r = Rect::new(x + 80.0, a.y + 7.0, half - 80.0 - 44.0, 6.0);
        match value {
            Some(v) => {
                bar(c, ctx, r, v, fg, hit, hits);
                c.text(&format!("{:.0}%", v * 100.0), x + half - 40.0, a.y, 40.0, 20.0, 12.0, 600, Align::Right, fg);
            }
            None => c.text(if st.known.1 { "This screen can't be set from Windows" } else { "Looking…" }, r.x, a.y, half - 80.0, 20.0, 12.0, 400, Align::Left, sub.alpha(0.7)),
        }
    }

    // switches
    let q = &st.quick;
    let on_off = |v: Option<bool>| match v {
        Some(true) => "On".to_string(),
        Some(false) => "Off".to_string(),
        None => if st.known.0 { "Not found" } else { "…" }.to_string(),
    };
    let (from, to) = (st.cfg.str("dnd_from"), st.cfg.str("dnd_to"));
    let hours = st.cfg.bool("dnd_schedule");
    let dnd = if let Some(to) = st.dnd_until() {
        format!("Until {to}")
    } else if st.dnd() {
        "On".into()
    } else if hours {
        format!("Auto {from}–{to}")
    } else {
        "Off".into()
    };
    let wifi = if q.wifi == Some(true) && !q.wifi_name.is_empty() { q.wifi_name.clone() } else { on_off(q.wifi) };
    let all = [
        (Switch::Wifi, "Wi-Fi", wifi, q.wifi),
        (Switch::Bluetooth, "Bluetooth", on_off(q.bluetooth), q.bluetooth),
        (Switch::Night, "Night light", on_off(q.night), q.night),
        (Switch::Mute, "Mute", on_off(Some(st.muted)), Some(st.muted)),
        (Switch::Mic, "Mic off", on_off(q.mic_muted), q.mic_muted),
        (Switch::Dnd, "Do not disturb", dnd, Some(st.dnd())),
    ];
    let w = (a.w - 40.0) / 6.0;
    for (i, (s, label, under, on)) in all.into_iter().enumerate() {
        let r = Rect::new(a.x + i as f32 * (w + 8.0), a.y + 34.0, w, 58.0);
        let hit = Hit::Switch(s);
        let lit = on == Some(true);
        let col = if s == Switch::Dnd { Color::hex(0x8e7cff) } else { st.accent() };
        c.fill(r.x, r.y, r.w, r.h, 14.0, if lit { col.alpha(if ctx.hov(hit) { 0.88 } else { 1.0 }) } else { fg.alpha(if ctx.hov(hit) && on.is_some() { 0.17 } else { 0.1 }) });
        let ink = if lit { Color::BLACK } else if on.is_some() { fg } else { sub };
        c.text(label, r.x + 12.0, r.y + 11.0, r.w - 18.0, 18.0, 12.0, 700, Align::Left, ink);
        c.text(&under, r.x + 12.0, r.y + 29.0, r.w - 18.0, 16.0, 10.0, 500, Align::Left, ink.alpha(0.8));
        if on.is_some() {
            hits.add(r, hit);
        }
    }

    // screenshots
    let y = a.y + 106.0;
    let mut x = a.x;
    for (icon, label, hit) in [(icons::SCREENSHOT, "Screenshot", Hit::Shot(false)), (icons::GRID, "All screens", Hit::Shot(true)), (icons::SCISSORS, "Snip", Hit::Snipping), (icons::RECORD, if st.rec.is_some() { "Stop" } else { "Record" }, Hit::Record)] {
        let w = c.measure(label, 12.0, 600) + 46.0;
        let r = Rect::new(x, y, w, 34.0);
        c.fill(r.x, r.y, r.w, r.h, 17.0, fg.alpha(if ctx.hov(hit) { 0.17 } else { 0.1 }));
        c.icon(icon, r.x + 13.0, r.y + 10.0, 14.0, fg);
        c.text(label, r.x + 33.0, r.y, w - 40.0, r.h, 12.0, 600, Align::Left, fg);
        hits.add(r, hit);
        x += w + 8.0;
    }

    // app slots: the filled ones, then a + for the next
    let s = slots(st);
    let free = s.iter().position(|p| p.is_none());
    let show: Vec<usize> = (0..6).filter(|i| s[*i].is_some()).chain(free).collect();
    let mut x = a.right() - show.len() as f32 * 42.0 + 8.0;
    c.text("Apps", x - 48.0, y, 40.0, 34.0, 11.0, 500, Align::Right, sub);
    for i in show {
        let r = Rect::new(x, y, 34.0, 34.0);
        let hit = Hit::Slot(i);
        c.fill(r.x, r.y, r.w, r.h, 10.0, fg.alpha(if ctx.hov(hit) { 0.17 } else { 0.1 }));
        match &s[i] {
            Some(p) => match st.thumbs.get(&format!("f:{p}")) {
                Some(Some(img)) => c.image(img, r.x + 4.0, r.y + 4.0, 26.0, 26.0, 5.0, 1.0),
                _ => c.icon(icons::FILE, r.x + 9.0, r.y + 9.0, 16.0, sub),
            },
            None => c.icon(icons::PLUS, r.x + 9.0, r.y + 9.0, 16.0, sub),
        }
        hits.add(r, hit);
        x += 42.0;
    }

    if hours {
        c.text(&format!("Do not disturb turns on by itself from {from} to {to}."), a.x, a.y + 156.0, a.w, 18.0, 11.0, 500, Align::Left, sub);
    }
}
