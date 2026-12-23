//! Quick controls: Wi-Fi, Bluetooth, night light, microphone, screen brightness, screenshots,
//! and the Do Not Disturb schedule.
use super::img;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Sender};
use windows::core::{BSTR, HSTRING};
use windows::Devices::Radios::*;
use windows::Networking::Connectivity::NetworkInformation;
use windows::Win32::Foundation::*;
use windows::Win32::Media::Audio::Endpoints::*;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Variant::*;
use windows::Win32::System::Wmi::*;
use windows::Win32::UI::Shell::*;
use windows_core::{w, Result, PCWSTR};

/// `None` = this PC doesn't have it.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Quick {
    pub wifi: Option<bool>,
    pub wifi_name: String,
    pub bluetooth: Option<bool>,
    pub night: Option<bool>,
    pub mic_muted: Option<bool>,
}

pub fn com() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

/// Read everything. Takes a moment, so call it on a worker thread.
pub fn read() -> Quick {
    com();
    let mut q = Quick { night: night_light(), mic_muted: mic().and_then(|m| unsafe { m.GetMute() }).map(|b| b.as_bool()).ok(), ..Default::default() };
    if let Err(e) = (|| -> Result<()> {
        for r in Radio::GetRadiosAsync()?.join()? {
            let on = r.State()? == RadioState::On;
            match r.Kind()? {
                RadioKind::WiFi => q.wifi = Some(on),
                RadioKind::Bluetooth => q.bluetooth = Some(on),
                _ => {}
            }
        }
        Ok(())
    })() {
        crate::log::write(&format!("radios: {e:?}"));
    }
    if q.wifi == Some(true) && crate::config::testing() {
        q.wifi_name = "Home".into();
    } else if q.wifi == Some(true) {
        q.wifi_name = NetworkInformation::GetInternetConnectionProfile()
            .and_then(|p| if p.IsWlanConnectionProfile()? { p.ProfileName() } else { Ok(HSTRING::new()) })
            .map(|h| h.to_string_lossy())
            .unwrap_or_default();
    }
    q
}

pub fn set_radio(kind: RadioKind, on: bool) {
    com();
    let r = (|| -> Result<()> {
        Radio::RequestAccessAsync()?.join()?;
        for r in Radio::GetRadiosAsync()?.join()? {
            if r.Kind()? == kind {
                r.SetStateAsync(if on { RadioState::On } else { RadioState::Off })?.join()?;
            }
        }
        Ok(())
    })();
    if let Err(e) = r {
        crate::log::write(&format!("radio: {e:?}"));
    }
}

fn mic() -> Result<IAudioEndpointVolume> {
    unsafe {
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        en.GetDefaultAudioEndpoint(eCapture, eConsole)?.Activate(CLSCTX_ALL, None)
    }
}

pub fn set_mic_muted(on: bool) {
    com();
    if let Ok(m) = mic() {
        unsafe {
            let _ = m.SetMute(on, std::ptr::null());
        }
    }
}

// ------------------------------------------------------------------ night light

const NIGHT: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\CloudStore\Store\DefaultAccount\Current\default$windows.data.bluelightreduction.bluelightreductionstate\windows.data.bluelightreduction.bluelightreductionstate");

fn night_data() -> Option<Vec<u8>> {
    unsafe {
        let mut n = 0u32;
        RegGetValueW(HKEY_CURRENT_USER, NIGHT, w!("Data"), RRF_RT_REG_BINARY, None, None, Some(&mut n)).ok().ok()?;
        let mut b = vec![0u8; n as usize];
        RegGetValueW(HKEY_CURRENT_USER, NIGHT, w!("Data"), RRF_RT_REG_BINARY, None, Some(b.as_mut_ptr() as _), Some(&mut n)).ok().ok()?;
        b.truncate(n as usize);
        (b.len() > 24).then_some(b)
    }
}

pub fn night_light() -> Option<bool> {
    night_data().map(|d| d[18] == 0x15)
}

/// The stored state the way Windows' own switch writes it: a state byte, a 2-byte marker, a newer stamp.
fn night_flip(mut d: Vec<u8>, on: bool) -> Vec<u8> {
    if d.len() <= 24 || (d[18] == 0x15) == on {
        return d;
    }
    if on {
        d.splice(23..23, [0x10, 0x00]);
        d[18] = 0x15;
    } else {
        d.drain(23..25);
        d[18] = 0x13;
    }
    if let Some(b) = d[10..15].iter_mut().find(|b| **b != 0xff) {
        *b += 1;
    }
    d
}

