//! Send to phone: a small page on your own Wi-Fi, opened by scanning a code.
//!
//! - It only runs after a click on the widget, and stops ten minutes after the last use.
//! - Its address holds a random code, so other devices on the network can't use it without scanning.
//! - From the phone: files are written to Downloads\From phone and put on the shelf, text goes to the
//!   clipboard. To the phone: the files on the shelf, and recent copies if you allow it.
use crate::app::{post, App, State};
use crate::island::popup::Popup;
use crate::ui::icons;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG};
use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};

pub const T_PHONE: usize = 24;
const IDLE: u64 = 10 * 60;
const MAX_FILE: u64 = 8 << 30;
const KEEP_FREE: u64 = 2 << 30; // never fill the disk
const PAGE: &str = include_str!("../../assets/phone.html");

/// What the page may show, replaced whenever it changes here.
#[derive(Default)]
struct Shared {
    files: Vec<String>,
    copies: Option<Vec<String>>,
}

struct Server {
    token: String,
    folder: PathBuf,
    shared: Mutex<Shared>,
    last: AtomicU64,
    busy: AtomicUsize,
    stop: AtomicBool,
}

pub struct Phone {
    srv: Arc<Server>,
    addr: SocketAddr,
    /// The code to scan: how many squares wide, and which are dark.
    pub code: (usize, Vec<bool>),
}

fn now() -> u64 {
    super::reminders::now() as u64
}

/// This PC's address on the local network. No packet is sent, Windows just picks the adapter.
fn lan() -> Ipv4Addr {
    if crate::config::test_path("").is_some() {
        return Ipv4Addr::LOCALHOST;
    }
    let a = UdpSocket::bind("0.0.0.0:0").and_then(|s| s.connect("192.168.0.1:9").and_then(|_| s.local_addr()));
    match a.map(|a| a.ip()) {
        Ok(std::net::IpAddr::V4(v)) => v,
        _ => Ipv4Addr::LOCALHOST,
    }
}

fn token() -> Option<String> {
    // capitals only: the code to scan stays small and easy to read
    const ABC: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let mut b = [0u8; 16]; // 80 bits
    unsafe { BCryptGenRandom(None, &mut b, BCRYPT_USE_SYSTEM_PREFERRED_RNG).ok().ok()? };
    Some(b.iter().map(|v| ABC[*v as usize % 32] as char).collect())
}

impl Phone {
    fn start(folder: PathBuf) -> Option<Phone> {
        let l = TcpListener::bind((lan(), 0)).map_err(|e| crate::log::write(&format!("phone: {e}"))).ok()?;
        let addr = l.local_addr().ok()?;
        let srv = Arc::new(Server { token: token()?, folder, shared: Default::default(), last: AtomicU64::new(now()), busy: AtomicUsize::new(0), stop: AtomicBool::new(false) });
        let url = format!("HTTP://{addr}/{}/", srv.token);
        let q = qrcodegen::QrCode::encode_text(&url, qrcodegen::QrCodeEcc::Low).ok()?;
        let n = q.size();
        let dark = (0..n * n).map(|i| q.get_module(i % n, i / n)).collect();
        let s = srv.clone();
        std::thread::spawn(move || {
            for c in l.incoming() {
                if s.stop.load(Ordering::Relaxed) {
                    return;
                }
                let Ok(c) = c else { continue };
                if s.busy.fetch_add(1, Ordering::Relaxed) >= 16 {
                    s.busy.fetch_sub(1, Ordering::Relaxed);
                    continue; // more at once than any phone needs
                }
                let s = s.clone();
                std::thread::spawn(move || {
                    let _ = c.set_read_timeout(Some(Duration::from_secs(30)));
                    let _ = c.set_write_timeout(Some(Duration::from_secs(30)));
                    let _ = s.serve(c);
                    s.busy.fetch_sub(1, Ordering::Relaxed);
                });
            }
        });
        #[cfg(debug_assertions)]
        if let Some(f) = crate::config::test_path("phone.txt") {
            let _ = std::fs::write(f, &url);
        }
        Some(Phone { srv, addr, code: (n as usize, dark) })
    }
}

impl Drop for Phone {
    fn drop(&mut self) {
        self.srv.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_millis(300)); // wake the listener
    }
}

