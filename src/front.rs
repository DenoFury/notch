//! The window in front: which screen it is on, and whether it fills it. The island gets out of the way
//! of full-screen apps, and can follow you to the screen you work on.
use crate::app::{App, State};
use crate::island::Island;
use crate::screens;
use crate::taskbar::wins;
use std::sync::atomic::{AtomicIsize, Ordering};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const T_FRONT: usize = 23;

static FRONT: AtomicIsize = AtomicIsize::new(0);
static MSG: AtomicIsize = AtomicIsize::new(0);

#[derive(Default)]
pub struct Front {
    switch: HWINEVENTHOOK,
    size: HWINEVENTHOOK,
    /// The screen that something fills.
    pub full: Option<isize>,
}

/// Look again in a moment.
pub fn soon(ms: u32) {
    unsafe {
        SetTimer(Some(HWND(MSG.load(Ordering::Relaxed) as _)), T_FRONT, ms, None);
    }
}

unsafe extern "system" fn switched(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    soon(60);
}

/// The front window moved or changed its size: a browser going to full screen, for one.
unsafe extern "system" fn moved(_: HWINEVENTHOOK, _: u32, h: HWND, object: i32, child: i32, _: u32, _: u32) {
    if object == 0 && child == 0 && h.0 as isize == FRONT.load(Ordering::Relaxed) {
        soon(120);
    }
}

fn desktop(h: HWND) -> bool {
    matches!(wins::class(h).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "XamlExplorerHostIslandWindow" | "ForegroundStaging")
}

impl App {
    pub fn watch_front(&mut self) {
        MSG.store(self.msg.0 as isize, Ordering::Relaxed);
        self.front.switch = unsafe { SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(switched), 0, 0, WINEVENT_OUTOFCONTEXT) };
        soon(300);
    }

    pub fn on_front(&mut self) {
        let h = unsafe { GetForegroundWindow() };
        if h.0 as isize != FRONT.swap(h.0 as isize, Ordering::Relaxed) {
            unsafe {
                if !self.front.size.is_invalid() {
                    let _ = UnhookWinEvent(std::mem::take(&mut self.front.size));
                }
                let mut pid = 0;
                let thread = GetWindowThreadProcessId(h, Some(&mut pid));
                // only that one window's thread: nothing is heard from the rest of the PC
                if thread != 0 && pid != std::process::id() && !desktop(h) {
                    self.front.size = SetWinEventHook(EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE, None, Some(moved), pid, thread, WINEVENT_OUTOFCONTEXT);
                }
            }
        }
        let mon = unsafe { MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) };
        let real = !h.is_invalid() && !desktop(h) && unsafe { IsWindowVisible(h) }.as_bool() && !self.owns(h);
        if real || h.is_invalid() || desktop(h) {
            self.front.full = (real && wins::fills(h, mon).1).then_some(mon.0 as isize);
        }
        self.step_aside();
        // the screen being worked on: the front window's, or the pointer's when that is the desktop
        if self.owns(h) {
            return;
        }
        let mon = if real {
            mon
        } else {
            let mut p = POINT::default();
            unsafe {
                let _ = GetCursorPos(&mut p);
            }
            screens::at(p).hmon
        };
        if self.island.idle() {
            match self.st.cfg.str("island_screens") {
                "follow" if self.island.monitor() != mon => {
                    if let Some(s) = screens::all().into_iter().find(|s| s.hmon == mon) {
                        self.island.move_to(&mut self.st, s);
                        self.step_aside();
                    }
                }
                // popups show on this screen's island
                "all" if self.island.monitor() != mon => {
                    if let Some(m) = self.more.iter_mut().find(|m| m.monitor() == mon) {
                        std::mem::swap(&mut self.island, m);
                    }
                }
                _ => {}
            }
        }
    }

    /// Hide the islands on a screen that something fills, or bring them back.
    pub fn step_aside(&mut self) {
        let on = self.st.cfg.bool("hide_in_fullscreen");
        for i in std::iter::once(&mut self.island).chain(&mut self.more) {
            i.set_away(&mut self.st, on && self.front.full == Some(i.monitor().0 as isize));
        }
    }

    /// As many islands as the settings and screens ask for.
    pub fn place_islands(&mut self) {
        let all = screens::all();
        let mode = self.st.cfg.str("island_screens").to_string();
        let main = all
            .iter()
            .find(|s| s.hmon == self.island.monitor() && mode != "main")
            .or(all.first())
            .copied()
            .unwrap_or_else(screens::primary);
        self.island.move_to(&mut self.st, main);
        let want: Vec<_> = if mode == "all" { all.into_iter().filter(|s| s.hmon != main.hmon).collect() } else { Vec::new() };
        self.more.retain(|m| want.iter().any(|s| s.hmon == m.monitor()));
        for s in want {
            match self.more.iter_mut().find(|m| m.monitor() == s.hmon) {
                Some(m) => m.move_to(&mut self.st, s),
                None => {
                    if let Ok(mut i) = Island::new(&self.st, s) {
                        crate::services::shelf::accept_drops(i.hwnd());
                        i.refresh(&mut self.st);
                        self.more.push(i);
                    }
                }
            }
        }
        self.step_aside();
    }

    fn owns(&self, h: HWND) -> bool {
        let mut pid = 0;
        unsafe {
            GetWindowThreadProcessId(h, Some(&mut pid));
        }
        pid == std::process::id()
    }

    /// The pointer (or a dragged file) is over this island: it becomes the one that opens.
    pub fn use_island(&mut self, h: HWND) {
        if let Some(i) = self.more.iter().position(|m| m.hwnd() == h) {
            std::mem::swap(&mut self.island, &mut self.more[i]);
            if self.more[i].is_open() {
                self.more[i].close(&mut self.st);
            }
        }
    }
}

impl State {
    /// Everything the resting island shows, to see whether the other ones must change too.
    pub fn resting(&self) -> u64 {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut h = DefaultHasher::new();
        (self.cfg.rev, self.art_id, &self.media.title, &self.media.artist, self.media.has, self.media.playing).hash(&mut h);
        (self.mic.len(), self.cam.len(), self.call().is_some(), self.quick.mic_muted, self.rec.is_some(), self.dnd()).hash(&mut h);
        (self.timer.running(), self.downloads.active.len()).hash(&mut h);
        h.finish()
    }
}
