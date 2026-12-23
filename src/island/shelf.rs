//! The Shelf tab: files on the left, clipboard history and snippets on the right.
use super::tabs::Ctx;
use super::Hit;
use crate::app::State;
use crate::services::clipboard::Clip;
use crate::services::shelf::name;
use crate::ui::{icons, Align, Canvas, Color, Hits, Rect};

pub const CLIP_TABS: [&str; 4] = ["All", "Images", "Text", "Snippets"];
const ALL: u8 = 0;
const IMAGES: u8 = 1;
pub const SNIPPETS: u8 = 3;

const FILES_W: f32 = 300.0;
const FILE_H: f32 = 84.0; // tile + gap
const IMG_H: f32 = 90.0;
const ROW_H: f32 = 36.0;
const FILES_TOP: f32 = 24.0;
const CLIPS_TOP: f32 = 34.0;
const PURPLE: Color = Color::hex(0xb9a6ff);

/// Which history entries a filter and search show: (pictures, texts), as indexes.
fn shown(st: &State, tab: u8, query: &str) -> (Vec<usize>, Vec<usize>) {
    let q = query.trim().to_lowercase();
    let all = |f: &dyn Fn(&Clip) -> bool| st.clips.items.iter().enumerate().filter(|(_, c)| f(c)).map(|(i, _)| i).collect::<Vec<_>>();
    let pics = if tab == IMAGES || (tab == ALL && q.is_empty()) { all(&|c| !c.image.is_empty()) } else { Vec::new() };
    let mut texts = if tab == IMAGES { Vec::new() } else { all(&|c| c.image.is_empty() && (q.is_empty() || c.text.to_lowercase().contains(&q))) };
    texts.sort_by_key(|i| !st.clips.items[*i].pinned); // pinned first, otherwise newest first
    (if tab == ALL { pics.into_iter().take(4).collect() } else { pics }, texts)
}

fn snippets(st: &State) -> usize {
    st.snippets.items.len()
}

/// How far the two lists can scroll.
pub fn scroll_max(st: &State, h: f32, tab: u8, query: &str) -> (f32, f32) {
    let files = st.shelf.items.len().div_ceil(3) as f32 * FILE_H - 8.0;
    let clips = if tab == SNIPPETS {
        ROW_H + snippets(st) as f32 * ROW_H - 6.0
    } else {
        let (p, t) = shown(st, tab, query);
        p.len().div_ceil(4) as f32 * IMG_H + t.len() as f32 * ROW_H - 6.0
    };
    ((files - (h - FILES_TOP)).max(0.0), (clips - (h - CLIPS_TOP)).max(0.0))
}

/// The pictures this tab needs.
pub fn wanted(st: &State) -> Vec<String> {
    let files = st.shelf.items.iter().map(|i| format!("f:{}", i.0));
    let clips = st.clips.items.iter().filter(|c| !c.image.is_empty()).map(|c| format!("c:{}", c.image));
    files.chain(clips).collect()
}

fn ago(t: f64) -> String {
    let s = (crate::services::reminders::now() - t).max(0.0) as u64;
    match s {
        0..60 => "now".into(),
        60..3600 => format!("{}m", s / 60),
        3600..86400 => format!("{}h", s / 3600),
        _ => format!("{}d", s / 86400),
    }
}

/// Only the part of `r` that's visible inside the scrolled `view` can be clicked.
fn add(hits: &mut Hits<Hit>, view: Rect, r: Rect, h: Hit) {
    let (top, bottom) = (r.y.max(view.y), r.bottom().min(view.bottom()));
    if bottom > top {
        hits.add(Rect::new(r.x, top, r.w, bottom - top), h);
    }
}

fn icon_button(c: &Canvas, ctx: &Ctx, icon: &'static str, r: Rect, h: Hit, col: Color, hits: &mut Hits<Hit>) {
    if ctx.hov(h) {
        c.fill(r.x, r.y, r.w, r.h, 7.0, ctx.fg().alpha(0.12));
    }
    c.icon(icon, r.x + r.w / 2.0 - 7.0, r.y + r.h / 2.0 - 7.0, 14.0, if ctx.hov(h) { ctx.fg() } else { col });
    hits.add(r, h);
}

pub fn draw(c: &mut Canvas, ctx: &Ctx, a: Rect, hits: &mut Hits<Hit>) {
    files(c, ctx, Rect::new(a.x, a.y, FILES_W, a.h), hits);
    c.fill(a.x + FILES_W + 16.0, a.y, 1.0, a.h, 0.0, ctx.line());
    let x = a.x + FILES_W + 33.0;
    clips(c, ctx, Rect::new(x, a.y, a.right() - x, a.h), hits);
}