/// A plain file name: no folders, no control or invisible direction characters (they can make
/// "photo<RLO>gpj.exe" look like a picture), no names Windows reserves.
fn safe_name(raw: &str) -> String {
    let n: String = raw
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_control() && !"<>:\"|?*".contains(*c) && !matches!(*c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}'))
        .take(150)
        .collect();
    let n = n.trim().trim_end_matches(['.', ' ']);
    let stem = n.split('.').next().unwrap_or("").trim().to_uppercase();
    let numbered = |p: &str| stem.strip_prefix(p).is_some_and(|r| r.chars().count() == 1 && r.chars().all(|c| c.is_ascii_digit() || "¹²³".contains(c)));
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") || numbered("COM") || numbered("LPT");
    if n.is_empty() || reserved { format!("file_{}", if n.is_empty() { "upload" } else { n }) } else { n.to_string() }
}

fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let (mut out, mut i) = (Vec::new(), 0);
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
        match (b[i], b.get(i + 1).and_then(|c| hex(*c)), b.get(i + 2).and_then(|c| hex(*c))) {
            (b'%', Some(a), Some(c)) => {
                out.push(a << 4 | c);
                i += 2;
            }
            (c, ..) => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn html(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

fn answer(c: &mut TcpStream, code: &str, kind: &str, extra: &str, len: u64) -> std::io::Result<()> {
    write!(
        c,
        "HTTP/1.1 {code}\r\nContent-Type: {kind}\r\nContent-Length: {len}\r\nConnection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nX-Frame-Options: DENY\r\n{extra}\r\n"
    )
}

fn say(c: &mut TcpStream, code: &str, text: &str) -> std::io::Result<()> {
    answer(c, code, "text/plain; charset=utf-8", "", text.len() as u64)?;
    c.write_all(text.as_bytes())
}

impl Server {
    fn serve(&self, mut c: TcpStream) -> std::io::Result<()> {
        let mut r = BufReader::new(c.try_clone()?);
        let mut head = String::new();
        // the request line and headers: never more than 16 KB
        let mut left = Read::by_ref(&mut r).take(16 << 10);
        loop {
            let from = head.len();
            if left.read_line(&mut head)? == 0 {
                return Ok(());
            }
            if head[from..].trim_end().is_empty() {
                break;
            }
        }
        let mut lines = head.lines();
        let mut first = lines.next().unwrap_or("").split(' ');
        let (method, target) = (first.next().unwrap_or(""), first.next().unwrap_or(""));
        let size = lines.filter_map(|l| l.split_once(':')).find(|h| h.0.eq_ignore_ascii_case("content-length")).and_then(|h| h.1.trim().parse::<u64>().ok()).unwrap_or(0);
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let (code, route) = path.trim_start_matches('/').split_once('/').unwrap_or((path.trim_start_matches('/'), ""));
        if !same(code, &self.token) {
            return say(&mut c, "404 Not Found", "Not found");
        }
        self.last.store(now(), Ordering::Relaxed);
        match (method, route) {
            ("GET", "") => {
                let p = self.page();
                answer(&mut c, "200 OK", "text/html; charset=utf-8", "Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'\r\n", p.len() as u64)?;
                c.write_all(p.as_bytes())
            }
            ("GET", f) if f.starts_with("file/") => {
                let file = f[5..].parse::<usize>().ok().and_then(|i| self.shared.lock().unwrap().files.get(i).cloned());
                let Some((p, f)) = file.and_then(|p| std::fs::File::open(&p).ok().map(|f| (p, f))) else { return say(&mut c, "404 Not Found", "Not found") };
                let len = f.metadata()?.len();
                answer(&mut c, "200 OK", "application/octet-stream", &format!("Content-Disposition: attachment; filename*=UTF-8''{}\r\n", super::net::enc(&super::shelf::name(&p))), len)?;
                let mut f = f.take(len);
                let mut b = vec![0u8; 1 << 16];
                loop {
                    let n = f.read(&mut b)?;
                    if n == 0 {
                        return Ok(());
                    }
                    c.write_all(&b[..n])?;
                    self.last.store(now(), Ordering::Relaxed);
                }
            }
            ("POST", _) if size == 0 => say(&mut c, "411 Length Required", "empty"),
            ("POST", "text") => {
                let mut b = Vec::new();
                r.take(size.min(200_000)).read_to_end(&mut b)?;
                let t = String::from_utf8_lossy(&b).into_owned();
                post(move |a| a.text_from_phone(t));
                say(&mut c, "200 OK", "ok")
            }
            ("POST", "upload") => {
                let name = query.split('&').find_map(|q| q.strip_prefix("name=")).unwrap_or("");
                match self.receive(&mut r, size, &safe_name(&unescape(name))) {
                    Ok(p) => {
                        post(move |a| a.file_from_phone(p));
                        say(&mut c, "200 OK", "ok")
                    }
                    Err(e) => say(&mut c, e, "failed"),
                }
            }
            _ => say(&mut c, "404 Not Found", "Not found"),
        }
    }

    fn receive(&self, r: &mut impl Read, size: u64, name: &str) -> Result<PathBuf, &'static str> {
        let dir = self.folder.join("From phone");
        std::fs::create_dir_all(&dir).map_err(|_| "500 Internal Server Error")?;
        if size > MAX_FILE || free(&dir).saturating_sub(size) < KEEP_FREE {
            return Err("413 Content Too Large");
        }
        let (stem, ext) = name.rsplit_once('.').filter(|n| !n.0.is_empty()).map(|(a, b)| (a, format!(".{b}"))).unwrap_or((name, String::new()));
        // never over a file that is already there
        let (mut f, path) = (0..500)
            .find_map(|n| {
                let p = dir.join(if n == 0 { name.to_string() } else { format!("{stem} ({n}){ext}") });
                std::fs::File::create_new(&p).ok().map(|f| (f, p))
            })
            .ok_or("500 Internal Server Error")?;
        let mut left = size;
        let mut b = vec![0u8; 1 << 16];
        while left > 0 {
            let n = r.read(&mut b[..left.min(1 << 16) as usize]).unwrap_or(0);
            if n == 0 || f.write_all(&b[..n]).is_err() {
                break;
            }
            left -= n as u64;
            self.last.store(now(), Ordering::Relaxed);
        }
        drop(f);
        if left > 0 {
            let _ = std::fs::remove_file(&path);
            return Err("400 Bad Request");
        }
        // marked like a browser download, so Windows is careful when it's opened
        let mut z = path.clone().into_os_string();
        z.push(":Zone.Identifier");
        let _ = std::fs::write(z, "[ZoneTransfer]\r\nZoneId=3\r\n");
        Ok(path)
    }

    fn page(&self) -> String {
        let s = self.shared.lock().unwrap();
        let mut files = String::new();
        for (i, p) in s.files.iter().enumerate() {
            let size = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
            files += &format!(r#"<a class="f" href="file/{i}"><span>{}</span>{}</a>"#, super::downloads::human(size as f64), html(&super::shelf::name(p)));
        }
        if files.is_empty() {
            files = r#"<p class="t">Nothing there yet. Drop files on the island to share them.</p>"#.into();
        }
        let copies = s.copies.as_ref().map(|c| format!(r#"<div class="card"><p class="t">Recently copied on the PC</p>{}</div>"#, c.iter().map(|t| format!(r#"<div class="c">{}</div>"#, html(t))).collect::<String>())).unwrap_or_default();
        PAGE.replace("%FILES%", &files).replace("%COPIES%", &copies)
    }
}

fn free(dir: &Path) -> u64 {
    let p = crate::util::wide_z(&dir.to_string_lossy());
    let mut n = 0u64;
    unsafe {
        let _ = windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(windows_core::PCWSTR(p.as_ptr()), Some(&mut n), None, None);
    }
    n
}

impl State {
    /// What the page may show now.
    fn share(&self) {
        let Some(p) = &self.phone else { return };
        let mut s = p.srv.shared.lock().unwrap();
        s.files = self.shelf.items.iter().map(|f| f.0.clone()).filter(|p| Path::new(p).is_file()).take(40).collect();
        s.copies = self.cfg.bool("phone_clipboard").then(|| self.clips.items.iter().filter(|c| c.image.is_empty()).take(5).map(|c| c.text.chars().take(600).collect()).collect());
    }
}

impl App {
    pub fn toggle_phone(&mut self) {
        let on = self.st.phone.is_none();
        self.st.phone = if on { Phone::start(self.st.downloads.folder.clone()) } else { None };
        self.st.share();
        unsafe {
            if self.st.phone.is_some() {
                SetTimer(Some(self.msg), T_PHONE, 5000, None);
            } else {
                let _ = KillTimer(Some(self.msg), T_PHONE);
            }
        }
        self.st.widgets.rev += 1;
        self.island.paint(&self.st);
    }

    /// While it runs: keep the page current, and stop when nobody has used it for a while.
    pub fn on_phone_timer(&mut self) {
        let idle = self.st.phone.as_ref().is_some_and(|p| now().saturating_sub(p.srv.last.load(Ordering::Relaxed)) > IDLE);
        if idle {
            self.toggle_phone();
        } else {
            self.st.share();
        }
    }

    fn text_from_phone(&mut self, t: String) {
        super::clipboard::set_text(self.msg, &t);
        self.popup(Popup::new(icons::PHONE, "From your phone · copied", t.lines().next().unwrap_or("").chars().take(80).collect::<String>(), 5.0));
    }

    fn file_from_phone(&mut self, p: PathBuf) {
        let p = p.to_string_lossy().into_owned();
        self.st.shelf.add(&[p.clone()]);
        self.st.share();
        self.island.popup_file(&mut self.st, "From your phone", icons::PHONE, p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ask(srv: &Arc<Server>, req: &[u8]) -> String {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut c = TcpStream::connect(l.local_addr().unwrap()).unwrap();
        let (s, (h, _)) = (srv.clone(), l.accept().unwrap());
        let t = std::thread::spawn(move || {
            let _ = h.set_read_timeout(Some(Duration::from_millis(400)));
            let _ = s.serve(h);
        });
        c.write_all(req).unwrap();
        let mut out = String::new();
        let _ = c.read_to_string(&mut out);
        t.join().unwrap();
        out
    }
    #[test]
    fn names_and_requests() {
        assert_eq!(safe_name("../../Windows/evil.exe"), "evil.exe");
        assert_eq!(safe_name(r"C:\a\b.txt"), "b.txt");
        assert_eq!(safe_name("photo\u{202e}gpj.exe"), "photogpj.exe");
        assert_eq!((safe_name("CON.txt"), safe_name("com1"), safe_name("...")), ("file_CON.txt".into(), "file_com1".into(), "file_upload".into()));
        assert_eq!(safe_name("a:b*c?.txt. "), "abc.txt");
        assert_eq!(unescape("a%20b%C3%A9%zz"), "a bé%zz");

        let dir = std::env::temp_dir().join(format!("notch-phone-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let secret = dir.join("shared <b>.txt");
        let _ = std::fs::write(dir.join("shared.txt"), "hello");
        let s = Arc::new(Server {
            token: "tok".into(),
            folder: dir.clone(),
            shared: Mutex::new(Shared { files: vec![dir.join("shared.txt").to_string_lossy().into(), secret.to_string_lossy().into()], copies: Some(vec!["<script>".into()]) }),
            last: AtomicU64::new(0),
            busy: AtomicUsize::new(0),
            stop: AtomicBool::new(false),
        });
        assert!(ask(&s, b"GET / HTTP/1.1\r\n\r\n").starts_with("HTTP/1.1 404"));
        assert!(ask(&s, b"GET /tok2/ HTTP/1.1\r\n\r\n").starts_with("HTTP/1.1 404"));
        let page = ask(&s, b"GET /tok/ HTTP/1.1\r\n\r\n");
        assert!(page.starts_with("HTTP/1.1 200") && page.contains("&lt;script&gt;") && page.contains("shared &lt;b&gt;.txt") && !page.contains("%FILES%"));
        assert!(ask(&s, b"GET /tok/file/0 HTTP/1.1\r\n\r\n").ends_with("\r\n\r\nhello"));
        for bad in ["9", "-1", "..%2f..%2fx", "../shared.txt"] {
            assert!(ask(&s, format!("GET /tok/file/{bad} HTTP/1.1\r\n\r\n").as_bytes()).starts_with("HTTP/1.1 404"), "{bad}");
        }
        let up = |name: &str, len: usize, body: &str| ask(&s, format!("POST /tok/upload?name={name} HTTP/1.1\r\nContent-Length: {len}\r\n\r\n{body}").as_bytes());
        let from = dir.join("From phone");
        assert!(up("..%5C..%5Ca.txt", 3, "abc").starts_with("HTTP/1.1 200"));
        assert!(up("a.txt", 3, "xyz").starts_with("HTTP/1.1 200"));
        assert_eq!((std::fs::read(from.join("a.txt")).unwrap(), std::fs::read(from.join("a (1).txt")).unwrap()), (b"abc".to_vec(), b"xyz".to_vec()));
        assert!(std::fs::read_to_string(from.join("a.txt:Zone.Identifier")).unwrap().contains("ZoneId=3"));
        assert!(up("cut.txt", 50, "abc").starts_with("HTTP/1.1 400") && !from.join("cut.txt").exists(), "half a file isn't kept");
        assert!(up("big.txt", 9 << 30, "abc").starts_with("HTTP/1.1 413"));
        assert!(ask(&s, format!("GET /tok/ HTTP/1.1\r\nX: {}\r\n\r\n", "a".repeat(20_000)).as_bytes()).is_empty(), "endless headers");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
