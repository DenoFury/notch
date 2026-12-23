//! Automatic updates from the project's GitHub releases, with the same files and key as 2.5.
//!
//! A release is tagged "v3.0.0" and carries Notch-Setup.exe and Notch-Setup.exe.sig, which is
//! JSON: {"version", "sha256", "signature"}. Before anything is installed:
//!   1. the signature must verify with the public key below (Ed25519). The private key never leaves
//!      the developer's PC, so a hacked GitHub account or a swapped download can't make an update;
//!   2. the downloaded file's SHA-256 must equal the signed one;
//!   3. the signed version must be newer than this one.
//! Only then Setup runs, silently, and it starts Notch again.
use super::net;
use crate::app::{background, post, App};
use crate::island::popup::{Act, Popup};
use crate::ui::icons;
use serde_json::{json, Value};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use windows::Win32::Security::Cryptography::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const API: &str = "https://api.github.com/repos/DenoFury/notch/releases/latest";
const ASSET: &str = "Notch-Setup.exe";
const SIG: &str = "Notch-Setup.exe.sig";
const PUBLIC_KEY: &str = "nMPfJxnLDitNRYB2XRRPUTMHOmpy9oHwoR8u1DX6jH8=";
const MAX: usize = 300 << 20;
pub const T_UPDATE: usize = 16;

#[derive(Default)]
pub struct Update {
    /// For the settings window.
    pub status: String,
    pub ready: Option<Ready>,
    busy: bool,
}

#[derive(Clone)]
pub struct Ready {
    pub version: String,
    path: PathBuf,
    sha: String,
}

type Version = (u32, u32, u32);

pub fn version(s: &str) -> Option<Version> {
    let p: Vec<u32> = s.trim().trim_start_matches('v').split('.').map(|x| x.parse().ok()).collect::<Option<_>>()?;
    (p.len() == 3).then(|| (p[0], p[1], p[2]))
}

pub fn sha256(b: &[u8]) -> String {
    let mut h = [0u8; 32];
    unsafe {
        let _ = BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, b, &mut h);
    }
    h.iter().map(|x| format!("{x:02x}")).collect()
}

fn base64(s: &str) -> Option<Vec<u8>> {
    let s = crate::util::wide(s);
    let mut n = 0u32;
    unsafe {
        CryptStringToBinaryW(&s, CRYPT_STRING_BASE64, None, &mut n, None, None).ok()?;
        let mut b = vec![0u8; n as usize];
        CryptStringToBinaryW(&s, CRYPT_STRING_BASE64, Some(b.as_mut_ptr()), &mut n, None, None).ok()?;
        b.truncate(n as usize);
        Some(b)
    }
}

/// Debug builds can be pointed at a made-up GitHub with its own key, to try a whole update.
fn or_test(value: &str, _name: &str) -> String {
    #[cfg(debug_assertions)]
    if let Ok(v) = std::env::var(_name) {
        return v;
    }
    value.into()
}

/// The version and hash a signature file vouches for, if the signature is the developer's.
fn verify(doc: &Value) -> Option<(String, String)> {
    let (v, sha) = (doc["version"].as_str()?, doc["sha256"].as_str()?.to_lowercase());
    let key = ed25519_compact::PublicKey::from_slice(&base64(&or_test(PUBLIC_KEY, "NOTCH_TEST_KEY"))?).ok()?;
    let sig = ed25519_compact::Signature::from_slice(&base64(doc["signature"].as_str()?)?).ok()?;
    key.verify(format!("notch-update\n{v}\n{sha}\n"), &sig).ok()?;
    Some((v.to_string(), sha))
}

/// GitHub, and where it keeps release files.
fn trusted(url: &str) -> bool {
    #[cfg(debug_assertions)]
    if url.starts_with("http://127.0.0.1:") {
        return true;
    }
    let Some(host) = url.strip_prefix("https://").and_then(|r| r.split(['/', '?', '#']).next()) else { return false };
    host == "github.com" || host == "api.github.com" || host.ends_with(".githubusercontent.com")
}

/// Is this the copy Setup installed? Any other one is never replaced.
pub fn installed() -> bool {
    let dir = crate::install::target().join("Notch.exe");
    std::env::current_exe().is_ok_and(|e| e.to_string_lossy().eq_ignore_ascii_case(&dir.to_string_lossy()))
}

