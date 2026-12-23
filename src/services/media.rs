//! Now playing, from Windows' media sessions. Runs on its own thread and only wakes on events.
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use windows::Foundation::TypedEventHandler;
use windows::Media::Control::*;
use windows::Storage::Streams::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows_core::{Interface, Result, HSTRING};

pub const ART: u32 = 192;

pub enum Cmd {
    Refresh,
    Toggle,
    Next,
    Prev,
    Seek(f64),
}

pub struct Art {
    pub px: Vec<u8>,
    pub color: [f32; 3],
    /// Of its left and right half, for the glow.
    pub sides: [[f32; 3]; 2],
}

#[derive(Clone, Default)]
pub struct MediaInfo {
    pub has: bool,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub playing: bool,
    pub art: Option<Arc<Art>>,
    pub art_id: u64,
    /// Seconds into the song when `at` was taken, and its length (0 = unknown).
    pub position: f64,
    pub duration: f64,
    pub at: Option<std::time::Instant>,
    pub app: String,
}

impl MediaInfo {
    /// Where the song is now, moving on while it plays.
    pub fn now(&self) -> f64 {
        let mut p = self.position;
        if self.playing {
            if let Some(at) = self.at {
                p += at.elapsed().as_secs_f64();
            }
        }
        if self.duration > 0.0 { p.min(self.duration) } else { p }
    }
}

pub fn start(hwnd: isize, shared: Arc<Mutex<MediaInfo>>) -> Sender<Cmd> {
    let (tx, rx) = channel();
    let tx2 = tx.clone();
    thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        if let Err(e) = run(hwnd, shared, rx, tx2) {
            crate::log::write(&format!("media thread: {e:?}"));
        }
    });
    tx
}

struct Current {
    session: GlobalSystemMediaTransportControlsSession,
    app: HSTRING,
    t_props: i64,
    t_play: i64,
    t_time: i64,
}

fn run(hwnd: isize, shared: Arc<Mutex<MediaInfo>>, rx: Receiver<Cmd>, tx: Sender<Cmd>) -> Result<()> {
    let mgr = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()?.join()?;
    let t = tx.clone();
    mgr.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
        let _ = t.send(Cmd::Refresh);
        Ok(())
    }))?;
    let t = tx.clone();
    mgr.SessionsChanged(&TypedEventHandler::new(move |_, _| {
        let _ = t.send(Cmd::Refresh);
        Ok(())
    }))?;
    let wic: IWICImagingFactory = unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)? };

    let mut cur: Option<Current> = None;
    let mut last_key = String::new();
    let mut art: Option<Arc<Art>> = None;
    let mut art_id = 0u64;
    let _ = tx.send(Cmd::Refresh);

    for cmd in rx {
        match cmd {
            Cmd::Refresh => {
                let session = mgr.GetCurrentSession().ok();
                // Follow the current session's own events; drop the old ones.
                let same = match (&cur, &session) {
                    (Some(c), Some(s)) => s.SourceAppUserModelId().map(|a| a == c.app).unwrap_or(false),
                    (None, None) => true,
                    _ => false,
                };
                if !same {
                    if let Some(c) = cur.take() {
                        let _ = c.session.RemoveMediaPropertiesChanged(c.t_props);
                        let _ = c.session.RemovePlaybackInfoChanged(c.t_play);
                        let _ = c.session.RemoveTimelinePropertiesChanged(c.t_time);
                    }
                    if let Some(s) = &session {
                        let t = tx.clone();
                        let t_props = s.MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
                            let _ = t.send(Cmd::Refresh);
                            Ok(())
                        }))?;
                        let t = tx.clone();
                        let t_play = s.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
                            let _ = t.send(Cmd::Refresh);
                            Ok(())
                        }))?;
                        let t = tx.clone();
                        let t_time = s.TimelinePropertiesChanged(&TypedEventHandler::new(move |_, _| {
                            let _ = t.send(Cmd::Refresh);
                            Ok(())
                        }))?;
                        cur = Some(Current { session: s.clone(), app: s.SourceAppUserModelId().unwrap_or_default(), t_props, t_play, t_time });
                    }
                }
                let mut info = MediaInfo::default();
                if let Some(s) = &session {
                    if let Ok(p) = s.TryGetMediaPropertiesAsync().and_then(|a| a.join()) {
                        info.title = p.Title().map(|h| h.to_string_lossy()).unwrap_or_default();
                        info.artist = p.Artist().map(|h| h.to_string_lossy()).unwrap_or_default();
                        info.album = p.AlbumTitle().map(|h| h.to_string_lossy()).unwrap_or_default();
                        let key = format!("{}\u{1}{}", info.title, info.artist);
                        let thumb = p.Thumbnail().ok();
                        if key != last_key || (art.is_none() && thumb.is_some()) {
                            art = thumb.and_then(|t| decode(&wic, &t).map_err(|e| crate::log::write(&format!("art: {e:?}"))).ok()).map(Arc::new);
                            art_id += 1;
                            last_key = key;
                        }
                    }
                    info.playing = s
                        .GetPlaybackInfo()
                        .and_then(|i| i.PlaybackStatus())
                        .map(|st| st == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
                        .unwrap_or(false);
                    if let Ok(tl) = s.GetTimelineProperties() {
                        let ticks = |r: windows_core::Result<windows::Foundation::TimeSpan>| r.map(|t| t.duration as f64 / 1e7).unwrap_or(0.0);
                        info.position = ticks(tl.Position());
                        info.duration = (ticks(tl.EndTime()) - ticks(tl.StartTime())).max(0.0);
                        // Position is as of LastUpdatedTime; move it on to now
                        if let Ok(upd) = tl.LastUpdatedTime() {
                            let now = unsafe { windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() };
                            let now = ((now.dwHighDateTime as i64) << 32 | now.dwLowDateTime as i64) as f64;
                            let lag = (now - upd.universal_time as f64) / 1e7;
                            if info.playing && lag > 0.0 && lag < 3600.0 && upd.universal_time > 0 {
                                info.position += lag;
                            }
                        }
                        info.at = Some(std::time::Instant::now());
                    }
                    info.app = s.SourceAppUserModelId().map(|h| h.to_string_lossy()).unwrap_or_default();
                    info.has = !info.title.is_empty();
                }
                if !info.has {
                    art = None;
                    last_key.clear();
                }
                info.art = art.clone();
                info.art_id = art_id;
                *shared.lock().unwrap() = info;
                unsafe {
                    let _ = PostMessageW(Some(HWND(hwnd as _)), crate::app::WM_MEDIA, WPARAM(0), LPARAM(0));
                }
            }
            Cmd::Seek(secs) => {
                if let Some(c) = &cur {
                    let _ = c.session.TryChangePlaybackPositionAsync((secs * 1e7) as i64).and_then(|a| a.join());
                }
            }
            Cmd::Toggle | Cmd::Next | Cmd::Prev => {
                if let Some(c) = &cur {
                    let r = match cmd {
                        Cmd::Toggle => c.session.TryTogglePlayPauseAsync(),
                        Cmd::Next => c.session.TrySkipNextAsync(),
                        _ => c.session.TrySkipPreviousAsync(),
                    };
                    let _ = r.and_then(|a| a.join());
                }
            }
        }
    }
    Ok(())
}

