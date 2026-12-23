//! Screen recording to MP4: Windows' screen capture into its H.264 encoder, on the graphics card
//! where there is one, with the microphone if wanted. Everything is created for a recording and freed after it.
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::*;
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
use windows::Win32::System::WinRT::Direct3D11::*;
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows_core::{Interface, Result, HSTRING};

const FPS: u32 = 30;

pub struct Recorder {
    pub since: Instant,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Recorder {
    /// Record this screen until `stop`; `done` gets the file, or None if it didn't work.
    pub fn start(screen: HMONITOR, mic: bool, done: impl FnOnce(Option<PathBuf>) + Send + 'static) -> Recorder {
        let stop = Arc::new(AtomicBool::new(false));
        let (flag, mon) = (stop.clone(), screen.0 as isize);
        let thread = std::thread::spawn(move || {
            super::controls::com();
            done(record(HMONITOR(mon as _), mic, &flag));
        });
        Recorder { since: Instant::now(), stop, thread: Some(thread) }
    }
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
    /// Stop and wait for the file to be written (when Notch quits).
    pub fn finish(mut self) {
        self.stop();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn record(screen: HMONITOR, mic: bool, stop: &AtomicBool) -> Option<PathBuf> {
    let dir = crate::config::test_path("videos").or_else(|| Some(super::controls::known_folder(&windows::Win32::UI::Shell::FOLDERID_Videos)?.join("Screen recordings")))?;
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(format!("Screen recording {}.mp4", chrono::Local::now().format("%Y-%m-%d %H.%M.%S")));
    let r = unsafe {
        MFStartup(MF_VERSION, MFSTARTUP_LITE).and_then(|_| {
            let r = capture(screen, mic, stop, &path);
            let _ = MFShutdown();
            r
        })
    };
    match r {
        Ok(()) => Some(path),
        Err(e) => {
            crate::log::write(&format!("recording: {e:?}"));
            let _ = std::fs::remove_file(&path); // unfinished, so it wouldn't play
            None
        }
    }
}

fn pair(a: u32, b: u32) -> u64 {
    (a as u64) << 32 | b as u64
}

unsafe fn video_type(kind: &windows_core::GUID, w: u32, h: u32) -> Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, kind)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, pair(w, h))?;
        t.SetUINT64(&MF_MT_FRAME_RATE, pair(FPS, 1))?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        Ok(t)
    }
}

const RATE: u32 = 48_000;

/// The microphone as 16-bit mono at 48 kHz; Windows converts it from whatever it really gives.
struct Mic {
    client: IAudioClient,
    packets: IAudioCaptureClient,
    /// Samples so far, which is also the time of the next one.
    written: u64,
}

