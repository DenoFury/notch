//! CPU, memory and battery, sampled only while something shows them.
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;

#[derive(Default)]
pub struct Sys {
    pub cpu: f32,
    pub ram: f32,
    pub battery: Option<(u8, bool)>, // percent, charging
    last: Option<(u64, u64)>,        // idle, total
    at: Option<std::time::Instant>,
    pub disk: f32,
    pub down: f64, // bytes per second
    pub up: f64,
    net: Option<(std::time::Instant, u64, u64)>,
}

fn ft(f: FILETIME) -> u64 {
    (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64
}

/// Bytes received and sent by the real network adapters.
fn traffic() -> (u64, u64) {
    use windows::Win32::NetworkManagement::IpHelper::*;
    unsafe {
        let mut t = std::ptr::null_mut();
        if GetIfTable2(&mut t).is_err() || t.is_null() {
            return (0, 0);
        }
        let rows = std::slice::from_raw_parts((*t).Table.as_ptr(), (*t).NumEntries as usize);
        // bit 0: a real adapter (the filter layers on top of it report the same bytes again)
        let r = rows.iter().filter(|r| r.InterfaceAndOperStatusFlags._bitfield & 1 != 0).fold((0, 0), |a, r| (a.0 + r.InOctets, a.1 + r.OutOctets));
        FreeMibTable(t as _);
        r
    }
}

impl Sys {
    /// Disk space and network speed, for the System widget.
    pub fn sample_more(&mut self) {
        let (mut free, mut total) = (0u64, 0u64);
        unsafe {
            if windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(windows_core::w!("C:\\"), None, Some(&mut total), Some(&mut free)).is_ok() && total > 0 {
                self.disk = 100.0 * (1.0 - free as f32 / total as f32);
            }
        }
        let t = std::time::Instant::now();
        let dt = self.net.map(|n| (t - n.0).as_secs_f64());
        if dt.is_some_and(|d| d < 0.5) {
            return;
        }
        let (r, s) = traffic();
        if let (Some(dt), Some((_, r0, s0))) = (dt, self.net) {
            // after a long pause the average would be meaningless
            if dt < 10.0 {
                self.down = r.saturating_sub(r0) as f64 / dt;
                self.up = s.saturating_sub(s0) as f64 / dt;
            }
        }
        self.net = Some((t, r, s));
    }

    pub fn read_battery(&mut self) {
        let mut p = SYSTEM_POWER_STATUS::default();
        if unsafe { GetSystemPowerStatus(&mut p) }.is_ok() {
            self.battery = if p.BatteryFlag & 128 != 0 || p.BatteryLifePercent > 100 { None } else { Some((p.BatteryLifePercent, p.ACLineStatus == 1)) };
        }
    }

    /// The island and the desktop both ask; an average over a few milliseconds would only be noise.
    pub fn sample(&mut self) {
        if self.at.is_some_and(|t| t.elapsed().as_millis() < 500) {
            return;
        }
        self.at = Some(std::time::Instant::now());
        unsafe {
            let (mut i, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
            if GetSystemTimes(Some(&mut i), Some(&mut k), Some(&mut u)).is_ok() {
                let (idle, total) = (ft(i), ft(k) + ft(u));
                if let Some((li, lt)) = self.last {
                    let dt = total.saturating_sub(lt);
                    if dt > 0 {
                        self.cpu = 100.0 * (1.0 - idle.saturating_sub(li) as f32 / dt as f32);
                    }
                }
                self.last = Some((idle, total));
            }
            let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
            if GlobalMemoryStatusEx(&mut m).is_ok() {
                self.ram = m.dwMemoryLoad as f32;
            }
        }
        self.read_battery();
    }
}