pub fn set_night_light(on: bool) {
    if let Some(d) = night_data() {
        let d = night_flip(d, on);
        unsafe {
            let _ = RegSetKeyValueW(HKEY_CURRENT_USER, NIGHT, w!("Data"), REG_BINARY.0, Some(d.as_ptr() as _), d.len() as u32);
        }
    }
}

// ------------------------------------------------------------------ brightness (built-in screens, WMI)

/// A thread that applies brightness changes, keeping only the newest one.
pub struct Brightness {
    tx: Sender<u8>,
}

fn wmi() -> Result<IWbemServices> {
    unsafe {
        let loc: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
        let s = loc.ConnectServer(&BSTR::from(r"root\WMI"), &BSTR::new(), &BSTR::new(), &BSTR::new(), 0, &BSTR::new(), None)?;
        CoSetProxyBlanket(&s, 10, 0, None, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE)?;
        Ok(s)
    }
}

fn query(s: &IWbemServices, q: &str) -> Result<Vec<IWbemClassObject>> {
    unsafe {
        let e = s.ExecQuery(&BSTR::from("WQL"), &BSTR::from(q), WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY, None)?;
        CoSetProxyBlanket(&e, 10, 0, None, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE)?;
        let mut out = Vec::new();
        loop {
            let mut row = [None];
            let mut n = 0;
            let hr = e.Next(3000, &mut row, &mut n);
            match row[0].take() {
                Some(o) if n > 0 => out.push(o),
                _ => {
                    hr.ok()?;
                    return Ok(out);
                }
            }
        }
    }
}

fn prop(o: &IWbemClassObject, name: PCWSTR) -> Result<VARIANT> {
    unsafe {
        let mut v = VARIANT::default();
        o.Get(name, 0, &mut v, None, None)?;
        Ok(v)
    }
}

/// The built-in screen's brightness, or None when no screen lets Windows set it.
pub fn brightness() -> Option<u8> {
    com();
    let s = wmi().ok()?;
    let rows = query(&s, "SELECT CurrentBrightness FROM WmiMonitorBrightness WHERE Active=TRUE").ok()?;
    let v = prop(rows.first()?, w!("CurrentBrightness")).ok()?;
    unsafe { VariantToUInt32(&v).ok().map(|b| b.min(100) as u8) }
}

fn apply(s: &IWbemServices, level: u8) -> Result<()> {
    unsafe {
        let class = BSTR::from("WmiMonitorBrightnessMethods");
        let method = BSTR::from("WmiSetBrightness");
        let mut c = None;
        s.GetObject(&class, WBEM_GENERIC_FLAG_TYPE(0), None, Some(&mut c), None)?;
        let c = c.ok_or(windows_core::Error::from(E_FAIL))?;
        let mut sig = None;
        c.GetMethod(&method, 0, &mut sig, std::ptr::null_mut())?;
        let args = sig.ok_or(windows_core::Error::from(E_FAIL))?.SpawnInstance(0)?;
        // WMI takes a uint32 as a VT_I4
        args.Put(w!("Timeout"), 0, &VARIANT::from(0i32), 0)?;
        args.Put(w!("Brightness"), 0, &VARIANT::from(level), 0)?;
        for m in query(s, "SELECT * FROM WmiMonitorBrightnessMethods WHERE Active=TRUE")? {
            let path = BSTR::try_from(&prop(&m, w!("__PATH"))?)?;
            s.ExecMethod(&path, &method, WBEM_GENERIC_FLAG_TYPE(0), None, &args, None, None)?;
        }
        Ok(())
    }
}

impl Brightness {
    pub fn start() -> Brightness {
        let (tx, rx) = channel::<u8>();
        std::thread::spawn(move || {
            let mut svc: Option<IWbemServices> = None;
            while let Ok(mut v) = rx.recv() {
                while let Ok(n) = rx.try_recv() {
                    v = n;
                }
                com();
                let r = match &svc {
                    Some(s) => apply(s, v),
                    None => wmi().and_then(|s| apply(&s, v).map(|_| svc = Some(s))),
                };
                if let Err(e) = r {
                    crate::log::write(&format!("brightness: {e:?}"));
                    svc = None;
                }
            }
        });
        Brightness { tx }
    }
    pub fn set(&self, v: u8) {
        let _ = self.tx.send(v.min(100));
    }
}