/// Album art: read the stream, crop to a square, scale to ART×ART premultiplied BGRA, and pick a glow colour.
fn decode(wic: &IWICImagingFactory, r: &IRandomAccessStreamReference) -> Result<Art> {
    let s = r.OpenReadAsync()?.join()?;
    let size = s.Size()? as u32;
    if size == 0 || size > 20_000_000 {
        return Err(E_FAIL.into());
    }
    let input: IInputStream = s.cast()?;
    let rd = DataReader::CreateDataReader(&input)?;
    rd.LoadAsync(size)?.join()?;
    let mut buf = vec![0u8; size as usize];
    rd.ReadBytes(&mut buf)?;
    let mut px = vec![0u8; (ART * ART * 4) as usize];
    unsafe {
        let st = wic.CreateStream()?;
        st.InitializeFromMemory(&buf)?;
        let dec = wic.CreateDecoderFromStream(&st, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
        let fr = dec.GetFrame(0)?;
        let (mut w, mut h) = (0u32, 0u32);
        fr.GetSize(&mut w, &mut h)?;
        let side = w.min(h).max(1);
        let clip = wic.CreateBitmapClipper()?;
        clip.Initialize(&fr, &WICRect { X: ((w - side) / 2) as i32, Y: ((h - side) / 2) as i32, Width: side as i32, Height: side as i32 })?;
        let sc = wic.CreateBitmapScaler()?;
        sc.Initialize(&clip, ART, ART, WICBitmapInterpolationModeHighQualityCubic)?;
        let cv = wic.CreateFormatConverter()?;
        cv.Initialize(&sc, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        cv.CopyPixels(std::ptr::null(), ART * 4, &mut px)?;
    }
    Ok(Art { color: glow_color(&px, 0, ART), sides: [glow_color(&px, 0, ART / 2), glow_color(&px, ART / 2, ART)], px })
}

/// Average of the colourful pixels, pushed to full brightness so the glow reads on black.
/// Looks at the columns `from..to` only.
fn glow_color(px: &[u8], from: u32, to: u32) -> [f32; 3] {
    let (mut r, mut g, mut b, mut wsum) = (0f32, 0f32, 0f32, 0f32);
    for (i, p) in px.chunks_exact(4).enumerate().step_by(7) {
        if !(from..to).contains(&(i as u32 % ART)) {
            continue;
        }
        let (pb, pg, pr) = (p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0);
        let mx = pr.max(pg).max(pb);
        let mn = pr.min(pg).min(pb);
        let sat = if mx > 0.0 { (mx - mn) / mx } else { 0.0 };
        let w = sat * sat * mx + 0.002;
        r += pr * w;
        g += pg * w;
        b += pb * w;
        wsum += w;
    }
    let (r, g, b) = (r / wsum, g / wsum, b / wsum);
    let mx = r.max(g).max(b).max(0.001);
    let k = 1.0 / mx;
    [(r * k * 0.85 + 0.15).min(1.0), (g * k * 0.85 + 0.15).min(1.0), (b * k * 0.85 + 0.15).min(1.0)]
}

/// Test builds only: a made-up song, so screenshots don't show what someone really listens to.
#[cfg(debug_assertions)]
pub fn made_up(playing: bool) -> MediaInfo {
    let art = crate::config::test_path("cover.png").and_then(|f| std::fs::read(f).ok()).and_then(|b| crate::services::img::decode(&b, Some((ART, ART))).ok()).map(|p| Arc::new(Art { color: glow_color(&p.px, 0, ART), sides: [glow_color(&p.px, 0, ART / 2), glow_color(&p.px, ART / 2, ART)], px: p.px }));
    MediaInfo { has: true, title: "Midnight Drive".into(), artist: "Nova Lane".into(), album: "Neon Coast".into(), playing, art, art_id: 777, position: 83.0, duration: 214.0, at: Some(std::time::Instant::now()), app: "made up".into() }
}
