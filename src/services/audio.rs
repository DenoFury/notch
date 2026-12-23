//! Volume changes (pushed by Windows, no polling) and the peak meter for the visualiser.
use windows::Win32::Foundation::*;
use windows::Win32::Media::Audio::Endpoints::*;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_DeviceDesc;
use windows::Win32::System::Com::StructuredStorage::PropVariantToUInt32;
use windows::Win32::Foundation::PROPERTYKEY;
use windows_core::{implement, Result, PCWSTR};

#[implement(IAudioEndpointVolumeCallback)]
struct Callback {
    hwnd: isize,
}

impl IAudioEndpointVolumeCallback_Impl for Callback_Impl {
    fn OnNotify(&self, data: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        if data.is_null() {
            return Ok(());
        }
        let d = unsafe { &*data };
        let vol = (d.fMasterVolume * 100.0).round() as usize;
        unsafe {
            let _ = PostMessageW(Some(HWND(self.hwnd as _)), crate::app::WM_VOL, WPARAM(vol), LPARAM(d.bMuted.as_bool() as isize));
        }
        Ok(())
    }
}

/// Tells the app when sound moves to another device.
#[implement(IMMNotificationClient)]
struct Devices {
    hwnd: isize,
}

impl IMMNotificationClient_Impl for Devices_Impl {
    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _: &PCWSTR) -> Result<()> {
        if flow == eRender && role == eConsole {
            unsafe {
                // waking monitors and docks send several: the timer restarts, so only the last one counts
                let _ = PostMessageW(Some(HWND(self.hwnd as _)), crate::app::WM_DEVICE, WPARAM(0), LPARAM(0));
            }
        }
        Ok(())
    }
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        Ok(())
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

/// Keep this for as long as the events are wanted.
pub struct DeviceWatch(IMMDeviceEnumerator, IMMNotificationClient);

impl DeviceWatch {
    pub fn new(hwnd: isize) -> Result<DeviceWatch> {
        unsafe {
            let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let cb: IMMNotificationClient = Devices { hwnd }.into();
            en.RegisterEndpointNotificationCallback(&cb)?;
            Ok(DeviceWatch(en, cb))
        }
    }
}

impl Drop for DeviceWatch {
    fn drop(&mut self) {
        unsafe {
            let _ = self.0.UnregisterEndpointNotificationCallback(&self.1);
        }
    }
}

/// "Headphones" rather than "Headphones (2- Some Audio Driver)", and whether they are headphones.
fn describe(dev: &IMMDevice) -> (String, bool) {
    let r = (|| -> Result<(String, bool)> {
        unsafe {
            let ps = dev.OpenPropertyStore(STGM_READ)?;
            let name = ps.GetValue(&PKEY_Device_DeviceDesc)?.to_string();
            let form = PropVariantToUInt32(&ps.GetValue(&PKEY_AudioEndpoint_FormFactor)?).unwrap_or(0);
            Ok((name, form == Headphones.0 as u32 || form == Headset.0 as u32))
        }
    })();
    r.ok().filter(|r| !r.0.is_empty()).unwrap_or(("Another device".into(), false))
}

pub struct Audio {
    pub id: String,
    pub name: String,
    pub headphones: bool,
    vol: IAudioEndpointVolume,
    meter: IAudioMeterInformation,
    cb: IAudioEndpointVolumeCallback,
}

impl Audio {
    pub fn new(hwnd: isize) -> Result<Self> {
        unsafe {
            let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let dev = en.GetDefaultAudioEndpoint(eRender, eConsole)?;
            let vol: IAudioEndpointVolume = dev.Activate(CLSCTX_ALL, None)?;
            let meter: IAudioMeterInformation = dev.Activate(CLSCTX_ALL, None)?;
            let cb: IAudioEndpointVolumeCallback = Callback { hwnd }.into();
            vol.RegisterControlChangeNotify(&cb)?;
            let id = dev.GetId().map(|p| {
                let s = p.to_string().unwrap_or_default();
                CoTaskMemFree(Some(p.0 as _));
                s
            })?;
            let (name, headphones) = describe(&dev);
            Ok(Self { id, name, headphones, vol, meter, cb })
        }
    }

    pub fn level(&self) -> (u32, bool) {
        unsafe {
            let v = self.vol.GetMasterVolumeLevelScalar().unwrap_or(0.0);
            let m = self.vol.GetMute().map(|b| b.as_bool()).unwrap_or(false);
            ((v * 100.0).round() as u32, m)
        }
    }

    pub fn set_level(&self, v: f32) {
        unsafe {
            let _ = self.vol.SetMasterVolumeLevelScalar(v.clamp(0.0, 1.0), std::ptr::null());
            if v > 0.0 {
                let _ = self.vol.SetMute(false, std::ptr::null());
            }
        }
    }

    pub fn set_mute(&self, m: bool) {
        unsafe {
            let _ = self.vol.SetMute(m, std::ptr::null());
        }
    }

    pub fn peak(&self) -> f32 {
        unsafe { self.meter.GetPeakValue().unwrap_or(0.0) }
    }
}

impl Drop for Audio {
    fn drop(&mut self) {
        unsafe {
            let _ = self.vol.UnregisterControlChangeNotify(&self.cb);
        }
    }
}
