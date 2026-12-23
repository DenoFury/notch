//! Frames in step with the screen. While something moves, a helper thread waits for each screen
//! refresh and asks the window for one frame; the rest of the time it sleeps.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const WM_FRAME: u32 = WM_APP + 20;

#[derive(Clone, Copy, PartialEq)]
pub enum Pace {
    Off,
    /// About 30 to 40 a second, for the music bars.
    Calm,
    /// Every refresh, for animations.
    Full,
    /// The window is gone.
    End,
}

pub struct Frames {
    pace: Arc<(Mutex<Pace>, Condvar)>,
    waiting: Arc<AtomicBool>,
}

impl Drop for Frames {
    fn drop(&mut self) {
        self.set(Pace::End);
    }
}

impl Frames {
    pub fn new(hwnd: HWND) -> Frames {
        let pace = Arc::new((Mutex::new(Pace::Off), Condvar::new()));
        let waiting = Arc::new(AtomicBool::new(false));
        let (p, w, h) = (pace.clone(), waiting.clone(), hwnd.0 as isize);
        std::thread::spawn(move || loop {
            let now = {
                let mut g = p.0.lock().unwrap();
                while *g == Pace::Off {
                    g = p.1.wait(g).unwrap();
                }
                *g
            };
            if now == Pace::End {
                return;
            }
            if now == Pace::Calm {
                std::thread::sleep(Duration::from_millis(21));
            }
            unsafe {
                if DwmFlush().is_err() {
                    std::thread::sleep(Duration::from_millis(8));
                }
                // one at a time: a slow frame must not pile up more
                if !w.swap(true, Ordering::AcqRel) && PostMessageW(Some(HWND(h as _)), WM_FRAME, WPARAM(0), LPARAM(0)).is_err() {
                    w.store(false, Ordering::Release);
                }
            }
        });
        Frames { pace, waiting }
    }

    pub fn set(&self, p: Pace) {
        let mut g = self.pace.0.lock().unwrap();
        if *g != p {
            *g = p;
            self.pace.1.notify_one();
        }
    }

    /// Call when a frame message arrives.
    pub fn arrived(&self) {
        self.waiting.store(false, Ordering::Release);
    }
}