fn files(c: &mut Canvas, ctx: &Ctx, a: Rect, hits: &mut Hits<Hit>) {
    let st = ctx.st;
    let (fg, sub) = (ctx.fg(), ctx.sub());
    let items = &st.shelf.items;
    c.text("FILES · drop on the island", a.x, a.y, a.w - 90.0, 16.0, 11.0, 600, Align::Left, sub);
    let mut rx = a.right() - 22.0;
    if !items.is_empty() {
        icon_button(c, ctx, icons::TRASH, Rect::new(rx, a.y - 3.0, 22.0, 22.0), Hit::ShelfClear, sub, hits);
        rx -= 24.0;
    }
    icon_button(c, ctx, icons::PLUS, Rect::new(rx, a.y - 3.0, 22.0, 22.0), Hit::ShelfAdd, sub, hits);
    if !items.is_empty() {
        c.text(&items.len().to_string(), rx - 36.0, a.y, 30.0, 16.0, 11.0, 600, Align::Right, sub);
    }

    let view = Rect::new(a.x, a.y + FILES_TOP, a.w, a.h - FILES_TOP);
    let accent = st.accent();
    if ctx.dropping {
        c.fill(view.x, view.y, view.w, view.h, 14.0, accent.alpha(0.12));
        c.stroke(view.x + 1.0, view.y + 1.0, view.w - 2.0, view.h - 2.0, 14.0, 1.5, accent);
        c.icon(icons::DOWNLOAD, view.x + view.w / 2.0 - 12.0, view.y + view.h / 2.0 - 26.0, 24.0, accent);
        c.text("Drop to keep it here", view.x, view.y + view.h / 2.0 + 4.0, view.w, 20.0, 13.0, 600, Align::Center, fg);
        return;
    }
    if items.is_empty() {
        c.fill(view.x, view.y, view.w, view.h, 14.0, ctx.tile().alpha(0.04));
        c.icon(icons::TRAY, view.x + view.w / 2.0 - 12.0, view.y + 44.0, 24.0, sub);
        c.text_wrap("Drop files on the island to keep them here. Screenshots land here too.", view.x + 40.0, view.y + 78.0, view.w - 80.0, 40.0, 12.0, 400, Align::Center, sub);
        return;
    }
    c.clip(view.x, view.y, view.w, view.h);
    let tw = (a.w - 16.0) / 3.0;
    for (i, (path, _)) in items.iter().enumerate() {
        let r = Rect::new(a.x + (i % 3) as f32 * (tw + 8.0), view.y + (i / 3) as f32 * FILE_H - ctx.scroll.0, tw, FILE_H - 8.0);
        if r.bottom() < view.y || r.y > view.bottom() {
            continue;
        }
        let over = ctx.hov(Hit::File(i)) || ctx.hov(Hit::FileDrop(i));
        c.fill(r.x, r.y, r.w, r.h, 12.0, fg.alpha(if over { 0.13 } else { 0.07 }));
        let (ix, iy) = (r.x + r.w / 2.0 - 18.0, r.y + 9.0);
        match st.thumbs.get(&format!("f:{path}")) {
            Some(Some(img)) => c.image(img, ix, iy, 36.0, 36.0, 6.0, 1.0),
            _ => c.icon(icons::FILE, ix + 6.0, iy + 6.0, 24.0, sub),
        }
        c.text(&name(path), r.x + 6.0, r.y + 51.0, r.w - 12.0, 16.0, 10.0, 500, Align::Center, fg.alpha(0.85));
        add(hits, view, r, Hit::File(i));
        if over {
            let x = Rect::new(r.right() - 22.0, r.y + 4.0, 18.0, 18.0);
            c.circle(x.x + 9.0, x.y + 9.0, 9.0, if ctx.hov(Hit::FileDrop(i)) { fg.alpha(0.3) } else { fg.alpha(0.14) });
            c.icon(icons::CLOSE, x.x + 4.0, x.y + 4.0, 10.0, fg);
            add(hits, view, x, Hit::FileDrop(i));
        }
    }
    c.pop_clip();
}

