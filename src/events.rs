//! What happens on the PC, turned into popups and live activities.
use crate::app::{post, App, State};
use crate::island::popup::{Act, Popup, AMBER, GREEN, RED};
use crate::services::{controls, notify::Note, record::Recorder, watch, watch::Using};
use crate::ui::icons;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use windows::Win32::Foundation::*;
use windows::Win32::Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC, SND_NODEFAULT};
use windows::Win32::System::Power::*;
use windows::Win32::System::SystemServices::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Input::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const T_CHIME: usize = 20;
pub const T_DEVICE: usize = 21;
pub const T_RECORD: usize = 22;

/// Charger and charge, and which warnings were already given.
#[derive(Default)]
pub struct Battery {
    percent: Option<u32>,
    plugged: Option<bool>,
    warned: u32, // lowest limit warned about while on battery; 100 = "full" was said
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Power {
    Plugged,
    Unplugged,
    Low,
    Critical,
    Full,
}

impl Battery {
    pub fn plugged(&mut self, on: bool) -> Option<Power> {
        let was = self.plugged.replace(on);
        if was.is_none_or(|w| w == on) {
            return None;
        }
        self.warned = if on && self.percent == Some(100) { 100 } else { 0 };
        Some(if on { Power::Plugged } else { Power::Unplugged })
    }
    pub fn percent(&mut self, p: u32) -> Option<Power> {
        let first = self.percent.replace(p).is_none();
        match self.plugged {
            Some(false) => {
                let (limit, what) = if p <= 10 { (10, Power::Critical) } else if p <= 20 { (20, Power::Low) } else { return None };
                if self.warned != 0 && self.warned <= limit {
                    return None;
                }
                self.warned = limit;
                Some(what)
            }
            Some(true) if p >= 100 && self.warned != 100 => {
                self.warned = 100;
                (!first).then_some(Power::Full)
            }
            _ => None,
        }
    }
}

impl State {
    /// The app a call is going on in.
    pub fn call(&self) -> Option<&Using> {
        self.mic.iter().find(|u| u.call)
    }
}

/// Ask Windows to tell us about power, brightness and the lock keys.
pub fn listen(msg: HWND, locks: bool) {
    unsafe {
        for g in [&GUID_ACDC_POWER_SOURCE, &GUID_BATTERY_PERCENTAGE_REMAINING, &GUID_DEVICE_POWER_POLICY_VIDEO_BRIGHTNESS] {
            let _ = RegisterPowerSettingNotification(HANDLE(msg.0), g, DEVICE_NOTIFY_WINDOW_HANDLE);
        }
    }
    if locks {
        hear_locks(msg, true);
    }
}

/// The lock keys are only listened for while their popup is on.
pub fn hear_locks(msg: HWND, on: bool) {
    let d = RAWINPUTDEVICE { usUsagePage: 1, usUsage: 6, dwFlags: if on { RIDEV_INPUTSINK } else { RIDEV_REMOVE }, hwndTarget: if on { msg } else { HWND::default() } };
    unsafe {
        let _ = RegisterRawInputDevices(&[d], size_of::<RAWINPUTDEVICE>() as u32);
    }
}

pub fn lock_states() -> [bool; 2] {
    unsafe { [GetKeyState(VK_CAPITAL.0 as i32) & 1 != 0, GetKeyState(VK_NUMLOCK.0 as i32) & 1 != 0] }
}

impl App {
    pub fn listen(&mut self) {
        listen(self.msg, self.st.cfg.bool("hud_locks"));
        watch::NOTIFICATIONS.store(self.st.cfg.bool("notifications"), Ordering::Relaxed);
        watch::start(self.st.downloads.folder.clone());
    }

    pub fn popup(&mut self, p: Popup) {
        self.island.show(&mut self.st, p);
    }

    /// For popups that can wait: Do Not Disturb holds them back.
    fn quietly(&mut self, p: Popup) {
        if !self.st.dnd() {
            self.popup(p);
        }
    }

    /// Do Not Disturb may have ended: say what was missed.
    pub fn after_dnd(&mut self) {
        if self.st.missed > 0 && !self.st.dnd() {
            let n = std::mem::take(&mut self.st.missed);
            let mut p = Popup::new(icons::BELL, "While do not disturb was on", if n == 1 { "1 notification".into() } else { format!("{n} notifications") }, 8.0);
            p.buttons = vec![("Show", Act::Open("ms-actioncenter:".into()))];
            self.popup(p);
        }
        self.island.refresh(&mut self.st);
    }

    // ------------------------------------------------------------ power, brightness

