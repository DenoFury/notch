//! The note (`note.txt`, as in 2.5) and the calculator. Both can be on the island and the desktop at
//! once, so what is typed lives here and not in a window.
use super::{calc, clipboard};
use crate::app::State;
use crate::ui::{edit::TextArea, input::Key, TextField};
use windows::Win32::Foundation::*;
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const T_NOTE: usize = 18;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Pad {
    Note,
    Calc,
}

#[derive(Default)]
pub struct Pads {
    pub note: TextArea,
    pub calc: TextField,
    /// The window that is typing, and into which.
    at: Option<(isize, Pad)>,
    dirty: bool,
}

fn file() -> std::path::PathBuf {
    crate::config::data_dir().join("note.txt")
}

impl Pads {
    pub fn load() -> Pads {
        Pads { note: TextArea::new(&std::fs::read_to_string(file()).unwrap_or_default()), ..Default::default() }
    }

    pub fn save(&mut self) {
        if std::mem::take(&mut self.dirty) {
            let tmp = file().with_extension("txt.tmp");
            if std::fs::write(&tmp, self.note.text()).and_then(|_| std::fs::rename(&tmp, file())).is_err() {
                crate::log::write("note: could not save");
            }
        }
    }

    pub fn typing(&self, h: HWND) -> bool {
        self.at.is_some_and(|a| a.0 == h.0 as isize)
    }

    pub fn start(&mut self, h: HWND, p: Pad) {
        self.at = Some((h.0 as isize, p));
        (self.note.focused, self.calc.focused) = (p == Pad::Note, p == Pad::Calc);
        unsafe {
            let _ = SetForegroundWindow(h);
            let _ = SetFocus(Some(h));
        }
    }

    /// Returns whether anything was being typed there.
    pub fn stop(&mut self, h: HWND) -> bool {
        if !self.typing(h) {
            return false;
        }
        self.at = None;
        (self.note.focused, self.calc.focused) = (false, false);
        true
    }

    /// "= 42" under the calculator's field.
    pub fn result(&self) -> Option<String> {
        calc::eval(&self.calc.text).map(calc::show)
    }
}

/// A key for the window that is typing. Returns whether it was used, and so the window needs a repaint.
pub fn key(st: &mut State, h: HWND, m: u32, wp: WPARAM) -> bool {
    let Some((_, p)) = st.pads.at.filter(|a| a.0 == h.0 as isize) else { return false };
    let (msg, ch) = (st.msg, wp.0 as u32);
    let mut changed = false;
    match (m, p) {
        (WM_CHAR, _) if ch == 27 => {
            st.pads.stop(h);
        }
        (WM_CHAR, Pad::Note) => {
            changed = st.pads.note.on_char(ch, |t| {
                clipboard::set_text(msg, t);
            })
        }
        (WM_CHAR, Pad::Calc) => {
            if let (Key::Enter, Some(r)) = (st.pads.calc.on_char(ch), st.pads.result()) {
                clipboard::set_text(msg, &r);
                st.pads.calc.clear();
                st.pads.calc.insert(&r); // and go on from it
            }
        }
        (WM_KEYDOWN, Pad::Note) => changed = st.pads.note.on_key(ch),
        (WM_KEYDOWN, Pad::Calc) => st.pads.calc.on_key(ch),
        _ => return false,
    }
    if changed {
        st.pads.dirty = true;
        unsafe {
            SetTimer(Some(msg), T_NOTE, 800, None);
        }
    }
    st.widgets.rev += 1;
    true
}
