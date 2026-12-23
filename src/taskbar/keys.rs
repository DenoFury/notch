//! Win+1…9 for Notch's taskbar. Windows would use them for its own hidden one, whose order differs,
//! so a keyboard hook takes just those keys. It has its own thread, so typing never waits on Notch.
use std::cell::RefCell;
use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Default)]
struct Held {
    win: [bool; 2],
    taken: u16, // digits whose release must be swallowed too
}

thread_local! {
    static HELD: RefCell<Held> = const { RefCell::new(Held { win: [false; 2], taken: 0 }) };
}

fn key(vk: VIRTUAL_KEY, up: bool) -> INPUT {
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, ..Default::default() } } }
}

/// Press these keys together, then let go.
pub fn press(keys: &[VIRTUAL_KEY]) {
    let v: Vec<INPUT> = keys.iter().map(|k| key(*k, false)).chain(keys.iter().rev().map(|k| key(*k, true))).collect();
    unsafe {
        SendInput(&v, size_of::<INPUT>() as i32);
    }
}

unsafe extern "system" fn hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == 0 {
        let k = unsafe { &*(lp.0 as *const KBDLLHOOKSTRUCT) };
        let vk = VIRTUAL_KEY(k.vkCode as u16);
        let down = matches!(wp.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
        let eat = HELD.with(|h| {
            let mut h = h.borrow_mut();
            match vk {
                VK_LWIN => h.win[0] = down,
                VK_RWIN => h.win[1] = down,
                _ if (0x30..=0x39).contains(&vk.0) => {
                    let bit = 1u16 << (vk.0 - 0x30);
                    if !down {
                        let was = h.taken & bit != 0;
                        h.taken &= !bit;
                        return was;
                    }
                    let other = [VK_SHIFT, VK_CONTROL, VK_MENU].iter().any(|m| unsafe { GetAsyncKeyState(m.0 as i32) } < 0);
                    if h.win.contains(&true) && !other {
                        let first = h.taken & bit == 0; // not the repeat of a held key
                        h.taken |= bit;
                        if first {
                            let n = if vk.0 == 0x30 { 10 } else { (vk.0 - 0x30) as usize };
                            crate::app::post(move |a| a.bars.open_nth(&mut a.st, n));
                        }
                        return true;
                    }
                }
                _ => {}
            }
            false
        });
        if eat {
            if down {
                press(&[VIRTUAL_KEY(0xE8)]); // an unused key, so letting go of Win doesn't open Start
            }
            return LRESULT(1);
        }
    }
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

pub struct WinKeys(u32);

impl WinKeys {
    pub fn start() -> Option<WinKeys> {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || unsafe {
            let Ok(h) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), None, 0) else {
                crate::log::write("Win+number keys: no hook");
                return;
            };
            let _ = tx.send(GetCurrentThreadId());
            let mut m = MSG::default();
            while GetMessageW(&mut m, None, 0, 0).as_bool() {}
            let _ = UnhookWindowsHookEx(h);
        });
        rx.recv().ok().map(WinKeys)
    }
}

impl Drop for WinKeys {
    fn drop(&mut self) {
        unsafe {
            let _ = PostThreadMessageW(self.0, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
}
