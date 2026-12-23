//! Pictures in and out through Windows' own codecs (WIC). Pixels are top-down premultiplied BGRA.
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::StructuredStorage::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Memory::*;
use windows::Win32::UI::Shell::*;
use windows_core::{Interface, Result};

#[derive(Clone, Debug)]
pub struct Pixels {
    pub px: Vec<u8>,
    pub w: u32,
    pub h: u32,
}

const MAX_SIDE: u32 = 20_000;

fn wic() -> Result<IWICImagingFactory> {
    unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
}

/// Decode any picture Windows can read, scaled down (never up) to cover `fit` when given.
pub fn decode(bytes: &[u8], fit: Option<(u32, u32)>) -> Result<Pixels> {
    unsafe {
        let wic = wic()?;
        let st = wic.CreateStream()?;
        st.InitializeFromMemory(bytes)?;
        let dec = wic.CreateDecoderFromStream(&st, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
        let fr = dec.GetFrame(0)?;
        let (mut w, mut h) = (0u32, 0u32);
        fr.GetSize(&mut w, &mut h)?;
        if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE {
            return Err(E_FAIL.into());
        }
        let mut src: IWICBitmapSource = fr.cast()?;
        if let Some((fw, fh)) = fit {
            let k = (fw as f64 / w as f64).max(fh as f64 / h as f64).min(1.0);
            if k < 1.0 {
                w = ((w as f64 * k).round() as u32).max(1);
                h = ((h as f64 * k).round() as u32).max(1);
                let sc = wic.CreateBitmapScaler()?;
                sc.Initialize(&src, w, h, WICBitmapInterpolationModeFant)?;
                src = sc.cast()?;
            }
        }
        let cv = wic.CreateFormatConverter()?;
        cv.Initialize(&src, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let mut px = vec![0u8; w as usize * h as usize * 4];
        cv.CopyPixels(std::ptr::null(), w * 4, &mut px)?;
        Ok(Pixels { px, w, h })
    }
}

pub fn encode_png(p: &Pixels) -> Result<Vec<u8>> {
    unsafe {
        let wic = wic()?;
        let out = CreateStreamOnHGlobal(HGLOBAL::default(), true)?;
        let enc = wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        enc.Initialize(&out, WICBitmapEncoderNoCache)?;
        let mut fr = None;
        enc.CreateNewFrame(&mut fr, std::ptr::null_mut())?;
        let fr = fr.ok_or(windows_core::Error::from(E_FAIL))?;
        fr.Initialize(None)?;
        let bmp = wic.CreateBitmapFromMemory(p.w, p.h, &GUID_WICPixelFormat32bppPBGRA, p.w * 4, &p.px)?;
        fr.SetSize(p.w, p.h)?;
        let mut fmt = GUID_WICPixelFormat32bppBGRA;
        fr.SetPixelFormat(&mut fmt)?;
        fr.WriteSource(&bmp, std::ptr::null())?;
        fr.Commit()?;
        enc.Commit()?;
        let mut stat = STATSTG::default();
        out.Stat(&mut stat, STATFLAG_NONAME)?;
        let g = GetHGlobalFromStream(&out)?;
        let ptr = GlobalLock(g) as *const u8;
        if ptr.is_null() {
            return Err(E_FAIL.into());
        }
        let v = std::slice::from_raw_parts(ptr, stat.cbSize as usize).to_vec();
        let _ = GlobalUnlock(g);
        Ok(v)
    }
}

/// A GDI bitmap's pixels, top row first whichever way it's stored. No alpha at all means opaque.
pub fn from_hbitmap(b: HBITMAP) -> Option<Pixels> {
    unsafe {
        let mut bm = BITMAP::default();
        if GetObjectW(b.into(), size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as _)) == 0 {
            return None;
        }
        let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
        if w <= 0 || h <= 0 {
            return None;
        }
        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() },
            ..Default::default()
        };
        let mut px = vec![0u8; w as usize * h as usize * 4];
        let dc = GetDC(None);
        let n = GetDIBits(dc, b, 0, h as u32, Some(px.as_mut_ptr() as _), &mut bmi, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        if n == 0 {
            return None;
        }
        if px.chunks_exact(4).all(|p| p[3] == 0) {
            px.chunks_exact_mut(4).for_each(|p| p[3] = 255);
        }
        Some(Pixels { px, w: w as u32, h: h as u32 })
    }
}

