//! Encryption tied to the Windows account (DPAPI), the same as 2.5.x used for clipboard.bin.
use windows::Win32::Foundation::*;
use windows::Win32::Security::Cryptography::*;
use windows_core::w;

fn take(b: CRYPT_INTEGER_BLOB) -> Vec<u8> {
    unsafe {
        let v = if b.pbData.is_null() { Vec::new() } else { std::slice::from_raw_parts(b.pbData, b.cbData as usize).to_vec() };
        let _ = LocalFree(Some(HLOCAL(b.pbData as _)));
        v
    }
}

pub fn protect(data: &[u8]) -> Option<Vec<u8>> {
    let i = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
    let mut o = CRYPT_INTEGER_BLOB::default();
    unsafe { CryptProtectData(&i, w!("notch-clipboard"), None, None, None, 0, &mut o).ok()? };
    Some(take(o))
}

pub fn unprotect(data: &[u8]) -> Option<Vec<u8>> {
    let i = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
    let mut o = CRYPT_INTEGER_BLOB::default();
    unsafe { CryptUnprotectData(&i, None, None, None, None, 0, &mut o).ok()? };
    Some(take(o))
}

/// Read an encrypted JSON list. A file that exists but can't be read is set aside, not overwritten.
pub fn load_list(path: &std::path::Path) -> Vec<serde_json::Value> {
    let Ok(b) = std::fs::read(path) else { return Vec::new() };
    match unprotect(&b).and_then(|p| serde_json::from_slice::<serde_json::Value>(&p).ok()).and_then(|v| v.as_array().cloned()) {
        Some(v) => v,
        None => {
            crate::log::write(&format!("{}: unreadable, kept as .old", path.file_name().unwrap_or_default().to_string_lossy()));
            let _ = std::fs::rename(path, path.with_extension("old"));
            Vec::new()
        }
    }
}

pub fn save(path: &std::path::Path, plain: &[u8]) -> bool {
    let tmp = path.with_extension("tmp");
    let ok = protect(plain).is_some_and(|b| std::fs::write(&tmp, b).is_ok() && std::fs::rename(&tmp, path).is_ok());
    if !ok {
        crate::log::write(&format!("{}: could not save", path.file_name().unwrap_or_default().to_string_lossy()));
    }
    ok
}
