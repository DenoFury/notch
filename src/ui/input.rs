//! A one-line text field: typing, caret, Backspace/Delete, Home/End, arrows, Ctrl+V/Ctrl+A.
use super::{Align, Canvas, Color};

#[derive(Default, Clone)]
pub struct TextField {
    pub text: String,
    caret: usize, // in chars
    all: bool,    // everything selected (Ctrl+A)
    pub focused: bool,
}

pub enum Key {
    Enter,
    Escape,
    None,
}

impl TextField {
    /// Just to show, not to type in.
    pub fn of(text: String) -> TextField {
        TextField { text, ..Default::default() }
    }
    fn byte(&self, ch: usize) -> usize {
        self.text.char_indices().nth(ch).map(|(i, _)| i).unwrap_or(self.text.len())
    }
    fn len(&self) -> usize {
        self.text.chars().count()
    }
    pub fn clear(&mut self) {
        self.text.clear();
        self.caret = 0;
        self.all = false;
    }
    pub fn insert(&mut self, s: &str) {
        if self.all {
            self.clear();
        }
        let s: String = s.chars().filter(|c| !c.is_control()).collect();
        if self.text.len() + s.len() > 300 {
            return;
        }
        let b = self.byte(self.caret);
        self.text.insert_str(b, &s);
        self.caret += s.chars().count();
    }
    /// WM_CHAR
    pub fn on_char(&mut self, ch: u32) -> Key {
        match ch {
            13 => return Key::Enter,
            27 => return Key::Escape,
            8 => {
                if self.all {
                    self.clear();
                } else if self.caret > 0 {
                    let b = self.byte(self.caret - 1);
                    self.text.remove(b);
                    self.caret -= 1;
                }
            }
            1 => self.all = true, // Ctrl+A
            0x16 => {
                if let Some(t) = crate::services::clipboard::text() {
                    self.insert(t.lines().next().unwrap_or(""));
                }
            }
            c if c >= 32 => {
                if let Some(c) = char::from_u32(c) {
                    self.insert(&c.to_string());
                }
            }
            _ => {}
        }
        Key::None
    }
    /// WM_KEYDOWN for keys that don't make characters.
    pub fn on_key(&mut self, vk: u32) {
        self.all = false;
        match vk {
            0x25 => self.caret = self.caret.saturating_sub(1),
            0x27 => self.caret = (self.caret + 1).min(self.len()),
            0x24 => self.caret = 0,
            0x23 => self.caret = self.len(),
            0x2E => {
                if self.caret < self.len() {
                    let b = self.byte(self.caret);
                    self.text.remove(b);
                }
            }
            _ => {}
        }
    }

    pub fn draw(&self, c: &Canvas, x: f32, y: f32, w: f32, h: f32, placeholder: &str, fg: Color, sub: Color, bg: Color) {
        c.fill(x, y, w, h, 10.0, bg);
        if self.focused {
            c.stroke(x + 0.5, y + 0.5, w - 1.0, h - 1.0, 10.0, 1.0, fg.alpha(0.25));
        }
        let pad = 10.0;
        if self.text.is_empty() {
            c.text(placeholder, x + pad, y, w - 2.0 * pad, h, 12.0, 400, Align::Left, sub);
        } else {
            if !self.focused {
                c.text(&self.text, x + pad, y, w - 2.0 * pad, h, 12.0, 400, Align::Left, fg);
                return;
            }
        }
        if !self.focused {
            return;
        }
        // text longer than the field moves along with the caret
        let room = w - 2.0 * pad;
        let before: String = self.text.chars().take(self.caret).collect();
        let (at, tw) = (c.measure(&before, 12.0, 400), c.measure(&self.text, 12.0, 400));
        let off = (at + 2.0 - room).max(0.0);
        c.clip(x + pad - 1.0, y, room + 2.0, h);
        if self.all && !self.text.is_empty() {
            c.fill(x + pad - off, y + 6.0, tw, h - 12.0, 2.0, Color::hex(0x0a84ff).alpha(0.5));
        }
        c.text(&self.text, x + pad - off, y, tw + 4.0, h, 12.0, 400, Align::Left, fg);
        if !self.all {
            c.fill(x + pad + at - off, y + 7.0, 1.5, h - 14.0, 0.0, fg);
        }
        c.pop_clip();
    }
}