fn clips(c: &mut Canvas, ctx: &Ctx, a: Rect, hits: &mut Hits<Hit>) {
    let st = ctx.st;
    let (fg, sub, accent) = (ctx.fg(), ctx.sub(), st.accent());
    let tab = ctx.clip_tab;

    // filter, search, clear
    let mut x = a.x;
    for (i, label) in CLIP_TABS.iter().enumerate() {
        let i = i as u8;
        let w = c.measure(label, 12.0, 600) + 22.0;
        let r = Rect::new(x, a.y, w, 26.0);
        if tab == i || ctx.hov(Hit::ClipTab(i)) {
            c.fill(r.x, r.y, r.w, r.h, 13.0, fg.alpha(if tab == i { 0.16 } else { 0.07 }));
        }
        c.text(label, r.x, r.y, r.w, r.h, 12.0, 600, Align::Center, if tab == i { fg } else { sub });
        hits.add(r, Hit::ClipTab(i));
        x += w + 4.0;
    }
    if tab != SNIPPETS {
        let mut rx = a.right() - 24.0;
        if st.clips.items.iter().any(|c| !c.pinned) {
            icon_button(c, ctx, icons::TRASH, Rect::new(rx, a.y + 1.0, 24.0, 24.0), Hit::ClipClear, sub, hits);
            rx -= 26.0;
        }
        if tab != IMAGES && (ctx.clip_field.focused || !ctx.clip_field.text.is_empty()) {
            let r = Rect::new(x + 6.0, a.y, rx + 24.0 - x - 6.0, 26.0);
            ctx.clip_field.draw(c, r.x, r.y, r.w, r.h, "Search", fg, sub, ctx.tile());
            hits.add(r, Hit::ClipField);
        } else {
            if tab != IMAGES {
                icon_button(c, ctx, icons::SEARCH, Rect::new(rx, a.y + 1.0, 24.0, 24.0), Hit::ClipField, sub, hits);
                rx -= 4.0;
            } else {
                rx += 20.0;
            }
            c.icon(icons::LOCK, rx - 118.0, a.y + 7.5, 11.0, sub);
            c.text("encrypted on this PC", rx - 104.0, a.y, 104.0, 26.0, 10.5, 500, Align::Left, sub);
        }
    }

    let view = Rect::new(a.x, a.y + CLIPS_TOP, a.w, a.h - CLIPS_TOP);
    let mut y = view.y - ctx.scroll.1;
    c.clip(view.x, view.y, view.w, view.h);

    if tab == SNIPPETS {
        let f = Rect::new(a.x, y, a.w, 30.0);
        ctx.clip_field.draw(c, f.x, f.y, f.w, f.h, "Type a text you use often and press Enter", fg, sub, ctx.tile());
        add(hits, view, f, Hit::ClipField);
        y += ROW_H;
        for (i, (t, _)) in st.snippets.items.iter().enumerate() {
            let r = Rect::new(a.x, y, a.w, 30.0);
            y += ROW_H;
            let over = ctx.hov(Hit::Snip(i)) || ctx.hov(Hit::SnipDrop(i));
            let tag = if st.copied.as_deref() == Some(t) { ("COPIED", accent) } else { ("SNIPPET", PURPLE) };
            row(c, ctx, view, r, t, tag, over, Hit::Snip(i), &[(icons::TRASH, Hit::SnipDrop(i), sub)], hits);
        }
        if st.snippets.items.is_empty() {
            c.text("No snippets yet. Type one above, or star a text in the history.", a.x, y, a.w, 30.0, 12.0, 400, Align::Left, sub);
        }
        c.pop_clip();
        return;
    }

    let (pics, texts) = shown(st, tab, &ctx.clip_field.text);
    let w = (a.w - 24.0) / 4.0;
    for (n, &i) in pics.iter().enumerate() {
        let clip = &st.clips.items[i];
        let r = Rect::new(a.x + (n % 4) as f32 * (w + 8.0), y + (n / 4) as f32 * IMG_H, w, IMG_H - 8.0);
        if r.bottom() < view.y || r.y > view.bottom() {
            continue;
        }
        let over = [Hit::Clip(i), Hit::ClipPin(i), Hit::ClipDrop(i)].iter().any(|h| ctx.hov(*h));
        c.fill(r.x, r.y, r.w, r.h, 10.0, fg.alpha(if over { 0.13 } else { 0.07 }));
        let p = Rect::new(r.x + 5.0, r.y + 5.0, r.w - 10.0, 57.0);
        match st.thumbs.get(&format!("c:{}", clip.image)) {
            Some(Some(img)) => c.image(img, p.x, p.y, p.w, p.h, 7.0, 1.0),
            _ => c.icon(icons::IMAGE, p.x + p.w / 2.0 - 10.0, p.y + p.h / 2.0 - 10.0, 20.0, sub),
        }
        let (label, col) = if st.copied.as_deref() == Some(&clip.image) { ("Copied".to_string(), accent) } else { (format!("{}×{} · {}", clip.w, clip.h, ago(clip.time)), fg.alpha(0.8)) };
        c.text(&label, p.x, p.bottom() + 2.0, p.w, 15.0, 10.0, 500, Align::Left, col);
        add(hits, view, r, Hit::Clip(i));
        let mut bx = p.right() - 23.0;
        for (icon, h, on) in [(icons::PIN, Hit::ClipPin(i), clip.pinned), (icons::TRASH, Hit::ClipDrop(i), false)] {
            if over || on {
                let b = Rect::new(bx, p.y + 3.0, 20.0, 20.0);
                c.circle(b.x + 10.0, b.y + 10.0, 10.0, Color::BLACK.alpha(if ctx.hov(h) { 0.9 } else { 0.65 }));
                c.icon(icon, b.x + 4.5, b.y + 4.5, 11.0, if on { accent } else { Color::WHITE });
                add(hits, view, b, h);
            }
            bx -= 23.0;
        }
    }
    y += pics.len().div_ceil(4) as f32 * IMG_H;

    for &i in &texts {
        let clip = &st.clips.items[i];
        let r = Rect::new(a.x, y, a.w, 30.0);
        y += ROW_H;
        if r.bottom() < view.y || r.y > view.bottom() {
            continue;
        }
        let over = [Hit::Clip(i), Hit::ClipPin(i), Hit::ClipStar(i), Hit::ClipDrop(i)].iter().any(|h| ctx.hov(*h));
        let time = ago(clip.time);
        let tag = if st.copied.as_deref() == Some(&clip.text) {
            ("COPIED", accent)
        } else if clip.pinned {
            ("PINNED", accent)
        } else {
            (time.as_str(), sub)
        };
        let star = if st.snippets.has(&clip.text) { PURPLE } else { sub };
        let pin = if clip.pinned { accent } else { sub };
        row(c, ctx, view, r, &clip.text, tag, over, Hit::Clip(i), &[(icons::TRASH, Hit::ClipDrop(i), sub), (icons::PIN, Hit::ClipPin(i), pin), (icons::STAR, Hit::ClipStar(i), star)], hits);
    }
    if pics.is_empty() && texts.is_empty() {
        let msg = if !ctx.clip_field.text.trim().is_empty() {
            "Nothing found."
        } else if !st.cfg.bool("clipboard") {
            "Clipboard history is turned off."
        } else if tab == IMAGES {
            "Pictures you copy will show up here."
        } else {
            "What you copy will show up here."
        };
        c.text(msg, a.x, y, a.w, 30.0, 12.0, 400, Align::Left, sub);
    }
    c.pop_clip();
}

