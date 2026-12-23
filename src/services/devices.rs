//! Ping, Bluetooth batteries and time at the computer, for their widgets.
use serde_json::{json, Value};
use std::net::ToSocketAddrs;
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Foundation::*;
use windows::Win32::NetworkManagement::IpHelper::*;
use windows_core::{GUID, PCWSTR};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ping {
    /// Average and jitter, unless nothing came back.
    pub ms: Option<(f64, f64)>,
    pub loss: u32,
}

/// Five echoes to a host. Takes a second or two.
pub fn ping(host: &str) -> Ping {
    let none = Ping { ms: None, loss: 100 };
    let Some(ip) = (host, 0u16).to_socket_addrs().ok().and_then(|mut a| {
        a.find_map(|a| match a.ip() {
            std::net::IpAddr::V4(v) => Some(u32::from_ne_bytes(v.octets())),
            _ => None,
        })
    }) else {
        return none;
    };
    let mut times = Vec::new();
    unsafe {
        let Ok(h) = IcmpCreateFile() else { return none };
        let data = [0u8; 32];
        for _ in 0..5 {
            let mut reply = [0u64; 32]; // aligned room for the answer
            let n = IcmpSendEcho(h, ip, data.as_ptr() as _, data.len() as u16, None, reply.as_mut_ptr() as _, size_of_val(&reply) as u32, 1000);
            let r = &*(reply.as_ptr() as *const ICMP_ECHO_REPLY);
            if n > 0 && r.Status == 0 {
                times.push(r.RoundTripTime as f64);
            }
            std::thread::sleep(std::time::Duration::from_millis(150));
        }
        let _ = IcmpCloseHandle(h);
    }
    summary(&times, 5)
}

fn summary(t: &[f64], sent: u32) -> Ping {
    let loss = (sent - t.len() as u32) * 100 / sent;
    if t.is_empty() {
        return Ping { ms: None, loss };
    }
    let jitter = t.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f64>() / (t.len() - 1).max(1) as f64;
    Ping { ms: Some((t.iter().sum::<f64>() / t.len() as f64, jitter)), loss }
}

/// Name and percent of the connected Bluetooth devices that report a battery.
pub fn batteries() -> Vec<(String, u8)> {
    const LEVEL: DEVPROPKEY = DEVPROPKEY { fmtid: GUID::from_u128(0x104EA319_6EE2_4701_BD47_8DDBF425BBE5), pid: 2 };
    const NAME: DEVPROPKEY = DEVPROPKEY { fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0), pid: 14 };
    if crate::config::testing() {
        return vec![("Headphones".into(), 80), ("Mouse".into(), 64)];
    }
    let mut out: Vec<(String, u8)> = Vec::new();
    unsafe {
        let Ok(set) = SetupDiGetClassDevsW(None, PCWSTR::null(), None, DIGCF_PRESENT | DIGCF_ALLCLASSES) else { return out };
        let mut d = SP_DEVINFO_DATA { cbSize: size_of::<SP_DEVINFO_DATA>() as u32, ..Default::default() };
        for i in 0.. {
            if SetupDiEnumDeviceInfo(set, i, &mut d).is_err() {
                break;
            }
            let (mut kind, mut level, mut name) = (Default::default(), [0u8; 1], [0u8; 512]);
            if SetupDiGetDevicePropertyW(set, &d, &LEVEL, &mut kind, Some(&mut level), None, 0).is_err() {
                continue;
            }
            if SetupDiGetDevicePropertyW(set, &d, &NAME, &mut kind, Some(&mut name), None, 0).is_ok() {
                let n: Vec<u16> = name.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
                let n = String::from_utf16_lossy(&n);
                if !n.is_empty() && level[0] <= 100 && !out.iter().any(|o| o.0 == n) {
                    out.push((n, level[0]));
                }
            }
        }
        let _ = SetupDiDestroyDeviceInfoList(set);
    }
    out
}

// ------------------------------------------------------------------ time at the computer (`usage.json`)

pub const T_USAGE: usize = 19;

#[derive(Default)]
pub struct Usage {
    data: serde_json::Map<String, Value>,
}

fn file() -> std::path::PathBuf {
    crate::config::data_dir().join("usage.json")
}

fn today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

/// Seconds since the last key press or mouse move.
fn idle() -> u32 {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut l = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    unsafe {
        let _ = GetLastInputInfo(&mut l);
        windows::Win32::System::SystemInformation::GetTickCount().wrapping_sub(l.dwTime) / 1000
    }
}

impl Usage {
    pub fn load() -> Usage {
        let data = std::fs::read(file()).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).and_then(|v| v.as_object().cloned()).unwrap_or_default();
        Usage { data }
    }

    /// Seconds at the computer today, and with something in full screen.
    pub fn today(&self) -> (u64, u64) {
        let d = self.data.get(&today());
        let n = |k: &str| d.and_then(|d| d[k].as_u64()).unwrap_or(0);
        (n("active"), n("play"))
    }

    /// Another minute has passed.
    pub fn minute(&mut self, playing: bool, full: bool) {
        let (mut active, mut play) = self.today();
        if idle() < 120 || playing {
            active += 60;
        }
        if full {
            play += 60;
        }
        self.data.insert(today(), json!({"active": active, "play": play}));
        // a month is enough
        let mut days: Vec<String> = self.data.keys().cloned().collect();
        days.sort();
        for old in days.iter().take(days.len().saturating_sub(30)) {
            self.data.remove(old);
        }
        let tmp = file().with_extension("json.tmp");
        let _ = std::fs::write(&tmp, serde_json::to_vec(&self.data).unwrap_or_default()).and_then(|_| std::fs::rename(&tmp, file()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pings() {
        assert_eq!(summary(&[10.0, 14.0, 12.0], 5), Ping { ms: Some((12.0, 3.0)), loss: 40 });
        assert_eq!(summary(&[], 5), Ping { ms: None, loss: 100 });
        assert_eq!(ping("127.0.0.1").loss, 0, "this PC answers itself");
        assert_eq!(ping("no such host.invalid"), Ping { ms: None, loss: 100 });
        batteries(); // whatever is connected: it must not fail
    }
}
