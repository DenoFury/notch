//! Clipboard history (text and pictures) and snippets, encrypted for this Windows account.
//!
//! `clipboard.bin` / `snippets.bin` keep the 2.5.x format. A picture is an extra item with an `image`
//! id; its PNG lives encrypted in `clips/<id>.bin` and is only read when it is shown or copied.
use super::img::{self, Pixels};
use super::secret;
use serde_json::{json, Value};
use std::path::PathBuf;
use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows_core::{w, PCWSTR};

const CF_DIB: u32 = 8;
const CF_UNICODETEXT: u32 = 13;
const MAX_TEXT: usize = 10_000;
const MAX_IMAGE: usize = 200 << 20;
const KEEP_IMAGES: usize = 24;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Clip {
    pub text: String,
    pub time: f64,
    pub pinned: bool,
    /// Picture id, or empty for text.
    pub image: String,
    pub w: u32,
    pub h: u32,
}

/// What a clipboard change held.
pub enum Taken {
    Text(String),
    Png(Vec<u8>),
    Dib(Vec<u8>),
}

fn fmt(name: PCWSTR) -> u32 {
    unsafe { RegisterClipboardFormatW(name) }
}

struct Open;
impl Open {
    fn new(owner: Option<HWND>) -> Option<Open> {
        // another app may hold it for a moment
        for i in 0..6 {
            if unsafe { OpenClipboard(owner) }.is_ok() {
                return Some(Open);
            }
            std::thread::sleep(std::time::Duration::from_millis(2 << i));
        }
        None
    }
}
impl Drop for Open {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

/// Copy a clipboard format's bytes. The clipboard must be open.
fn bytes(format: u32, max: usize) -> Option<Vec<u8>> {
    unsafe {
        let g = HGLOBAL(GetClipboardData(format).ok()?.0);
        let n = GlobalSize(g);
        if n == 0 || n > max {
            return None;
        }
        let p = GlobalLock(g) as *const u8;
        if p.is_null() {
            return None;
        }
        let v = std::slice::from_raw_parts(p, n).to_vec();
        let _ = GlobalUnlock(g);
        Some(v)
    }
}

fn utf16(b: &[u8]) -> String {
    let u: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
    String::from_utf16_lossy(&u)
}

pub fn text() -> Option<String> {
    let _o = Open::new(None)?;
    bytes(CF_UNICODETEXT, 8 << 20).map(|b| utf16(&b))
}

/// Read a clipboard change, unless the app that copied asked for it not to be kept (password managers).
pub fn take(images: bool) -> Option<Taken> {
    unsafe {
        let _o = Open::new(None)?;
        for f in [w!("ExcludeClipboardContentFromMonitorProcessing"), w!("Clipboard Viewer Ignore")] {
            if IsClipboardFormatAvailable(fmt(f)).is_ok() {
                return None;
            }
        }
        let history = fmt(w!("CanIncludeInClipboardHistory"));
        if IsClipboardFormatAvailable(history).is_ok() && bytes(history, 64).is_some_and(|b| b.iter().take(4).all(|x| *x == 0)) {
            return None;
        }
        // text wins: Word and Excel also offer a picture of the text
        if IsClipboardFormatAvailable(CF_UNICODETEXT).is_ok() {
            let t = utf16(&bytes(CF_UNICODETEXT, 64 << 20)?);
            return if t.trim().is_empty() { None } else { Some(Taken::Text(t.chars().take(MAX_TEXT).collect())) };
        }
        if !images {
            return None;
        }
        let png = fmt(w!("PNG"));
        if IsClipboardFormatAvailable(png).is_ok() {
            if let Some(b) = bytes(png, MAX_IMAGE) {
                return Some(Taken::Png(b));
            }
        }
        if IsClipboardFormatAvailable(CF_DIB).is_ok() {
            return bytes(CF_DIB, MAX_IMAGE).map(Taken::Dib);
        }
        None
    }
}

fn put(format: u32, data: &[u8]) -> bool {
    unsafe {
        let Ok(g) = GlobalAlloc(GMEM_MOVEABLE, data.len()) else { return false };
        let p = GlobalLock(g) as *mut u8;
        if p.is_null() {
            let _ = GlobalFree(Some(g));
            return false;
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
        let _ = GlobalUnlock(g);
        // on success the clipboard owns the memory
        if SetClipboardData(format, Some(HANDLE(g.0))).is_err() {
            let _ = GlobalFree(Some(g));
            return false;
        }
        true
    }
}

/// `owner` marks the change as ours, so the history doesn't record it again.
pub fn set_text(owner: HWND, s: &str) -> bool {
    let Some(_o) = Open::new(Some(owner)) else { return false };
    let b: Vec<u8> = crate::util::wide_z(s).iter().flat_map(|c| c.to_le_bytes()).collect();
    unsafe { EmptyClipboard().is_ok() && put(CF_UNICODETEXT, &b) }
}

/// Both as PNG (keeps transparency) and as a plain bitmap (every app reads it).
pub fn set_image(owner: HWND, png: &[u8], dib: &[u8]) -> bool {
    let Some(_o) = Open::new(Some(owner)) else { return false };
    unsafe { EmptyClipboard().is_ok() && put(fmt(w!("PNG")), png) && put(CF_DIB, dib) }
}

pub fn is_ours(owner: HWND) -> bool {
    unsafe { GetClipboardOwner().is_ok_and(|h| h == owner) }
}

// ------------------------------------------------------------------ pictures on disk

fn clip_dir() -> PathBuf {
    crate::config::data_dir().join("clips")
}

fn clip_file(id: &str) -> Option<PathBuf> {
    // ids are ours (hex), but they come back from a file: never let one name another path
    (!id.is_empty() && id.len() <= 32 && id.bytes().all(|b| b.is_ascii_hexdigit())).then(|| clip_dir().join(format!("{id}.bin")))
}

/// Encrypt a copied picture into `clips/`. Runs on a worker thread.
pub fn store_image(t: Taken) -> Option<Clip> {
    let (png, w, h) = match t {
        Taken::Png(b) => {
            let p = img::decode(&b, None).ok()?;
            (b, p.w, p.h)
        }
        Taken::Dib(b) => {
            let p = img::decode(&img::dib_to_bmp(&b)?, None).ok()?;
            drop(b);
            (img::encode_png(&p).ok()?, p.w, p.h)
        }
        Taken::Text(_) => return None,
    };
    let hash = png.iter().fold(0xcbf29ce484222325u64, |h, b| (h ^ *b as u64).wrapping_mul(0x100000001b3));
    let id = format!("{hash:016x}");
    let f = clip_file(&id)?;
    let _ = std::fs::create_dir_all(clip_dir());
    if !f.exists() && !secret::save(&f, &png) {
        return None;
    }
    Some(Clip { text: String::new(), time: super::reminders::now(), pinned: false, image: id, w, h })
}

pub fn load_png(id: &str) -> Option<Vec<u8>> {
    secret::unprotect(&std::fs::read(clip_file(id)?).ok()?)
}

pub fn thumb(id: &str, w: u32, h: u32) -> Option<Pixels> {
    img::decode(&load_png(id)?, Some((w, h))).ok()
}

// ------------------------------------------------------------------ history

pub struct History {
    pub items: Vec<Clip>,
    pub dirty: bool,
}

fn file() -> PathBuf {
    crate::config::data_dir().join("clipboard.bin")
}

impl History {
    pub fn load() -> History {
        let items: Vec<Clip> = secret::load_list(&file())
            .iter()
            .map(|v| Clip {
                text: v["text"].as_str().unwrap_or("").to_string(),
                time: v["time"].as_f64().unwrap_or(0.0),
                pinned: v["pinned"].as_bool().unwrap_or(false),
                image: v["image"].as_str().unwrap_or("").to_string(),
                w: v["w"].as_u64().unwrap_or(0) as u32,
                h: v["h"].as_u64().unwrap_or(0) as u32,
            })
            .filter(|c| !c.text.is_empty() || clip_file(&c.image).is_some_and(|f| f.exists()))
            .collect();
        // pictures nothing refers to any more (a crash between two saves)
        if let Ok(d) = std::fs::read_dir(clip_dir()) {
            for e in d.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if let Some(id) = name.strip_suffix(".bin") {
                    if !items.iter().any(|c| c.image == id) {
                        let _ = std::fs::remove_file(e.path());
                    }
                }
            }
        }
        History { items, dirty: false }
    }

    pub fn save(&mut self) {
        let v: Vec<Value> = self
            .items
            .iter()
            .map(|c| {
                let mut o = json!({"text": c.text, "time": c.time, "pinned": c.pinned});
                if !c.image.is_empty() {
                    o["image"] = json!(c.image);
                    o["w"] = json!(c.w);
                    o["h"] = json!(c.h);
                }
                o
            })
            .collect();
        secret::save(&file(), &serde_json::to_vec(&v).unwrap_or_default());
        self.dirty = false;
    }

    pub fn add(&mut self, mut c: Clip, keep: usize) {
        if let Some(i) = self.items.iter().position(|x| x.text == c.text && x.image == c.image) {
            c.pinned = self.items.remove(i).pinned;
        }
        self.items.insert(0, c);
        let (mut n, mut pics) = (0, 0);
        let mut gone = Vec::new();
        self.items.retain(|x| {
            if x.pinned {
                return true;
            }
            n += 1;
            pics += !x.image.is_empty() as usize;
            let stay = n <= keep && (x.image.is_empty() || pics <= KEEP_IMAGES);
            if !stay {
                gone.push(x.image.clone());
            }
            stay
        });
        gone.iter().for_each(|g| forget(g));
        self.dirty = true;
    }

    pub fn add_text(&mut self, text: String, keep: usize) {
        self.add(Clip { text, time: super::reminders::now(), pinned: false, image: String::new(), w: 0, h: 0 }, keep);
    }

    pub fn pin(&mut self, i: usize) {
        if let Some(c) = self.items.get_mut(i) {
            c.pinned = !c.pinned;
            self.dirty = true;
        }
    }

    pub fn remove(&mut self, i: usize) {
        if i < self.items.len() {
            forget(&self.items.remove(i).image);
            self.dirty = true;
        }
    }

    /// Everything except what's pinned.
    pub fn clear(&mut self) {
        self.items.retain(|c| {
            if !c.pinned {
                forget(&c.image);
            }
            c.pinned
        });
        self.dirty = true;
    }
}

fn forget(id: &str) {
    if let Some(f) = clip_file(id) {
        let _ = std::fs::remove_file(f);
    }
}

// ------------------------------------------------------------------ snippets

pub struct Snippets {
    pub items: Vec<(String, f64)>,
}

fn snip_file() -> PathBuf {
    crate::config::data_dir().join("snippets.bin")
}

impl Snippets {
    pub fn load() -> Snippets {
        let items = secret::load_list(&snip_file()).iter().filter_map(|v| Some((v["text"].as_str()?.to_string(), v["time"].as_f64().unwrap_or(0.0)))).collect();
        Snippets { items }
    }
    fn save(&self) {
        let v: Vec<Value> = self.items.iter().map(|(t, at)| json!({"text": t, "time": at})).collect();
        secret::save(&snip_file(), &serde_json::to_vec(&v).unwrap_or_default());
    }
    pub fn has(&self, t: &str) -> bool {
        self.items.iter().any(|i| i.0 == t.trim())
    }
    pub fn add(&mut self, t: &str) {
        let t = t.trim();
        if !t.is_empty() && !self.has(t) {
            self.items.insert(0, (t.to_string(), super::reminders::now()));
            self.save();
        }
    }
    pub fn remove(&mut self, i: usize) {
        if i < self.items.len() {
            self.items.remove(i);
            self.save();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::*;
    use windows::Win32::System::StationsAndDesktops::*;
    use windows::Win32::UI::WindowsAndMessaging::*;

    fn picture() -> Pixels {
        // red on top, blue below: shows a flipped or swapped-colour result
        let (w, h) = (6u32, 4u32);
        let px = (0..h).flat_map(|y| (0..w).flat_map(move |_| if y < 2 { [0, 0, 255, 255] } else { [255, 0, 0, 255] })).collect();
        Pixels { px, w, h }
    }

    /// Everything that touches the clipboard, in a private window station with its own clipboard,
    /// so the tests never see or replace what the person using this PC has copied.
    #[test]
    fn round_trip() {
        unsafe {
            let dir = std::env::temp_dir().join(format!("notch-test-{}", std::process::id()));
            std::env::set_var("NOTCH_DATA", &dir);
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let ws = CreateWindowStationW(None, 0, 0x37F, None).expect("window station");
            SetProcessWindowStation(ws).unwrap();
            let d = CreateDesktopW(w!("notch-test"), None, None, DESKTOP_CONTROL_FLAGS(0), 0x1FF, None).expect("desktop");
            SetThreadDesktop(d).unwrap();
            let hwnd = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), None, WS_POPUP, 0, 0, 0, 0, None, None, None, None).unwrap();

            // text
            assert!(take(true).is_none(), "the private clipboard starts empty");
            assert!(set_text(hwnd, "héllo 👋"));
            assert!(is_ours(hwnd));
            assert!(matches!(take(true), Some(Taken::Text(t)) if t == "héllo 👋"));

            // a picture, as PNG and as a plain bitmap
            let p = picture();
            let png = img::encode_png(&p).unwrap();
            assert!(set_image(hwnd, &png, &img::to_dib(&p)));
            assert!(take(false).is_none(), "pictures are skipped when turned off");
            let Some(t @ Taken::Png(_)) = take(true) else { panic!("no png") };
            let c = store_image(t).unwrap();
            assert_eq!((c.w, c.h), (6, 4));
            let on_disk = std::fs::read(clip_file(&c.image).unwrap()).unwrap();
            assert!(!on_disk.windows(4).any(|b| b == b"\x89PNG"), "stored encrypted");
            assert_eq!(thumb(&c.image, 6, 4).unwrap().px, p.px);
            {
                let _o = Open::new(Some(hwnd)).unwrap();
                EmptyClipboard().unwrap();
                assert!(put(CF_DIB, &img::to_dib(&p)));
            }
            let Some(t @ Taken::Dib(_)) = take(true) else { panic!("no dib") };
            let c2 = store_image(t).unwrap();
            assert_eq!(thumb(&c2.image, 6, 4).unwrap().px, p.px, "same way up, same colours");

            // password managers
            {
                let _o = Open::new(Some(hwnd)).unwrap();
                EmptyClipboard().unwrap();
                put(CF_UNICODETEXT, &[b'x', 0, 0, 0]);
                put(fmt(w!("ExcludeClipboardContentFromMonitorProcessing")), &[1, 0, 0, 0]);
            }
            assert!(take(true).is_none(), "excluded copies are not kept");

            // history: limit, pins, duplicates, clean-up on disk
            let mut h = History { items: Vec::new(), dirty: false };
            h.add(c.clone(), 3);
            h.pin(0);
            for t in ["a", "b", "c", "d", "b"] {
                h.add_text(t.into(), 3);
            }
            let texts: Vec<_> = h.items.iter().map(|c| c.text.as_str()).collect();
            assert_eq!(texts, ["b", "d", "c", ""]);
            h.save();
            assert_eq!(History::load().items, h.items);
            h.clear();
            assert_eq!(h.items.len(), 1, "pinned survives");
            h.remove(0);
            assert!(!clip_file(&c.image).unwrap().exists(), "the picture is deleted with its entry");
            assert!(clip_file("..\\settings").is_none());

            // an unreadable file is set aside, not lost
            std::fs::write(file(), b"not encrypted").unwrap();
            assert!(History::load().items.is_empty());
            assert!(file().with_extension("old").exists());
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}