/// One text entry: its first words, then a tag, or buttons while the pointer is on it.
fn row(c: &Canvas, ctx: &Ctx, view: Rect, r: Rect, text: &str, tag: (&str, Color), over: bool, hit: Hit, buttons: &[(&'static str, Hit, Color)], hits: &mut Hits<Hit>) {
    let fg = ctx.fg();
    c.fill(r.x, r.y, r.w, r.h, 9.0, fg.alpha(if over { 0.13 } else { 0.07 }));
    add(hits, view, r, hit);
    let mut right = r.right() - 10.0;
    if over && tag.0 != "COPIED" {
        right += 4.0;
        for (icon, h, col) in buttons {
            let b = Rect::new(right - 22.0, r.y + 4.0, 22.0, 22.0);
            if ctx.hov(*h) {
                c.fill(b.x, b.y, b.w, b.h, 7.0, fg.alpha(0.14));
            }
            c.icon(icon, b.x + 4.5, b.y + 4.5, 13.0, *col);
            add(hits, view, b, *h);
            right -= 24.0;
        }
    } else {
        let w = c.measure(tag.0, 10.0, 700) + 1.0;
        c.text(tag.0, right - w, r.y, w, r.h, 10.0, 700, Align::Right, tag.1);
        right -= w;
    }
    let line: String = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(160).collect();
    c.text(&line, r.x + 10.0, r.y, right - r.x - 18.0, r.h, 12.0, 400, Align::Left, fg);
}