/// Explorer's own thumbnail (or icon) for a file or folder.
pub fn file_thumb(path: &str, size: i32) -> Option<Pixels> {
    let p = crate::util::wide_z(path);
    unsafe {
        let f: IShellItemImageFactory = SHCreateItemFromParsingName(windows_core::PCWSTR(p.as_ptr()), None).ok()?;
        let b = f.GetImage(SIZE { cx: size, cy: size }, SIIGBF_BIGGERSIZEOK).ok()?;
        let r = from_hbitmap(b);
        let _ = DeleteObject(b.into());
        r
    }
}

/// A rectangle of the screen, in physical pixels.
pub fn grab(r: RECT) -> Option<Pixels> {
    unsafe {
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let sc = GetDC(None);
        let dc = CreateCompatibleDC(Some(sc));
        let b = CreateCompatibleBitmap(sc, w, h);
        let old = SelectObject(dc, b.into());
        let ok = BitBlt(dc, 0, 0, w, h, Some(sc), r.left, r.top, SRCCOPY).is_ok();
        SelectObject(dc, old);
        let mut p = if ok { from_hbitmap(b) } else { None };
        if let Some(p) = &mut p {
            p.px.chunks_exact_mut(4).for_each(|q| q[3] = 255);
        }
        let _ = DeleteObject(b.into());
        let _ = DeleteDC(dc);
        ReleaseDC(None, sc);
        p
    }
}

/// Clipboard bitmap (CF_DIB) → a .bmp file in memory, which WIC can read.
pub fn dib_to_bmp(dib: &[u8]) -> Option<Vec<u8>> {
    let u32_at = |o: usize| dib.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let head = u32_at(0)?;
    if head < 40 || head as usize > dib.len() {
        return None;
    }
    let bits = u16::from_le_bytes([*dib.get(14)?, *dib.get(15)?]) as u32;
    let compression = u32_at(16)?;
    let used = u32_at(32)?;
    let colours = if used > 0 { used } else if bits <= 8 { 1 << bits } else { 0 };
    // a plain header with BI_BITFIELDS keeps its three masks after the header
    let masks = if head == 40 && compression == 3 { 12 } else { 0 };
    let off = 14u32.checked_add(head)?.checked_add(masks)?.checked_add(colours.checked_mul(4)?)?;
    if off as usize - 14 > dib.len() {
        return None;
    }
    let mut v = Vec::with_capacity(dib.len() + 14);
    v.extend_from_slice(b"BM");
    v.extend_from_slice(&(dib.len() as u32 + 14).to_le_bytes());
    v.extend_from_slice(&[0; 4]);
    v.extend_from_slice(&off.to_le_bytes());
    v.extend_from_slice(dib);
    Some(v)
}

/// Pixels → clipboard bitmap (32-bit, bottom row first, as every app expects).
pub fn to_dib(p: &Pixels) -> Vec<u8> {
    let row = p.w as usize * 4;
    let mut v = Vec::with_capacity(40 + p.px.len());
    v.extend_from_slice(&40u32.to_le_bytes());
    v.extend_from_slice(&(p.w as i32).to_le_bytes());
    v.extend_from_slice(&(p.h as i32).to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&32u16.to_le_bytes());
    v.extend_from_slice(&0u32.to_le_bytes());
    v.extend_from_slice(&(p.px.len() as u32).to_le_bytes());
    v.extend_from_slice(&[0; 16]);
    for r in p.px.chunks_exact(row).rev() {
        v.extend_from_slice(r);
    }
    v
}

fn raw(b: HBITMAP) -> Option<Pixels> {
    // like `from_hbitmap`, but keeps an empty alpha channel as it is
    unsafe {
        let mut bm = BITMAP::default();
        if GetObjectW(b.into(), size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as _)) == 0 || bm.bmWidth <= 0 || bm.bmHeight == 0 {
            return None;
        }
        let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() },
            ..Default::default()
        };
        let mut px = vec![0u8; w as usize * h as usize * 4];
        let dc = GetDC(None);
        let n = GetDIBits(dc, b, 0, h as u32, Some(px.as_mut_ptr() as _), &mut bmi, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        (n != 0).then_some(Pixels { px, w: w as u32, h: h as u32 })
    }
}