    pub fn on_power_setting(&mut self, lp: LPARAM) {
        let s = unsafe { &*(lp.0 as *const POWERBROADCAST_SETTING) };
        if s.DataLength < 4 {
            return;
        }
        let v = unsafe { (s.Data.as_ptr() as *const u32).read_unaligned() };
        if s.PowerSetting == GUID_DEVICE_POWER_POLICY_VIDEO_BRIGHTNESS {
            let v = v.min(100) as u8;
            let was = self.st.screen_bright.replace(v);
            if was.is_some_and(|w| w != v) {
                self.st.bright = Some(v);
                if self.st.cfg.bool("hud_brightness") && !self.island.is_open() {
                    let mut p = Popup::new(icons::SUN, "", "", 1.5);
                    p.level = Some(v as f32 / 100.0);
                    self.popup(p);
                }
                self.island.paint(&self.st);
            }
            return;
        }
        let what = if s.PowerSetting == GUID_ACDC_POWER_SOURCE { self.st.battery.plugged(v == 0) } else { self.st.battery.percent(v) };
        if let Some(w) = what {
            self.on_battery(w);
        }
    }

    pub fn on_battery(&mut self, w: Power) {
        if !self.st.cfg.bool("hud_battery") {
            return;
        }
        let (title, icon, tint, secs) = match w {
            Power::Plugged => ("Charging", icons::BOLT, GREEN, 2.5),
            Power::Unplugged => ("On battery", icons::BATTERY, 0xffffff, 2.5),
            Power::Low => ("Battery is low", icons::BATTERY, AMBER, 6.0),
            Power::Critical => ("Plug in soon", icons::BATTERY, RED, 10.0),
            Power::Full => ("Fully charged", icons::BATTERY, GREEN, 4.0),
        };
        let mut p = Popup::new(icon, "Battery", title, secs);
        p.tint = Some(tint);
        p.value = self.st.battery.percent.map(|v| format!("{v}%")).unwrap_or_default();
        self.popup(p);
    }

    // ------------------------------------------------------------ Caps Lock, Num Lock

    /// Every key press arrives here; all but the two lock keys are ignored and nothing is kept.
    pub fn on_raw_key(&mut self, lp: LPARAM) {
        let mut r = RAWINPUT::default();
        let mut n = size_of::<RAWINPUT>() as u32;
        let (key, up) = unsafe {
            if GetRawInputData(HRAWINPUT(lp.0 as _), RID_INPUT, Some(&mut r as *mut _ as _), &mut n, size_of::<RAWINPUTHEADER>() as u32) == u32::MAX || r.header.dwType != RIM_TYPEKEYBOARD.0 {
                return;
            }
            (r.data.keyboard.VKey, r.data.keyboard.Flags & 1 != 0)
        };
        let i = match VIRTUAL_KEY(key) {
            VK_CAPITAL => 0,
            VK_NUMLOCK => 1,
            _ => return,
        };
        let first = !self.st.lock_down[i];
        self.st.lock_down[i] = !up;
        if up || !first {
            return; // released, or held down
        }
        self.st.locks[i] = !self.st.locks[i];
        self.on_lock(i);
    }

    pub fn on_lock(&mut self, i: usize) {
        if self.st.cfg.bool("hud_locks") && !self.island.is_open() {
            let icon = if i == 0 { icons::LOCK } else { icons::KEYBOARD };
            self.popup(Popup::new(icon, "", format!("{} {}", ["Caps Lock", "Num Lock"][i], if self.st.locks[i] { "on" } else { "off" }), 1.5));
        }
    }

    // ------------------------------------------------------------ sound device

    /// The default output changed (or its device went away): follow it, and say where sound goes now.
    pub fn on_device(&mut self) {
        let msg = self.msg.0 as isize;
        let old = self.st.audio.take().map(|a| a.id.clone());
        self.st.audio = crate::services::audio::Audio::new(msg).ok();
        let Some(a) = &self.st.audio else { return self.island.refresh(&mut self.st) };
        (self.st.vol, self.st.muted) = a.level();
        let (name, icon) = (a.name.clone(), if a.headphones { icons::HEADPHONES } else { icons::SPEAKER });
        if old.is_some_and(|o| o != a.id) && self.st.cfg.bool("hud_audio_device") {
            self.popup(Popup::new(icon, "Sound now plays on", format!("{name} · {}%", self.st.vol), 2.8));
        }
        self.island.refresh(&mut self.st);
    }

    // ------------------------------------------------------------ microphone, camera

