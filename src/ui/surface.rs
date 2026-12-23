//! A borderless per-pixel-transparent window. Fully transparent pixels let the mouse through.
use super::canvas::Canvas;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Once;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::{w, Result, BOOL};

pub const CLASS: windows_core::PCWSTR = w!("NotchSurface");
static REGISTER: Once = Once::new();
static PRIVATE: AtomicBool = AtomicBool::new(false);

/// Keep all of Notch's windows out of screenshots and shared screens, now and later ones too.
pub fn hide_from_capture(on: bool) {
    unsafe extern "system" fn each(h: HWND, _: LPARAM) -> BOOL {
        unsafe {
            let mut b = [0u16; 64];
            let n = GetClassNameW(h, &mut b) as usize;
            if b[..n] == *CLASS.as_wide() {
                let a = if PRIVATE.load(Ordering::Relaxed) { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE };
                if let Err(e) = SetWindowDisplayAffinity(h, a) {
                    crate::log::write(&format!("hide from capture: {e:?}"));
                }
            }
        }
        BOOL(1)
    }
    if PRIVATE.swap(on, Ordering::Relaxed) != on {
        unsafe {
            let _ = EnumThreadWindows(windows::Win32::System::Threading::GetCurrentThreadId(), Some(each), LPARAM(0));
        }
    }
}

pub struct Surface {
    pub hwnd: HWND,
    dc: HDC,
    bmp: HBITMAP,
    bits: *mut u8, // its pixels, top-down premultiplied BGRA, `cap_w` wide
    cap_w: i32,
    cap_h: i32,
    pub scale: f32,
    /// Size and position of the last frame, in screen pixels.
    pub px: RECT,
    visible: bool,
}

impl Surface {
    /// `tool`: no taskbar button. `topmost`: above normal windows.
    pub fn new(topmost: bool, extra_ex: WINDOW_EX_STYLE) -> Result<Surface> {
        unsafe {
            let hinst = GetModuleHandleW(None)?;
            REGISTER.call_once(|| {
                let wc = WNDCLASSW {
                    lpfnWndProc: Some(crate::app::wndproc),
                    hInstance: hinst.into(),
                    lpszClassName: CLASS,
                    hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                    ..Default::default()
                };
                RegisterClassW(&wc);
            });
            let mut ex = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | extra_ex;
            if topmost {
                ex |= WS_EX_TOPMOST;
            }
            let hwnd = CreateWindowExW(ex, CLASS, w!("Notch"), WS_POPUP, 0, 0, 1, 1, None, None, Some(hinst.into()), None)?;
            if PRIVATE.load(Ordering::Relaxed) {
                let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
            }
            let dc = CreateCompatibleDC(None);
            Ok(Surface { hwnd, dc, bmp: HBITMAP::default(), bits: std::ptr::null_mut(), cap_w: 0, cap_h: 0, scale: 1.0, px: RECT::default(), visible: false })
        }
    }