fn folder() -> PathBuf {
    std::env::temp_dir().join("notch-update")
}

enum Found {
    Nothing,
    Ready(Ready),
    Problem(String),
}

fn look(skip: Option<Version>) -> Result<Found, String> {
    let rel: Value = serde_json::from_slice(&net::download(&or_test(API, "NOTCH_TEST_API"), 4 << 20, trusted, |_| {})?).map_err(|e| e.to_string())?;
    let mine = version(crate::VERSION);
    let Some(latest) = version(rel["tag_name"].as_str().unwrap_or("")).filter(|v| Some(*v) > mine && Some(*v) != skip) else { return Ok(Found::Nothing) };
    let link = |name: &str| rel["assets"].as_array()?.iter().find(|a| a["name"] == name)?["browser_download_url"].as_str().map(String::from);
    let (Some(exe), Some(sig)) = (link(ASSET), link(SIG)) else { return Ok(Found::Problem("The new release has no signed installer yet".into())) };
    let doc: Value = serde_json::from_slice(&net::download(&sig, 4096, trusted, |_| {})?).map_err(|e| e.to_string())?;
    let Some((v, sha)) = verify(&doc) else { return Ok(Found::Problem("The update's signature isn't valid, so it wasn't installed".into())) };
    if version(&v) != Some(latest) {
        return Ok(Found::Problem("The update's version doesn't match, so it wasn't installed".into()));
    }
    let b = net::download(&exe, MAX, trusted, |p| post(move |a| a.update_status(format!("Downloading… {p}%"))))?;
    if sha256(&b) != sha {
        return Ok(Found::Problem("The download didn't match its signature, so it wasn't installed".into()));
    }
    let dir = folder();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("Notch-Setup-{v}.exe"));
    std::fs::write(&path, &b).map_err(|e| e.to_string())?;
    Ok(Found::Ready(Ready { version: v, path, sha }))
}

/// Why Windows wouldn't start a program.
pub fn who_blocked(e: &std::io::Error) -> String {
    match e.raw_os_error() {
        Some(4551) => "Smart App Control blocked it".into(),
        Some(1260) => "a Windows policy blocked it".into(),
        Some(225) => "Windows Security blocked it".into(),
        _ => format!("it couldn't start ({e})"),
    }
}

/// Start Setup if the file is still the one that was checked. It can't be changed in between.
fn run(path: &Path, sha: &str) -> Result<std::process::Child, String> {
    use std::io::Read;
    let mut f = std::fs::OpenOptions::new().read(true).share_mode(1).open(path).map_err(|e| e.to_string())?; // others may only read
    let mut b = Vec::new();
    f.read_to_end(&mut b).map_err(|e| e.to_string())?;
    if sha256(&b) != sha {
        return Err("the file changed on disk".into());
    }
    std::process::Command::new(path).arg("--silent").creation_flags(0x0800_0008).spawn().map_err(|e| who_blocked(&e)) // detached, no window
}

impl App {
    /// Two minutes after the start, then every six hours; it only asks GitHub once a day.
    pub fn start_updates(&mut self) {
        self.st.update.status = "Checked once a day".into();
        if installed() {
            unsafe {
                SetTimer(Some(self.msg), T_UPDATE, 120_000, None);
            }
        }
        self.read_update_note();
    }