    pub fn on_privacy(&mut self, mic: Vec<Using>, cam: Vec<Using>, first: bool) {
        let fresh = |new: &[Using], old: &[Using]| new.iter().filter(|u| !old.iter().any(|o| o.name == u.name)).map(|u| u.name.clone()).collect::<Vec<_>>().join(", ");
        let (m, c) = (fresh(&mic, &self.st.mic), fresh(&cam, &self.st.cam));
        let was_call = self.st.call().is_some();
        (self.st.mic, self.st.cam) = (mic, cam);
        if self.st.call().is_some() && !was_call {
            self.st.read_quick(None); // is the microphone muted?
        }
        if !first && self.st.cfg.bool("hud_privacy") {
            if !c.is_empty() {
                let mut p = Popup::new(icons::CAMERA, "Camera in use", c, 2.5);
                p.tint = Some(GREEN);
                self.quietly(p);
            } else if !m.is_empty() {
                let mut p = Popup::new(icons::MIC, "Microphone in use", m, 2.5);
                p.tint = Some(AMBER);
                self.quietly(p);
            }
        }
        self.island.refresh(&mut self.st);
    }

    // ------------------------------------------------------------ downloads

    pub fn on_downloads(&mut self, files: Vec<String>, first: bool) {
        let (started, done) = self.st.downloads.update(files);
        if !first && self.st.cfg.bool("hud_downloads") {
            if let Some(n) = started.last() {
                self.quietly(Popup::new(icons::DOWNLOAD, "Downloading", n.clone(), 2.0));
            }
            for f in done {
                let f = f.to_string_lossy().into_owned();
                let mut p = Popup::new(icons::DOWNLOAD, "Downloaded", crate::services::shelf::name(&f), 6.0);
                p.click = Act::Show(f.clone());
                p.buttons = vec![("Open", Act::Open(f.clone())), ("Show", Act::Show(f))];
                self.quietly(p);
            }
        }
        self.island.refresh(&mut self.st);
    }

    // ------------------------------------------------------------ notifications

    pub fn on_notes(&mut self, notes: Vec<Note>) {
        if !self.st.cfg.bool("notifications") {
            return;
        }
        if self.st.dnd() {
            self.st.missed += notes.len() as u32;
            return;
        }
        let secs = self.st.cfg.num("notification_seconds").clamp(3.0, 60.0) as f32;
        for n in notes {
            let mut p = Popup::new(icons::BELL, format!("{} · now", n.app), n.title, secs);
            p.body = n.body;
            p.click = Act::Open(format!(r"shell:AppsFolder\{}", n.aumid));
            self.popup(p);
        }
    }

    // ------------------------------------------------------------ timer, reminders

    pub fn on_timer_done(&mut self, was_break: bool) {
        let (focus, rest) = (self.st.cfg.num("focus_min").clamp(1.0, 240.0) as u32, self.st.cfg.num("break_min").clamp(1.0, 240.0) as u32);
        let mut p = if was_break { Popup::new(icons::TIMER, "Ready to focus again?", "Break's over", 30.0) } else { Popup::new(icons::TIMER, "Focus session done", format!("Take a {rest} min break"), 30.0) };
        p.buttons = vec![if was_break { ("Start focus", Act::Focus(focus)) } else { ("Start break", Act::Break(rest)) }];
        p.primary = true;
        p.urgent = true;
        self.popup(p);
        self.chime();
    }

    /// The Windows notification sound, unless Do Not Disturb is on.
    pub fn chime(&self) {
        if !self.st.dnd() {
            unsafe {
                let _ = PlaySoundW(windows_core::w!("SystemNotification"), None, SND_ALIAS | SND_ASYNC | SND_NODEFAULT);
            }
        }
    }

    /// Ring now and three more times while the reminder is still on screen.
    pub fn ring(&mut self) {
        self.chimes = 3;
        self.chime();
        unsafe {
            SetTimer(Some(self.msg), T_CHIME, 15_000, None);
        }
    }
    pub fn on_chime(&mut self) {
        if self.chimes == 0 || !std::iter::once(&self.island).chain(&self.more).any(|i| i.reminding()) {
            unsafe {
                let _ = KillTimer(Some(self.msg), T_CHIME);
            }
            return;
        }
        self.chimes -= 1;
        self.chime();
    }

    // ------------------------------------------------------------ screen recording

    /// Start once the card is out of the picture, or stop.
    pub fn toggle_recording(&mut self) {
        match &self.st.rec {
            Some(r) => r.stop(),
            None => unsafe {
                self.island.close(&mut self.st);
                SetTimer(Some(self.msg), T_RECORD, 450, None);
            },
        }
    }

    pub fn record(&mut self) {
        if self.st.rec.is_some() {
            return;
        }
        self.st.rec = Some(Recorder::start(self.island.monitor(), self.st.cfg.bool("record_mic"), |f| post(move |a| a.recorded(f))));
        self.island.refresh(&mut self.st);
    }

