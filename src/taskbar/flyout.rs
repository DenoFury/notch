//! The tray apps behind ^, and the small label shown when pointing at something.
use super::host::Icon;
use super::icons::Icons;
use super::Look;
use crate::app::State;
use crate::ui::{Align, Rect, Surface};
use windows::Win32::Foundation::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const COLS: usize = 5;
const CELL: f32 = 42.0;
const PAD: f32 = 10.0;
const FOOT: f32 = 32.0;
pub const SIZE: f32 = 22.0;

pub struct Flyout {
    pub surf: Surface,
    pub open: bool,
    pub list: Vec<Icon>,
    pub hover: Option<usize>, // list.len() is the line at the bottom
    at: (i32, i32),
}

impl Flyout {
    pub fn new() -> Option<Flyout> {
        Some(Flyout { surf: Surface::new(true, WINDOW_EX_STYLE(0)).ok()?, open: false, list: Vec::new(), hover: None, at: (0, 0) })
    }

    fn size(&self) -> (f32, f32) {
        let rows = self.list.len().div_ceil(COLS).max(1) as f32;
        (COLS as f32 * CELL + 2.0 * PAD, rows * CELL + 2.0 * PAD + FOOT)
    }
    fn cell(&self, i: usize) -> Rect {
        let (w, h) = self.size();
        if i >= self.list.len() {
            return Rect::new(PAD, h - PAD - FOOT + 6.0, w - 2.0 * PAD, FOOT - 4.0);
        }
        // a short last row sits in the middle
        let row = i / COLS;
        let n = (self.list.len() - row * COLS).min(COLS) as f32;
        Rect::new((w - n * CELL) / 2.0 + (i % COLS) as f32 * CELL, PAD + row as f32 * CELL, CELL, CELL)
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<usize> {
        (0..=self.list.len()).find(|i| self.cell(*i).contains(x, y))
    }

    /// Where an icon is on the screen.
    pub fn place(&self, i: usize) -> RECT {
        let (r, k, o) = (self.cell(i), self.surf.scale, self.surf.px);
        RECT { left: o.left + (r.x * k) as i32, top: o.top + (r.y * k) as i32, right: o.left + (r.right() * k) as i32, bottom: o.top + (r.bottom() * k) as i32 }
    }

    pub fn show(&mut self, st: &State, ic: &Icons, at: (i32, i32), scale: f32) {
        self.at = at;
        self.surf.scale = scale;
        self.open = true;
        self.hover = None;
        self.paint(st, ic);
        unsafe {
            let _ = SetForegroundWindow(self.surf.hwnd); // so a click elsewhere closes it
        }
    }

    pub fn hide(&mut self) {
        if self.open {
            self.open = false;
            self.surf.show(false);
        }
    }

    pub fn paint(&mut self, st: &State, ic: &Icons) {
        let ((w, h), k) = (self.size(), self.surf.scale);
        let look = Look::of(st);
        let cells: Vec<Rect> = (0..=self.list.len()).map(|i| self.cell(i)).collect();
        let (list, hover) = (&self.list, self.hover);
        let (x, y) = (self.at.0 - (w * k / 2.0) as i32, self.at.1 - (h * k) as i32);
        self.surf.paint(x, y, w, h, |c| {
            look.panel(c, Rect::new(0.0, 0.0, w, h), 18.0);
            for (i, r) in cells.iter().enumerate() {
                let on = hover == Some(i);
                if on {
                    let r = r.inset(2.0);
                    c.fill(r.x, r.y, r.w, r.h, 10.0, look.fg.alpha(0.1));
                }
                let Some(a) = list.get(i) else {
                    c.fill(PAD + 4.0, r.y - 5.0, w - 2.0 * PAD - 8.0, 1.0, 0.0, look.line);
                    c.text("Windows tray…", r.x, r.y, r.w, r.h, 11.0, 500, Align::Center, if on { look.fg } else { look.sub });
                    continue;
                };
                if !ic.draw(c, &super::tray_key(a), super::px(SIZE, k), r.x + r.w / 2.0, r.y + r.h / 2.0, SIZE, k) && a.px.is_none() {
                    c.text(&a.tip.chars().take(1).collect::<String>(), r.x, r.y, r.w, r.h, 13.0, 600, Align::Center, look.fg);
                }
            }
            if list.is_empty() {
                c.text("Every icon is on the bar", 0.0, PAD, w, CELL, 12.0, 500, Align::Center, look.sub);
            }
        });
    }
}

/// A line or two of text above whatever the pointer is on.
pub struct Tip {
    pub surf: Surface,
    pub on: bool,
}

impl Tip {
    pub fn new() -> Option<Tip> {
        Some(Tip { surf: Surface::new(true, WS_EX_TRANSPARENT).ok()?, on: false })
    }

    pub fn show(&mut self, st: &State, text: &str, at: (i32, i32), scale: f32) {
        let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).take(4).collect();
        if lines.is_empty() {
            return self.hide();
        }
        let look = Look::of(st);
        let w = lines.iter().map(|l| crate::ui::canvas::measure(l, 12.0, 500)).fold(0.0, f32::max).min(320.0) + 25.0;
        // a long name goes on to the next line
        let tall: Vec<f32> = lines.iter().map(|l| crate::ui::canvas::wrapped(l, w - 24.0, 12.0, 500).clamp(17.0, 51.0)).collect();
        let h = tall.iter().sum::<f32>() + 12.0;
        self.surf.scale = scale;
        let s = crate::screens::all().into_iter().find(|s| at.0 >= s.rect.left && at.0 < s.rect.right).unwrap_or_else(crate::screens::primary);
        let pw = (w * scale) as i32;
        let x = (at.0 - pw / 2).clamp(s.rect.left + 6, s.rect.right - pw - 6);
        self.surf.paint(x, at.1 - (h * scale) as i32, w, h, |c| {
            look.panel(c, Rect::new(0.0, 0.0, w, h), 9.0);
            let mut y = 6.0;
            for (i, (l, t)) in lines.iter().zip(&tall).enumerate() {
                let fg = if i == 0 { look.fg } else { look.sub };
                if *t > 17.0 {
                    c.text_wrap(l, 12.0, y, w - 24.0, *t, 12.0, 500, Align::Left, fg);
                } else {
                    c.text(l, 12.0, y, w - 24.0, 17.0, 12.0, 500, Align::Left, fg);
                }
                y += t;
            }
        });
        self.on = true;
        unsafe {
            // the tray popup comes to the front when it opens, so go above it again
            let _ = SetWindowPos(self.surf.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }

    /// The icon being dragged, under the pointer.
    pub fn ghost(&mut self, ic: &Icons, a: &Icon, scale: f32) {
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
        }
        self.surf.scale = scale;
        let half = (17.0 * scale) as i32;
        self.surf.paint(p.x - half, p.y - half, 34.0, 34.0, |c| {
            ic.draw(c, &super::tray_key(a), super::px(SIZE, scale), 17.0, 17.0, SIZE, scale);
        });
        self.on = true;
    }

    pub fn hide(&mut self) {
        if self.on {
            self.on = false;
            self.surf.show(false);
        }
    }
}