    /// Setup leaves a note when Windows wouldn't let the new version run.
    fn read_update_note(&mut self) -> bool {
        let note = crate::config::data_dir().join("update_failed.json");
        if let Some(n) = std::fs::read(&note).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) {
            let _ = std::fs::remove_file(&note);
            self.update_refused(n["version"].as_str().unwrap_or("?"), n["reason"].as_str().unwrap_or("it couldn't start"));
            return true;
        }
        false
    }

    pub fn on_update_timer(&mut self) {
        unsafe {
            SetTimer(Some(self.msg), T_UPDATE, 6 * 3600 * 1000, None);
        }
        let _ = std::fs::remove_dir_all(folder()); // the Setup that brought this version
        let last = self.st.cfg.num("update_last_check");
        if self.st.cfg.str("auto_update") != "off" && super::reminders::now() - last >= 85_800.0 {
            self.check_updates(false);
        }
    }

    fn update_status(&mut self, s: String) {
        self.st.update.status = s;
        self.settings.paint(&self.st);
    }

    pub fn check_updates(&mut self, by_hand: bool) {
        if std::mem::replace(&mut self.st.update.busy, true) {
            return;
        }
        self.update_status("Checking…".into());
        // one that Windows refused isn't offered again by itself
        let skip = version(self.st.cfg.str("update_skip")).filter(|_| !by_hand);
        background(
            move || look(skip),
            move |a, r| {
                a.st.update.busy = false;
                if matches!(r, Ok(Found::Nothing | Found::Ready(_))) {
                    a.st.cfg.set("update_last_check", json!(super::reminders::now()));
                }
                match r {
                    Ok(Found::Nothing) => a.update_status(format!("Version {} is the newest", crate::VERSION)),
                    Ok(Found::Problem(p)) => a.update_status(p),
                    Err(e) => {
                        crate::log::write(&format!("update: {e}"));
                        a.update_status("Couldn't check for updates".into());
                    }
                    Ok(Found::Ready(r)) => {
                        let v = r.version.clone();
                        a.st.update.ready = Some(r);
                        a.update_status(format!("Version {v} is ready to install"));
                        if a.st.cfg.str("auto_update") == "auto" && !by_hand {
                            return a.install_update();
                        }
                        let mut p = Popup::new(icons::DOWNLOAD, "Update ready", format!("Notch {v}"), 20.0);
                        p.buttons = vec![("Later", Act::Dismiss), ("Update", Act::Update)];
                        p.primary = true;
                        a.popup(p);
                    }
                }
            },
        );
    }

    /// Run the checked Setup; it closes this Notch and starts the new one.
    pub fn install_update(&mut self) {
        let Some(r) = self.st.update.ready.clone() else { return };
        if !installed() {
            return self.update_status("Updates are for the installed Notch; this copy runs from somewhere else".into());
        }
        match run(&r.path, &r.sha) {
            Err(e) => {
                self.st.update.ready = None;
                self.update_refused(&r.version, &e);
            }
            Ok(mut setup) => {
                self.update_status(format!("Installing version {}…", r.version));
                // it closes this Notch; if it ends first, the update didn't happen
                background(
                    move || setup.wait().ok().and_then(|s| s.code()).unwrap_or(-1),
                    move |a, code| {
                        a.st.update.ready = None;
                        if !a.read_update_note() && code != 0 {
                            a.update_refused(&r.version, "Setup couldn't finish");
                        }
                    },
                );
            }
        }
    }

    fn update_refused(&mut self, v: &str, why: &str) {
        crate::log::write(&format!("update {v}: {why}"));
        self.st.cfg.set("update_skip", json!(v));
        self.update_status(format!("Version {v} wasn't installed: {why}"));
        self.popup(Popup::new(icons::DOWNLOAD, format!("Version {v} wasn't installed"), crate::util::capital(why), 8.0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_signed_updates() {
        assert_eq!(sha256(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert!(version("v3.0.0") > version("2.5.1") && version("3.10.0") > version("3.9.9"));
        assert!(version("3.0").is_none() && version("3.0.0-beta").is_none() && version("").is_none());
        for (u, ok) in [
            ("https://github.com/DenoFury/notch/releases/x", true),
            ("https://release-assets.githubusercontent.com/a?b", true),
            ("http://github.com/a", false),
            ("https://github.com.evil.example/a", false),
            ("https://evil.example/github.com", false),
            ("https://github.com@evil.example/", false),
            ("https://evilgithubusercontent.com/", false),
        ] {
            assert_eq!(trusted(u), ok, "{u}");
        }
        // the published signature of 2.5.1 (public), then the same with one thing changed
        let good: Value = serde_json::from_str(include_str!("../../assets/test-2.5.1.sig")).unwrap();
        assert_eq!(verify(&good).map(|v| v.0).as_deref(), Some("2.5.1"));
        for (k, v) in [("version", "9.9.9"), ("sha256", "00"), ("signature", "AAAA")] {
            let mut bad = good.clone();
            bad[k] = json!(v);
            assert!(verify(&bad).is_none(), "{k} was changed");
        }
    }
}