    fn ensure(&mut self, w: i32, h: i32) -> Result<()> {
        if w <= self.cap_w && h <= self.cap_h {
            return Ok(());
        }
        // grow with some room so animations don't reallocate every frame
        let (nw, nh) = ((w as f32 * 1.25) as i32 + 8, (h as f32 * 1.25) as i32 + 8);
        unsafe {
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: nw,
                    biHeight: -nh,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let bmp = CreateDIBSection(Some(self.dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)?;
            SelectObject(self.dc, bmp.into());
            if !self.bmp.is_invalid() {
                let _ = DeleteObject(self.bmp.into());
            }
            self.bmp = bmp;
            self.bits = bits as *mut u8;
        }
        self.cap_w = nw;
        self.cap_h = nh;
        Ok(())
    }

    /// Paint a `w`×`h` DIP frame and show it with its top-left at screen pixel (x, y).
    pub fn paint(&mut self, x: i32, y: i32, w: f32, h: f32, f: impl FnOnce(&mut Canvas)) {
        let pw = (w * self.scale).ceil().max(1.0) as i32;
        let ph = (h * self.scale).ceil().max(1.0) as i32;
        if let Err(e) = self.ensure(pw, ph) {
            crate::log::write(&format!("surface: {e:?}"));
            return;
        }
        self.px = RECT { left: x, top: y, right: x + pw, bottom: y + ph };
        self.draw(RECT { left: 0, top: 0, right: pw, bottom: ph }, f);
        if !self.visible {
            self.show(true);
        }
    }

    /// Like `paint`, then `after` works on the pixels before they are shown.
    pub fn paint_then(&mut self, x: i32, y: i32, w: f32, h: f32, f: impl FnOnce(&mut Canvas), after: impl FnOnce(&mut super::Raw)) {
        let (pw, ph) = ((w * self.scale).ceil().max(1.0) as i32, (h * self.scale).ceil().max(1.0) as i32);
        if let Err(e) = self.ensure(pw, ph) {
            return crate::log::write(&format!("surface: {e:?}"));
        }
        let (dc, k) = (self.dc, self.scale);
        self.compose(x, y, pw, ph, |r| {
            match Canvas::begin(dc, RECT { left: 0, top: 0, right: pw, bottom: ph }, k) {
                Ok(mut c) => {
                    f(&mut c);
                    let _ = c.end();
                    unsafe {
                        let _ = GdiFlush();
                    }
                    after(r);
                }
                Err(e) => crate::log::write(&format!("paint: {e:?}")),
            }
        });
    }

    /// The current picture's pixels.
    pub fn raw(&mut self) -> Option<super::Raw<'_>> {
        if self.bits.is_null() {
            return None;
        }
        unsafe {
            let _ = GdiFlush();
        }
        let px = unsafe { std::slice::from_raw_parts_mut(self.bits, self.cap_w as usize * self.cap_h as usize * 4) };
        Some(super::Raw { px, stride: self.cap_w as usize, w: self.px.right - self.px.left, h: self.px.bottom - self.px.top })
    }

    /// Like `paint`, but `f` writes the pixels itself. `w` and `h` are pixels.
    pub fn compose(&mut self, x: i32, y: i32, w: i32, h: i32, f: impl FnOnce(&mut super::Raw)) {
        if let Err(e) = self.ensure(w, h) {
            return crate::log::write(&format!("surface: {e:?}"));
        }
        self.px = RECT { left: x, top: y, right: x + w, bottom: y + h };
        if let Some(mut r) = self.raw() {
            f(&mut r);
        }
        if let Err(e) = self.present(RECT { left: 0, top: 0, right: w, bottom: h }) {
            crate::log::write(&format!("paint: {e:?}"));
        }
        if !self.visible {
            self.show(true);
        }
    }

    /// Redraw small pill shapes in `r` (DIPs), over the plain background there. Written straight into
    /// the picture: opening a drawing surface costs fifty times as much as these few pixels.
    pub fn pills(&mut self, r: super::Rect, pills: &[super::Rect], c: super::Color) {
        let k = self.scale;
        let (w, h) = (self.px.right - self.px.left, self.px.bottom - self.px.top);
        let px = |v: f32| (v * k).floor() as i32;
        let area = RECT { left: px(r.x).max(0), top: px(r.y).max(0), right: px(r.right()).min(w), bottom: px(r.bottom()).min(h) };
        if self.bits.is_null() || area.right <= area.left || area.bottom <= area.top {
            return;
        }
        unsafe {
            let _ = GdiFlush();
            let row = |y: i32| self.bits.add(y as usize * self.cap_w as usize * 4);
            let base = (row(area.top).add(area.left as usize * 4) as *const [u8; 4]).read();
            for y in area.top..area.bottom {
                let line = std::slice::from_raw_parts_mut(row(y).add(area.left as usize * 4), (area.right - area.left) as usize * 4);
                for (i, p) in line.chunks_exact_mut(4).enumerate() {
                    let (cx, cy) = (area.left as f32 + i as f32 + 0.5, y as f32 + 0.5);
                    let mut cover = 0f32;
                    for b in pills {
                        let rad = b.w.min(b.h) * k / 2.0;
                        let dx = ((cx - (b.x + b.w / 2.0) * k).abs() - b.w * k / 2.0 + rad).max(0.0);
                        let dy = ((cy - (b.y + b.h / 2.0) * k).abs() - b.h * k / 2.0 + rad).max(0.0);
                        cover = cover.max((rad - dx.hypot(dy) + 0.5).clamp(0.0, 1.0));
                    }
                    for (o, (b, v)) in p.iter_mut().zip(base.iter().zip([c.b, c.g, c.r, 1.0])) {
                        *o = (*b as f32 * (1.0 - cover) + v * 255.0 * cover).round() as u8;
                    }
                }
            }
        }
        if let Err(e) = self.present(area) {
            crate::log::write(&format!("paint: {e:?}"));
        }
    }

