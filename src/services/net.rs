//! HTTPS through Windows' own WinHTTP (system certificates and proxy), run on worker threads.
use std::ffi::c_void;
use windows::Win32::Networking::WinHttp::*;
use windows_core::{w, PCWSTR, PWSTR};

const UA: PCWSTR = w!("NotchWidget/3.0 (desktop notch app)");
const MAX: usize = 8 << 20;

struct H(*mut c_void);
impl Drop for H {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

struct Reply {
    // dropped in this order: request, connection, session
    r: H,
    _c: H,
    _s: H,
    code: u32,
}

/// Ask for a page. Plain http only when the caller allows it.
fn open(url: &str, plain: bool) -> Result<Reply, String> {
    let url_w = crate::util::wide_z(url);
    unsafe {
        let mut host = [0u16; 256];
        let mut path = vec![0u16; 4096];
        let mut uc = URL_COMPONENTS {
            dwStructSize: size_of::<URL_COMPONENTS>() as u32,
            lpszHostName: PWSTR(host.as_mut_ptr()),
            dwHostNameLength: host.len() as u32,
            lpszUrlPath: PWSTR(path.as_mut_ptr()),
            dwUrlPathLength: path.len() as u32,
            ..Default::default()
        };
        WinHttpCrackUrl(&url_w[..url_w.len() - 1], 0, &mut uc).map_err(|e| format!("bad url: {e}"))?;
        let secure = uc.nScheme == WINHTTP_INTERNET_SCHEME_HTTPS;
        let own = cfg!(debug_assertions) && url.starts_with("http://127.0.0.1:"); // made-up data while testing
        if !secure && !plain && !own {
            return Err("only https".into());
        }
        let s = H(WinHttpOpen(UA, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0));
        if s.0.is_null() {
            return Err("winhttp".into());
        }
        let _ = WinHttpSetTimeouts(s.0, 8000, 8000, 10000, 10000);
        let c = H(WinHttpConnect(s.0, PCWSTR(host.as_ptr()), uc.nPort, 0));
        if c.0.is_null() {
            return Err("connect".into());
        }
        let r = H(WinHttpOpenRequest(c.0, w!("GET"), PCWSTR(path.as_ptr()), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), if secure { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) }));
        if r.0.is_null() {
            return Err("request".into());
        }
        WinHttpSendRequest(r.0, None, None, 0, 0, 0).map_err(|e| format!("send: {e}"))?;
        WinHttpReceiveResponse(r.0, std::ptr::null_mut()).map_err(|e| format!("receive: {e}"))?;
        let code = number(&r, WINHTTP_QUERY_STATUS_CODE).unwrap_or(0);
        Ok(Reply { r, _c: c, _s: s, code })
    }
}

fn number(r: &H, what: u32) -> Option<u32> {
    let (mut v, mut n) = (0u32, 4u32);
    unsafe { WinHttpQueryHeaders(r.0, what | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut v as *mut u32 as *mut c_void), &mut n, std::ptr::null_mut()).ok()? };
    Some(v)
}

impl Reply {
    /// Where redirects ended up.
    fn url(&self) -> String {
        let mut b = vec![0u16; 8192];
        let mut n = (b.len() * 2) as u32;
        let ok = unsafe { WinHttpQueryOption(self.r.0, WINHTTP_OPTION_URL, Some(b.as_mut_ptr() as *mut c_void), &mut n) }.is_ok();
        b.truncate(if ok { n as usize / 2 } else { 0 });
        String::from_utf16_lossy(&b).trim_end_matches('\0').to_string()
    }

    fn body(&self, max: usize, mut progress: impl FnMut(usize)) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        let mut buf = vec![0u8; 16384];
        loop {
            let mut got = 0u32;
            unsafe { WinHttpReadData(self.r.0, buf.as_mut_ptr() as *mut c_void, buf.len() as u32, &mut got).map_err(|e| format!("read: {e}"))? };
            if got == 0 {
                return Ok(out);
            }
            out.extend_from_slice(&buf[..got as usize]);
            if out.len() > max {
                return Err("too big".into());
            }
            progress(out.len());
        }
    }
}

/// The body of a 200 response, or an error message.
pub fn get(url: &str) -> Result<Vec<u8>, String> {
    let r = open(url, false)?;
    if r.code != 200 {
        return Err(format!("HTTP {}", r.code));
    }
    r.body(MAX, |_| {})
}

pub fn get_json(url: &str) -> Result<serde_json::Value, String> {
    serde_json::from_slice(&get(url)?).map_err(|e| format!("json: {e}"))
}

/// A larger download that must start and end at an address `trusted` accepts. `progress` gets percent.
pub fn download(url: &str, max: usize, trusted: fn(&str) -> bool, mut progress: impl FnMut(u32)) -> Result<Vec<u8>, String> {
    if !trusted(url) {
        return Err("unexpected address".into());
    }
    let r = open(url, false)?;
    if r.code != 200 {
        return Err(format!("HTTP {}", r.code));
    }
    if !trusted(&r.url()) {
        return Err("unexpected redirect".into());
    }
    let total = number(&r.r, WINHTTP_QUERY_CONTENT_LENGTH).unwrap_or(0) as usize;
    if total > max {
        return Err("too big".into());
    }
    let mut last = u32::MAX;
    let b = r.body(max, |got| {
        let p = if total > 0 { (got * 100 / total) as u32 } else { 0 };
        if p != last {
            last = p;
            progress(p);
        }
    })?;
    if total > 0 && b.len() != total {
        return Err("cut off".into());
    }
    Ok(b)
}

/// Does a website answer, and how fast (ms)?
pub fn probe(url: &str) -> (bool, f64) {
    let t = std::time::Instant::now();
    let ok = open(url, true).is_ok_and(|r| r.code < 500 && r.code > 0);
    (ok, t.elapsed().as_secs_f64() * 1000.0)
}

/// Percent-encode a query value.
pub fn enc(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => o.push(b as char),
            _ => o.push_str(&format!("%{b:02X}")),
        }
    }
    o
}
