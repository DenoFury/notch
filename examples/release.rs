//! Make a signed release:  cargo run --example release
//!
//! 1. runs the tests and builds Notch
//! 2. copies it to dist\Notch-Setup.exe (Setup is Notch itself under another name, see src/install.rs)
//! 3. checks that nothing in it tells whose PC it was built on
//! 4. signs it: dist\Notch-Setup.exe.sig = {"version", "sha256", "signature"} (Ed25519)
//! 5. checks that signature with the public key built into Notch, and prints how to publish
//!
//! The private key is %USERPROFILE%\.notch-release\signing-key.pem, outside the project. Never commit
//! it, and keep a backup: without it you can't ship updates that installed copies accept.
use ed25519_compact::SecretKey;
use std::path::PathBuf;
use std::process::Command;
use windows::Win32::Security::Cryptography::*;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const REPO: &str = "DenoFury/notch";
const ABC: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64(b: &[u8]) -> String {
    b.chunks(3)
        .flat_map(|c| {
            let n = (c[0] as usize) << 16 | (*c.get(1).unwrap_or(&0) as usize) << 8 | *c.get(2).unwrap_or(&0) as usize;
            (0..4).map(move |i| if i <= c.len() { ABC[n >> (18 - 6 * i) & 63] as char } else { '=' })
        })
        .collect()
}

fn cargo(args: &[&str], flags: &str) {
    let ok = Command::new("cargo").args(args).env("RUSTFLAGS", flags).status().is_ok_and(|s| s.success());
    assert!(ok, "cargo {args:?} failed");
}

fn main() {
    let home = PathBuf::from(std::env::var("USERPROFILE").expect("USERPROFILE"));
    let user = home.file_name().unwrap().to_string_lossy().to_string();
    let here = std::env::current_dir().unwrap();
    // paths in panic messages would carry the user's name
    // (setting RUSTFLAGS replaces the ones in .cargo\config.toml, so the runtime is named here too)
    let flags = format!("-Ctarget-feature=+crt-static --remap-path-prefix={}=src --remap-path-prefix={}=~", here.display(), home.display());
    cargo(&["test"], "-Ctarget-feature=+crt-static");
    cargo(&["build", "--release", "--target-dir", "target/dist"], &flags);

    std::fs::create_dir_all("dist").unwrap();
    let exe = "dist/Notch-Setup.exe";
    let bytes = std::fs::read("target/dist/release/notch.exe").unwrap();
    let wide: Vec<u8> = user.encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
    for name in [user.as_bytes(), &wide] {
        assert!(!bytes.windows(name.len()).any(|w| w.eq_ignore_ascii_case(name)), "the exe contains the user name of this PC");
    }
    assert!(!bytes.windows(9).any(|w| w.eq_ignore_ascii_case(b"vcruntime")), "the C runtime must be inside the exe");
    std::fs::write(exe, &bytes).unwrap();

    let mut h = [0u8; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, &bytes, &mut h) }.ok().unwrap();
    let sha: String = h.iter().map(|x| format!("{x:02x}")).collect();
    let pem = std::fs::read_to_string(home.join(r".notch-release\signing-key.pem")).expect("no signing key");
    let key = SecretKey::from_pem(&pem).expect("the signing key can't be read");
    let msg = format!("notch-update\n{VERSION}\n{sha}\n");
    let sig = key.sign(&msg, None);

    let source = std::fs::read_to_string("src/services/updater.rs").unwrap();
    let public = source.split("PUBLIC_KEY: &str = \"").nth(1).unwrap().split('"').next().unwrap();
    assert_eq!(base64(key.public_key().as_ref()), public, "this isn't the key Notch trusts");
    key.public_key().verify(&msg, &sig).expect("bad signature");
    std::fs::write(format!("{exe}.sig"), format!("{{\n  \"version\": \"{VERSION}\",\n  \"sha256\": \"{sha}\",\n  \"signature\": \"{}\"\n}}\n", base64(sig.as_ref()))).unwrap();

    println!("\nSigned Notch {VERSION} ({:.1} MB)\n  {exe}\n  {exe}.sig\n  sha256 {sha}\n", bytes.len() as f64 / 1e6);
    println!("To publish it (after pushing the source):\n  gh release create v{VERSION} {exe} {exe}.sig --repo {REPO} --title \"Notch {VERSION}\" --notes-file docs/release-{VERSION}.md");
}