    /// Draw only what's inside `r` (DIPs) again; coordinates stay the window's.
    pub fn part(&mut self, r: super::Rect, f: impl FnOnce(&mut Canvas)) {
        let k = self.scale;
        let (w, h) = (self.px.right - self.px.left, self.px.bottom - self.px.top);
        let area = RECT { left: ((r.x * k).floor() as i32).max(0), top: ((r.y * k).floor() as i32).max(0), right: ((r.right() * k).ceil() as i32).min(w), bottom: ((r.bottom() * k).ceil() as i32).min(h) };
        if !self.bits.is_null() && self.visible && area.right > area.left && area.bottom > area.top {
            self.draw(area, f);
        }
    }

    pub fn visible(&self) -> bool {
        self.visible
    }

    /// Debug builds: write the pixels to the test folder.
    #[cfg(debug_assertions)]
    pub fn dump(&mut self, name: &str) {
        let r = self.px;
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let px = self.raw().and_then(|p| p.take(0, 0, w, h));
        if let (true, Some(p), Some(f)) = (self.visible, px, crate::config::test_path(&format!("{name}.{}.{}.{w}.{h}.raw", r.left, r.top))) {
            let _ = std::fs::write(f, &p.px);
        }
    }

    fn draw(&mut self, area: RECT, f: impl FnOnce(&mut Canvas)) {
        let r = (|| -> Result<()> {
            let mut c = Canvas::begin(self.dc, area, self.scale)?;
            f(&mut c);
            c.end()?;
            self.present(area)
        })();
        if let Err(e) = r {
            crate::log::write(&format!("paint: {e:?}"));
        }
    }

    /// Show the changed `area` of the picture.
    fn present(&self, area: RECT) -> Result<()> {
        unsafe {
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
            let (at, from) = (POINT { x: self.px.left, y: self.px.top }, POINT::default());
            let size = SIZE { cx: self.px.right - self.px.left, cy: self.px.bottom - self.px.top };
            let info = UPDATELAYEREDWINDOWINFO {
                cbSize: size_of::<UPDATELAYEREDWINDOWINFO>() as u32,
                pptDst: &at,
                psize: &size,
                hdcSrc: self.dc,
                pptSrc: &from,
                pblend: &blend,
                dwFlags: ULW_ALPHA,
                prcDirty: &area,
                ..Default::default()
            };
            UpdateLayeredWindowIndirect(self.hwnd, &info).ok()?;
        }
        Ok(())
    }

    /// Move it without painting.
    pub fn move_to(&mut self, x: i32, y: i32) {
        let (w, h) = (self.px.right - self.px.left, self.px.bottom - self.px.top);
        self.px = RECT { left: x, top: y, right: x + w, bottom: y + h };
        unsafe {
            let _ = SetWindowPos(self.hwnd, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }

    pub fn show(&mut self, on: bool) {
        self.visible = on;
        unsafe {
            let _ = ShowWindow(self.hwnd, if on { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
    }

    /// A client-area mouse position in DIPs.
    pub fn dip(&self, lp: LPARAM) -> (f32, f32) {
        let x = (lp.0 & 0xffff) as i16 as f32;
        let y = ((lp.0 >> 16) & 0xffff) as i16 as f32;
        (x / self.scale, y / self.scale)
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
            let _ = DeleteDC(self.dc);
            if !self.bmp.is_invalid() {
                let _ = DeleteObject(self.bmp.into());
            }
        }
    }
}