    fn recorded(&mut self, file: Option<PathBuf>) {
        self.st.rec = None;
        match file {
            Some(f) => {
                let f = f.to_string_lossy().into_owned();
                self.st.shelf.add(&[f.clone()]);
                self.island.popup_file(&mut self.st, "Recording saved", icons::RECORD, f);
            }
            None => {
                let mut p = Popup::new(icons::RECORD, "Screen recording", "This screen couldn't be recorded", 5.0);
                p.tint = Some(RED);
                self.popup(p);
            }
        }
        self.island.refresh(&mut self.st);
    }

    pub fn toggle_call_mute(&mut self) {
        let on = self.st.quick.mic_muted != Some(true);
        self.st.quick.mic_muted = Some(on);
        self.st.read_quick(Some(Box::new(move || controls::set_mic_muted(on))));
        self.island.paint(&self.st);
    }
}

/// Test builds only: show sample popups and activities, so they can be checked without
/// touching the real devices. `SendMessage(msg window, WM_APP + 9, which, 0)`.
#[cfg(debug_assertions)]
impl App {
    pub fn sample(&mut self, which: usize) {
        let using = |n: &str, call| Using { name: n.into(), call, since: crate::util::filetime_now() - 192 * 10_000_000 };
        match which {
            1 => {
                let mut p = Popup::new(icons::SUN, "", "", 1.5);
                p.level = Some(0.7);
                self.popup(p);
            }
            2 => self.on_lock(0),
            3 => self.on_notes(vec![Note { aumid: "x".into(), app: "Messages".into(), title: "Alex".into(), body: "See you at 8 then?".into() }]),
            4 => {
                self.st.battery.percent = Some(82);
                self.on_battery(Power::Plugged)
            }
            5 => {
                self.st.battery.percent = Some(9);
                self.on_battery(Power::Critical)
            }
            6 => self.popup(Popup::new(icons::HEADPHONES, "Sound now plays on", "Headphones · 80%", 2.8)),
            7 => self.on_privacy(vec![using("Discord", true)], vec![using("Discord", true)], false),
            8 => self.on_privacy(vec![], vec![], false),
            9 => self.on_timer_done(false),
            10 => {
                self.st.missed = 3;
                self.after_dnd();
            }
            11 => self.island.popup_reminder(&mut self.st, crate::services::reminders::Reminder { when: 0.0, what: "Tea".into() }),
            20..=27 => self.open_settings(Some(["General", "Island", "Popups", "Taskbar", "Desktop", "Widgets", "Tools", "About"][which - 20])),
            30..=34 => self.island.open_tab(&mut self.st, crate::island::TABS[which - 30].0),
            35 => self.island.close(&mut self.st),
            36 | 37 => {
                self.made_up(which == 36);
            }
            // made-up copies, for screenshots; they are never saved
            41 => {
                let clip = |text: &str, ago: f64, pinned| crate::services::clipboard::Clip { text: text.into(), time: crate::services::reminders::now() - ago, pinned, ..Default::default() };
                self.st.cfg = crate::config::Config::load();
                self.st.clips.items = vec![clip("Flight lands at 18:40, terminal 2", 40.0, true), clip("https://www.rust-lang.org/learn", 180.0, false), clip("SELECT name, total FROM orders WHERE total > 100", 700.0, false), clip("Thanks, see you on Friday!", 1500.0, false), clip("#7a3cff", 5400.0, false)];
                self.island.refresh(&mut self.st);
            }
            42 => self.bars.open_tray(&self.st),
            43 => self.bars.press_made_up(WM_LBUTTONUP),
            45 => crate::taskbar::host::note(),
            44 => self.bars.press_made_up(WM_RBUTTONUP),
            // the settings file was changed by a test
            40 => {
                let rev = self.st.cfg.rev + 1;
                self.st.cfg = crate::config::Config::load();
                self.st.cfg.rev = rev;
                for k in ["island_screens", "hide_from_capture", "city", "ics_url", "tickers", "wallpaper", "taskbar"] {
                    self.setting_changed(k);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn battery() {
        let mut b = Battery::default();
        // Windows reports the current values once at the start: no popups for those
        assert_eq!((b.plugged(true), b.percent(100)), (None, None));
        assert_eq!(b.plugged(false), Some(Power::Unplugged));
        assert_eq!((b.percent(21), b.percent(20), b.percent(19)), (None, Some(Power::Low), None));
        assert_eq!((b.percent(10), b.percent(9)), (Some(Power::Critical), None));
        assert_eq!((b.plugged(true), b.plugged(true)), (Some(Power::Plugged), None));
        assert_eq!((b.percent(99), b.percent(100), b.percent(100)), (None, Some(Power::Full), None));
        // unplugged and plugged in again while full: no second "fully charged"
        b.plugged(false);
        assert_eq!((b.plugged(true), b.percent(100)), (Some(Power::Plugged), None));
        // starting on a low battery still warns
        let mut b = Battery::default();
        b.plugged(false);
        assert_eq!(b.percent(8), Some(Power::Critical));
    }
}
