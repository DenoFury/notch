//! A small multi-line text editor: typing, arrows, Home/End, clicking to place the caret, scrolling,
//! Ctrl+A/C/X/V. Text is kept as UTF-16, which is what DirectWrite counts in.
use super::canvas::{para, Para};
use super::{Canvas, Color, Rect};
use std::cell::Cell;

const SIZE: f32 = 12.0;
const LIMIT: usize = 20_000;

#[derive(Default)]
pub struct TextArea {
    text: Vec<u16>,
    caret: usize,
    all: bool, // everything selected (Ctrl+A)
    pub focused: bool,
    /// As last drawn, for clicks and the up and down keys.
    w: Cell<f32>,
    scroll: Cell<f32>,
}

fn low(c: u16) -> bool {
    (0xdc00..0xe000).contains(&c) // the second half of a pair, like in an emoji
}

impl TextArea {
    pub fn new(s: &str) -> TextArea {
        let text: Vec<u16> = s.replace("\r\n", "\n").encode_utf16().take(LIMIT).collect();
        TextArea { caret: text.len(), text, ..Default::default() }
    }
    pub fn text(&self) -> String {
        String::from_utf16_lossy(&self.text)
    }
    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    fn layout(&self) -> Option<Para> {
        para(&self.text, SIZE, 400, self.w.get().max(20.0))
    }

    pub fn insert(&mut self, s: &str) {
        self.replace_all();
        let new: Vec<u16> = s.replace("\r\n", "\n").chars().filter(|c| !c.is_control() || *c == '\n').collect::<String>().encode_utf16().collect();
        if self.text.len() + new.len() <= LIMIT {
            self.text.splice(self.caret..self.caret, new.iter().copied());
            self.caret += new.len();
        }
    }
    fn replace_all(&mut self) {
        if std::mem::take(&mut self.all) {
            self.text.clear();
            self.caret = 0;
        }
    }
    fn left(&self, i: usize) -> usize {
        let i = i.saturating_sub(1);
        if i > 0 && low(self.text[i]) { i - 1 } else { i }
    }
    fn right(&self, i: usize) -> usize {
        let i = (i + 1).min(self.text.len());
        if self.text.get(i).is_some_and(|c| low(*c)) { i + 1 } else { i }
    }

    /// WM_CHAR. Returns whether the text changed; `copy` gets what Ctrl+C or Ctrl+X took.
    pub fn on_char(&mut self, ch: u32, copy: impl FnOnce(&str)) -> bool {
        match ch {
            8 => {
                if self.all {
                    self.replace_all();
                } else if self.caret > 0 {
                    let from = self.left(self.caret);
                    self.text.drain(from..self.caret);
                    self.caret = from;
                }
            }
            1 => {
                self.all = !self.text.is_empty();
                return false;
            }
            3 | 0x18 => {
                if self.all {
                    copy(&self.text());
                }
                if ch == 3 || !self.all {
                    return false;
                }
                self.replace_all();
            }
            0x16 => match crate::services::clipboard::text() {
                Some(t) => self.insert(&t),
                None => return false,
            },
            13 => self.insert("\n"),
            // half of a pair at a time
            c if c >= 32 && c != 127 => {
                self.replace_all();
                if self.text.len() >= LIMIT {
                    return false;
                }
                self.text.insert(self.caret, c as u16);
                self.caret += 1;
            }
            _ => return false,
        }
        true
    }

    /// WM_KEYDOWN for keys that don't make characters. Returns whether the text changed.
    pub fn on_key(&mut self, vk: u32) -> bool {
        if !matches!(vk, 0x23..=0x28 | 0x2E) {
            return false;
        }
        if vk == 0x2E {
            if self.all {
                self.replace_all();
            } else if self.caret < self.text.len() {
                self.text.drain(self.caret..self.right(self.caret));
            }
            return true;
        }
        self.all = false;
        let line = |i: usize| self.text[..i].iter().rposition(|c| *c == 10).map(|p| p + 1).unwrap_or(0);
        self.caret = match vk {
            0x25 => self.left(self.caret),
            0x27 => self.right(self.caret),
            0x24 => line(self.caret),
            0x23 => self.text[self.caret..].iter().position(|c| *c == 10).map(|p| self.caret + p).unwrap_or(self.text.len()),
            _ => {
                let Some(p) = self.layout() else { return false };
                let (x, y, h) = p.caret(self.caret);
                let to = if vk == 0x26 { y - h / 2.0 } else { y + h * 1.5 };
                if to < 0.0 {
                    0
                } else if to > p.height() {
                    self.text.len()
                } else {
                    p.at(x, to)
                }
            }
        };
        false
    }

    /// Put the caret where the pointer is, relative to the box it was drawn in.
    pub fn click(&mut self, x: f32, y: f32) {
        self.all = false;
        if let Some(p) = self.layout() {
            self.caret = p.at(x, y + self.scroll.get()).min(self.text.len());
        }
    }

    pub fn wheel(&self, d: f32) {
        self.scroll.set(self.scroll.get() - d * 32.0); // kept in range when drawn
    }

    pub fn draw(&self, c: &Canvas, r: Rect, hint: &str, fg: Color, sub: Color) {
        self.w.set(r.w);
        if self.text.is_empty() && !self.focused {
            c.text_wrap(hint, r.x, r.y, r.w, r.h, SIZE, 400, super::Align::Left, sub);
            return;
        }
        let Some(p) = self.layout() else { return };
        let (cx, cy, ch) = p.caret(self.caret);
        let mut top = self.scroll.get().clamp(0.0, (p.height() - r.h).max(0.0));
        if self.focused {
            top = top.max(cy + ch - r.h).min(cy);
        }
        self.scroll.set(top);
        c.clip(r.x, r.y, r.w + 2.0, r.h);
        if self.all && self.focused {
            c.fill(r.x, r.y, r.w, p.height().min(r.h), 3.0, Color::hex(0x0a84ff).alpha(0.45));
        }
        c.para(&p, r.x, r.y - top, fg);
        if self.focused && !self.all {
            c.fill(r.x + cx, r.y + cy - top + 1.0, 1.5, ch - 2.0, 0.0, fg);
        }
        c.pop_clip();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn typed(a: &mut TextArea, s: &str) {
        for u in s.encode_utf16() {
            a.on_char(u as u32, |_| {});
        }
    }
    #[test]
    fn editing() {
        let mut a = TextArea::new("one\r\ntwo");
        assert_eq!(a.text(), "one\ntwo");
        typed(&mut a, "!\r🙂");
        assert_eq!(a.text(), "one\ntwo!\n🙂");
        a.on_char(8, |_| {}); // an emoji goes in one piece
        assert_eq!(a.text(), "one\ntwo!\n");
        a.w.set(200.0);
        a.on_key(0x26); // up
        typed(&mut a, ">");
        assert_eq!(a.text(), "one\n>two!\n");
        a.on_key(0x23); // end of the line
        typed(&mut a, "?");
        a.on_key(0x24);
        a.on_key(0x2E); // delete
        assert_eq!(a.text(), "one\ntwo!?\n");
        a.click(0.0, 2.0);
        typed(&mut a, "-");
        assert_eq!(a.text(), "-one\ntwo!?\n");
        a.on_char(1, |_| {});
        let mut got = String::new();
        a.on_char(0x18, |t| got = t.into());
        assert!(a.is_empty() && got == "-one\ntwo!?\n");
    }
}
