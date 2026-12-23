//! Live pictures of an app's windows above the bar, drawn by Windows itself.
use super::icons::Icons;
use super::wins::{title, Group};
use crate::app::State;
use crate::screens::Screen;
use crate::ui::{icons, Align, Color, Rect, Surface};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const W: f32 = 236.0;
const H: f32 = 150.0;
const TITLE: f32 = 32.0;
const PAD: f32 = 8.0;
const MOST: usize = 6;

pub struct Preview {
    pub surf: Surface,
    pub group: Group,
    thumbs: Vec<isize>,
    pub hover: Option<(usize, bool)>, // tile, on its close button
    at: (i32, i32),                   // middle and bottom, in pixels
    screen: Screen,
}

fn tile(i: usize) -> Rect {
    Rect::new(PAD + i as f32 * (W + PAD), PAD, W, TITLE + H)
}
fn cross(i: usize) -> Rect {
    let t = tile(i);
    Rect::new(t.right() - 28.0, t.y + 5.0, 22.0, 22.0)
}

impl Preview {
    pub fn new() -> Option<Preview> {
        let surf = Surface::new(true, WINDOW_EX_STYLE(0)).ok()?;
        Some(Preview { surf, group: Group::default(), thumbs: Vec::new(), hover: None, at: (0, 0), screen: crate::screens::primary() })
    }

    pub fn open(&self) -> bool {
        !self.group.wins.is_empty()
    }

    pub fn show(&mut self, st: &State, ic: &Icons, g: Group, at: (i32, i32), screen: Screen, scale: f32) {
        self.hide();
        self.group = g;
        self.group.wins.truncate(MOST);
        self.at = at;
        self.screen = screen;
        self.surf.scale = scale;
        self.paint(st, ic);
        for (i, w) in self.group.wins.iter().enumerate() {
            unsafe {
                let Ok(t) = DwmRegisterThumbnail(self.surf.hwnd, HWND(w.0 as _)) else { continue };
                self.thumbs.push(t);
                let size = DwmQueryThumbnailSourceSize(t).unwrap_or_default();
                let r = tile(i);
                let area = Rect::new(r.x + 6.0, r.y + TITLE, r.w - 12.0, H - 6.0);
                let (aw, ah) = (area.w * scale, area.h * scale);
                let k = if size.cx > 0 && size.cy > 0 { (aw / size.cx as f32).min(ah / size.cy as f32).min(1.0) } else { 1.0 };
                let (w, h) = if size.cx > 0 { (size.cx as f32 * k, size.cy as f32 * k) } else { (aw, ah) };
                let (x, y) = (area.x * scale + (aw - w) / 2.0, area.y * scale + (ah - h) / 2.0);
                let p = DWM_THUMBNAIL_PROPERTIES {
                    dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_OPACITY | DWM_TNP_VISIBLE,
                    rcDestination: RECT { left: x as i32, top: y as i32, right: (x + w) as i32, bottom: (y + h) as i32 },
                    opacity: 255,
                    fVisible: true.into(),
                    ..Default::default()
                };
                let _ = DwmUpdateThumbnailProperties(t, &p);
            }
        }
    }

    pub fn hide(&mut self) {
        for t in self.thumbs.drain(..) {
            unsafe {
                let _ = DwmUnregisterThumbnail(t);
            }
        }
        if self.open() {
            self.group.wins.clear();
            self.surf.show(false);
        }
        self.hover = None;
    }

    pub fn paint(&mut self, st: &State, ic: &Icons) {
        let n = self.group.wins.len() as f32;
        let (w, h) = (n * (W + PAD) + PAD, TITLE + H + 2.0 * PAD);
        let k = self.surf.scale;
        let (pw, ph) = ((w * k) as i32, (h * k) as i32);
        let x = (self.at.0 - pw / 2).clamp(self.screen.rect.left + 8, (self.screen.rect.right - pw - 8).max(self.screen.rect.left + 8));
        let look = super::Look::of(st);
        let (g, hover) = (&self.group, self.hover);
        self.surf.paint(x, self.at.1 - ph, w, h, |c| {
            look.panel(c, Rect::new(0.0, 0.0, w, h), 16.0);
            for (i, win) in g.wins.iter().enumerate() {
                let (t, x) = (tile(i), cross(i));
                let on = hover.filter(|h| h.0 == i);
                if on.is_some() {
                    c.fill(t.x, t.y, t.w, t.h, 10.0, look.fg.alpha(0.09));
                }
                ic.draw(c, &g.icon, super::px(16.0, k), t.x + 16.0, t.y + TITLE / 2.0, 16.0, k);
                c.text(&title(HWND(win.0 as _)), t.x + 30.0, t.y, t.w - 62.0, TITLE, 12.0, 600, Align::Left, look.fg);
                if let Some((_, close)) = on {
                    c.fill(x.x, x.y, x.w, x.h, 7.0, if close { Color::hex(0xc42b1c) } else { look.fg.alpha(0.12) });
                    c.icon(icons::CLOSE, x.x + 5.0, x.y + 5.0, 12.0, if close { Color::WHITE } else { look.fg });
                }
                if unsafe { IsIconic(HWND(win.0 as _)) }.as_bool() {
                    c.text("Minimised", t.x, t.y + TITLE, t.w, H - 6.0, 12.0, 400, Align::Center, look.sub);
                }
            }
        });
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<(usize, bool)> {
        (0..self.group.wins.len()).find(|i| tile(*i).contains(x, y)).map(|i| (i, cross(i).contains(x, y)))
    }
}