/// An icon's pixels, also one that belongs to another program.
pub fn from_hicon(icon: windows::Win32::UI::WindowsAndMessaging::HICON) -> Option<Pixels> {
    use windows::Win32::UI::WindowsAndMessaging::{GetIconInfo, ICONINFO};
    unsafe {
        let mut i = ICONINFO::default();
        GetIconInfo(icon, &mut i).ok()?;
        let mask = raw(i.hbmMask);
        let colour = if i.hbmColor.is_invalid() { None } else { raw(i.hbmColor) };
        let _ = DeleteObject(i.hbmMask.into());
        if !i.hbmColor.is_invalid() {
            let _ = DeleteObject(i.hbmColor.into());
        }
        let mask = mask?;
        let mut p = match colour {
            Some(c) => c,
            None => {
                // black and white: the lower half of the mask is the picture
                let h = mask.h / 2;
                Pixels { px: mask.px[(mask.w * h * 4) as usize..].to_vec(), w: mask.w, h }
            }
        };
        if p.px.chunks_exact(4).all(|q| q[3] == 0) {
            for (q, m) in p.px.chunks_exact_mut(4).zip(mask.px.chunks_exact(4)) {
                q[3] = if m[0] == 0 { 255 } else { 0 };
            }
        }
        for q in p.px.chunks_exact_mut(4) {
            let a = q[3] as u32;
            for c in &mut q[..3] {
                *c = (*c as u32 * a / 255) as u8;
            }
        }
        Some(p)
    }
}

/// The picture at exactly `w`×`h`, with Windows' best filter.
pub fn resize(p: &Pixels, w: u32, h: u32) -> Option<Pixels> {
    if (p.w, p.h) == (w, h) {
        return Some(p.clone());
    }
    unsafe {
        let wic = wic().ok()?;
        let src = wic.CreateBitmapFromMemory(p.w, p.h, &GUID_WICPixelFormat32bppPBGRA, p.w * 4, &p.px).ok()?;
        let sc = wic.CreateBitmapScaler().ok()?;
        sc.Initialize(&src, w, h, WICBitmapInterpolationModeHighQualityCubic).ok()?;
        let mut px = vec![0u8; w as usize * h as usize * 4];
        sc.CopyPixels(std::ptr::null(), w * 4, &mut px).ok()?;
        for q in px.chunks_exact_mut(4) {
            let a = q[3]; // the filter may overshoot
            q[..3].iter_mut().for_each(|c| *c = (*c).min(a));
        }
        Some(Pixels { px, w, h })
    }
}

/// A sharp icon for a program, file, shortcut or `shell:AppsFolder\…`, up to 256 pixels.
pub fn shell_icon(path: &str) -> Option<Pixels> {
    let p = crate::util::wide_z(path);
    let p = unsafe {
        let f: IShellItemImageFactory = SHCreateItemFromParsingName(windows_core::PCWSTR(p.as_ptr()), None).ok()?;
        let b = f.GetImage(SIZE { cx: 256, cy: 256 }, SIIGBF_ICONONLY).ok()?;
        let r = from_hbitmap(b);
        let _ = DeleteObject(b.into());
        r?
    };
    // an app without large icons comes back as a small one in a big empty square
    let (mut x0, mut y0, mut x1, mut y1) = (p.w, p.h, 0, 0);
    for (i, q) in p.px.chunks_exact(4).enumerate() {
        if q[3] > 8 {
            let (x, y) = (i as u32 % p.w, i as u32 / p.w);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
        }
    }
    let side = x1.saturating_sub(x0).max(y1.saturating_sub(y0));
    if side == 0 {
        return None;
    }
    if side * 10 >= p.w * 6 {
        return Some(p);
    }
    let left = ((x0 + x1) / 2).saturating_sub(side / 2).min(p.w - side);
    let top = ((y0 + y1) / 2).saturating_sub(side / 2).min(p.h - side);
    let mut px = Vec::with_capacity((side * side * 4) as usize);
    for y in top..top + side {
        let a = ((y * p.w + left) * 4) as usize;
        px.extend_from_slice(&p.px[a..a + side as usize * 4]);
    }
    Some(Pixels { px, w: side, h: side })
}