// ------------------------------------------------------------------ screenshots

pub fn known_folder(id: &windows_core::GUID) -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s.map(PathBuf::from)
    }
}

/// Save a PNG of this part of the desktop. Returns the file, and its bytes for the clipboard.
pub fn screenshot(r: RECT) -> Option<(String, Vec<u8>, Vec<u8>)> {
    com();
    let p = img::grab(r)?;
    let png = img::encode_png(&p).ok()?;
    let dir = known_folder(&FOLDERID_Pictures)?.join("Screenshots");
    std::fs::create_dir_all(&dir).ok()?;
    let f = dir.join(format!("Screenshot {}.png", chrono::Local::now().format("%Y-%m-%d %H.%M.%S")));
    std::fs::write(&f, &png).ok()?;
    Some((f.to_string_lossy().into_owned(), png, img::to_dib(&p)))
}

// ------------------------------------------------------------------ Do Not Disturb hours

fn minutes(hm: &str) -> Option<u32> {
    let (h, m) = hm.split_once(':')?;
    let (h, m): (u32, u32) = (h.trim().parse().ok()?, m.trim().parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

/// Is `now` (minutes since midnight) between `from` and `to`? Works across midnight.
pub fn in_hours(from: &str, to: &str, now: u32) -> bool {
    match (minutes(from), minutes(to)) {
        (Some(a), Some(b)) if a < b => (a..b).contains(&now),
        (Some(a), Some(b)) if a > b => now >= a || now < b,
        _ => false,
    }
}

/// Minutes until the schedule next turns on or off.
pub fn until_change(from: &str, to: &str, now: u32) -> Option<u32> {
    let gap = |t: u32| (t + 1440 - now - 1) % 1440 + 1;
    let (a, b) = (minutes(from)?, minutes(to)?);
    (a != b).then(|| gap(a).min(gap(b)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hours() {
        let q = |h: u32, m: u32| in_hours("23:00", "07:30", h * 60 + m);
        assert!(q(23, 0) && q(2, 0) && q(7, 29));
        assert!(!q(7, 30) && !q(12, 0) && !q(22, 59));
        assert!(in_hours("09:00", "17:00", 600) && !in_hours("09:00", "17:00", 1020));
        assert!(!in_hours("09:00", "09:00", 540) && !in_hours("x", "09:00", 540) && !in_hours("25:00", "09:00", 540));
        assert_eq!(until_change("23:00", "07:30", 22 * 60), Some(60));
        assert_eq!(until_change("23:00", "07:30", 23 * 60), Some(510));
        assert_eq!(until_change("23:00", "07:30", 7 * 60 + 30), Some(930));
    }
    #[test]
    fn night_light_bytes() {
        let mut off = vec![0u8; 41];
        off[18] = 0x13;
        off[10] = 0xff;
        off[11] = 7;
        let on = night_flip(off.clone(), true);
        assert_eq!((on.len(), on[18], &on[23..25], on[10], on[11]), (43, 0x15, &[0x10u8, 0][..], 0xff, 8));
        let back = night_flip(on.clone(), false);
        assert_eq!((back.len(), back[18], back[11]), (41, 0x13, 9));
        assert_eq!(night_flip(on.clone(), true), on);
        assert_eq!(night_flip(vec![1, 2, 3], true), vec![1, 2, 3]);
    }
}

/// Against this PC's real screen, without changing anything: `cargo test -- --ignored`.
#[cfg(test)]
mod hardware {
    use super::*;
    #[test]
    #[ignore]
    fn brightness_and_capture() {
        let _ = std::thread::spawn(|| {
            let b = brightness();
            println!("brightness {b:?}");
            if let Some(b) = b {
                com();
                apply(&wmi().unwrap(), b).unwrap(); // the value it already has
                assert_eq!(brightness(), Some(b));
            }
            let p = img::grab(RECT { left: 0, top: 0, right: 64, bottom: 32 }).unwrap();
            assert_eq!((p.w, p.h, p.px.len()), (64, 32, 64 * 32 * 4));
            assert!(p.px.chunks_exact(4).all(|q| q[3] == 255));
            let back = img::decode(&img::encode_png(&p).unwrap(), None).unwrap();
            assert_eq!(back.px, p.px);
        })
        .join()
        .unwrap();
    }
}