impl Mic {
    fn open() -> Result<Mic> {
        unsafe {
            let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            // tests listen to the speakers' output instead: nobody's microphone is recorded
            let test = cfg!(debug_assertions) && crate::config::testing();
            let client: IAudioClient = all.GetDefaultAudioEndpoint(if test { eRender } else { eCapture }, eConsole)?.Activate(CLSCTX_ALL, None)?;
            let f = WAVEFORMATEX { wFormatTag: WAVE_FORMAT_PCM as u16, nChannels: 1, nSamplesPerSec: RATE, nAvgBytesPerSec: RATE * 2, nBlockAlign: 2, wBitsPerSample: 16, cbSize: 0 };
            let flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY | if test { AUDCLNT_STREAMFLAGS_LOOPBACK } else { 0 };
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 5_000_000, 0, &f, None)?; // room for half a second
            let packets = client.GetService()?;
            client.Start()?;
            Ok(Mic { client, packets, written: 0 })
        }
    }

    /// What came in since the last call.
    fn read(&self) -> Vec<i16> {
        let mut out = Vec::new();
        unsafe {
            while self.packets.GetNextPacketSize().is_ok_and(|n| n > 0) {
                let (mut p, mut n, mut flags) = (std::ptr::null_mut(), 0u32, 0u32);
                if self.packets.GetBuffer(&mut p, &mut n, &mut flags, None, None).is_err() {
                    break;
                }
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || p.is_null() {
                    out.resize(out.len() + n as usize, 0);
                } else {
                    out.extend_from_slice(std::slice::from_raw_parts(p as *const i16, n as usize));
                }
                let _ = self.packets.ReleaseBuffer(n);
            }
        }
        #[cfg(debug_assertions)]
        if crate::config::testing() {
            // a made-up tone, as long as the time that passed
            out.clear();
        }
        out
    }

    fn write(&mut self, sink: &IMFSinkWriter, stream: u32, now: Duration) -> Result<()> {
        let mut s = self.read();
        let due = (now.as_secs_f64() * RATE as f64) as u64;
        #[cfg(debug_assertions)]
        if crate::config::testing() {
            s = (self.written..due.max(self.written)).map(|i| ((i as f64 * 440.0 * std::f64::consts::TAU / RATE as f64).sin() * 8000.0) as i16).collect();
        }
        // a microphone that fell silent or was unplugged leaves a gap: fill it, so picture and sound stay together
        let have = self.written + s.len() as u64;
        if have + (RATE / 2) as u64 <= due {
            s.resize(s.len() + (due - have) as usize, 0);
        }
        if s.is_empty() {
            return Ok(());
        }
        unsafe {
            let bytes = (s.len() * 2) as u32;
            let buf = MFCreateMemoryBuffer(bytes)?;
            let mut p = std::ptr::null_mut();
            buf.Lock(&mut p, None, None)?;
            std::ptr::copy_nonoverlapping(s.as_ptr() as *const u8, p, bytes as usize);
            buf.Unlock()?;
            buf.SetCurrentLength(bytes)?;
            let m = MFCreateSample()?;
            m.AddBuffer(&buf)?;
            m.SetSampleTime((self.written * 10_000_000 / RATE as u64) as i64)?;
            m.SetSampleDuration((s.len() as u64 * 10_000_000 / RATE as u64) as i64)?;
            self.written += s.len() as u64;
            sink.WriteSample(stream, &m)
        }
    }
}

impl Drop for Mic {
    fn drop(&mut self) {
        unsafe {
            let _ = self.client.Stop();
        }
    }
}

unsafe fn sound_type(kind: &windows_core::GUID) -> Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        t.SetGUID(&MF_MT_SUBTYPE, kind)?;
        t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE)?;
        t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 1)?;
        t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        Ok(t)
    }
}

