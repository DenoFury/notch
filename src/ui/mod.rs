pub mod anim;
pub mod canvas;
pub mod edit;
pub mod frames;
pub mod icons;
pub mod input;
pub mod raw;
pub mod surface;

pub use anim::Spring;
pub use frames::{Frames, Pace};
pub use canvas::{Align, Canvas, Color, Image};
pub use input::TextField;
pub use raw::Raw;
pub use surface::Surface;

/// A clickable/hoverable area recorded while painting, in surface DIPs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && py >= self.y && px < self.x + self.w && py < self.y + self.h
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn inset(&self, d: f32) -> Rect {
        Rect::new(self.x + d, self.y + d, (self.w - 2.0 * d).max(0.0), (self.h - 2.0 * d).max(0.0))
    }
}

/// Hit regions of one frame: the last one added wins (drawn on top).
pub struct Hits<T: Copy> {
    list: Vec<(Rect, T)>,
}
impl<T: Copy> Default for Hits<T> {
    fn default() -> Self {
        Hits { list: Vec::new() }
    }
}
impl<T: Copy> Hits<T> {
    pub fn clear(&mut self) {
        self.list.clear();
    }
    pub fn add(&mut self, r: Rect, t: T) {
        self.list.push((r, t));
    }
    pub fn drain(&mut self) -> std::vec::Drain<'_, (Rect, T)> {
        self.list.drain(..)
    }
    pub fn at(&self, x: f32, y: f32) -> Option<(Rect, T)> {
        self.list.iter().rev().find(|(r, _)| r.contains(x, y)).copied()
    }
}