unsafe fn capture(screen: HMONITOR, mic: bool, stop: &AtomicBool, path: &Path) -> Result<()> {
    unsafe {
        let (mut dev, mut ctx) = (None, None);
        D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut dev), None, Some(&mut ctx))?;
        let (dev, ctx) = (dev.ok_or(windows_core::Error::from(E_FAIL))?, ctx.ok_or(windows_core::Error::from(E_FAIL))?);
        let _ = dev.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true); // the encoder uses it too

        // what to capture
        let winrt: IDirect3DDevice = CreateDirect3D11DeviceFromDXGIDevice(&dev.cast::<IDXGIDevice>()?)?.cast()?;
        let item: GraphicsCaptureItem = windows_core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?.CreateForMonitor(screen)?;
        let size = item.Size()?;
        let (w, h) = (size.Width as u32 & !1, size.Height as u32 & !1); // H.264 wants even sizes
        let gone = Arc::new(AtomicBool::new(false));
        let g = gone.clone();
        item.Closed(&TypedEventHandler::new(move |_, _| {
            g.store(true, Ordering::Relaxed);
            Ok(())
        }))?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&winrt, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, size)?;
        let session = pool.CreateCaptureSession(&item)?;
        let _ = session.SetIsBorderRequired(false); // no yellow frame, where Windows allows it

        // where it goes
        let (mut token, mut manager) = (0u32, None);
        MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
        let manager = manager.ok_or(windows_core::Error::from(E_FAIL))?;
        manager.ResetDevice(&dev, token)?;
        let mut attrs = None;
        MFCreateAttributes(&mut attrs, 2)?;
        let attrs = attrs.ok_or(windows_core::Error::from(E_FAIL))?;
        attrs.SetUnknown(&MF_SINK_WRITER_D3D_MANAGER, &manager)?;
        attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
        let sink = MFCreateSinkWriterFromURL(&HSTRING::from(path.as_os_str()), None, &attrs)?;
        let out = video_type(&MFVideoFormat_H264, w, h)?;
        // about 8 Mbit/s for 1080p, enough to keep text sharp
        out.SetUINT32(&MF_MT_AVG_BITRATE, ((w as u64 * h as u64 * 4) as u32).clamp(3_000_000, 40_000_000))?;
        out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
        let stream = sink.AddStream(&out)?;
        sink.SetInputMediaType(stream, &video_type(&MFVideoFormat_RGB32, w, h)?, None)?;
        // no microphone, or not allowed: the picture alone is better than nothing
        let mut mic = if mic { Mic::open().map_err(|e| crate::log::write(&format!("recording: no microphone ({e:?})"))).ok() } else { None };
        let mut sound = 0;
        if mic.is_some() {
            let out = sound_type(&MFAudioFormat_AAC)?;
            out.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 16_000)?; // 128 kbit/s
            sound = sink.AddStream(&out)?;
            let pcm = sound_type(&MFAudioFormat_PCM)?;
            pcm.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 2)?;
            pcm.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, RATE * 2)?;
            sink.SetInputMediaType(sound, &pcm, None)?;
        }
        sink.BeginWriting()?;

        let desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            ..Default::default()
        };
        let write = |tex: &ID3D11Texture2D, at: Duration| -> Result<()> {
            let buf = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, tex, 0, false)?;
            buf.SetCurrentLength(buf.cast::<IMF2DBuffer>()?.GetContiguousLength()?)?;
            let s = MFCreateSample()?;
            s.AddBuffer(&buf)?;
            s.SetSampleTime((at.as_nanos() / 100) as i64)?;
            s.SetSampleDuration(10_000_000 / FPS as i64)?;
            sink.WriteSample(stream, &s)
        };

        session.StartCapture()?;
        let (mut t0, mut last, mut wrote) = (None::<Instant>, None::<ID3D11Texture2D>, Duration::ZERO);
        let started = Instant::now();
        while !stop.load(Ordering::Relaxed) && !gone.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(1000 / FPS as u64 - 1));
            if let Some(m) = &mut mic {
                match t0 {
                    Some(t) => m.write(&sink, sound, t.elapsed())?,
                    None => drop(m.read()), // the picture hasn't started
                }
            }
            let mut newest = None;
            while let Ok(f) = pool.TryGetNextFrame() {
                newest = Some(f);
            }
            if let Some(f) = newest {
                let src: ID3D11Texture2D = f.Surface()?.cast::<IDirect3DDxgiInterfaceAccess>()?.GetInterface()?;
                let mut tex = None;
                dev.CreateTexture2D(&desc, None, Some(&mut tex))?;
                let tex = tex.ok_or(windows_core::Error::from(E_FAIL))?;
                let part = D3D11_BOX { left: 0, top: 0, front: 0, right: w, bottom: h, back: 1 };
                ctx.CopySubresourceRegion(&tex, 0, 0, 0, 0, &src, 0, Some(&part));
                wrote = t0.get_or_insert_with(Instant::now).elapsed();
                write(&tex, wrote)?;
                last = Some(tex);
            } else if let (Some(t), Some(tex)) = (t0, &last) {
                // nothing moves on screen: repeat the picture once a second
                if t.elapsed() - wrote > Duration::from_secs(1) {
                    wrote = t.elapsed();
                    write(tex, wrote)?;
                }
            } else if started.elapsed() > Duration::from_secs(5) {
                return Err(windows_core::Error::new(E_FAIL, "no picture from the screen"));
            }
        }
        if let (Some(t), Some(tex)) = (t0, &last) {
            write(tex, t.elapsed().max(wrote + Duration::from_millis(1)))?;
        }
        let _ = session.Close();
        let _ = pool.Close();
        sink.Finalize()
    }
}
