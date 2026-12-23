//! Drawing: one shared Direct2D software render target, bound to whichever window is painting.
//! Software drawing keeps the GPU driver out of the process (about 30 MB less) and is plenty
//! fast for these small surfaces.
use std::cell::RefCell;
use super::Rect;
use std::rc::Rc;
use std::collections::HashMap;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Gdi::HDC;
use windows_core::{w, Result, BOOL};
use windows_numerics::{Matrix3x2, Vector2};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}
impl Color {
    pub const WHITE: Color = Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };
    pub const BLACK: Color = Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 };
    pub const CLEAR: Color = Color { r: 0.0, g: 0.0, b: 0.0, a: 0.0 };
    pub const fn hex(v: u32) -> Color {
        Color { r: ((v >> 16) & 255) as f32 / 255.0, g: ((v >> 8) & 255) as f32 / 255.0, b: (v & 255) as f32 / 255.0, a: 1.0 }
    }
    pub fn rgb(r: f32, g: f32, b: f32) -> Color {
        Color { r, g, b, a: 1.0 }
    }
    pub fn alpha(self, a: f32) -> Color {
        Color { a: self.a * a, ..self }
    }
    pub fn mix(self, o: Color, t: f32) -> Color {
        Color { r: self.r + (o.r - self.r) * t, g: self.g + (o.g - self.g) * t, b: self.b + (o.b - self.b) * t, a: self.a + (o.a - self.a) * t }
    }
    fn d2d(self) -> D2D1_COLOR_F {
        D2D1_COLOR_F { r: self.r, g: self.g, b: self.b, a: self.a }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// A picture ready to draw (premultiplied BGRA), drawn "cover" into any rounded rectangle.
pub struct Image {
    brush: ID2D1BitmapBrush,
    pub w: u32,
    pub h: u32,
}

pub(crate) struct Gfx {
    pub factory: ID2D1Factory,
    pub dw: IDWriteFactory,
    pub rt: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    round: ID2D1StrokeStyle,
    formats: RefCell<HashMap<(u32, u32, Align, bool), IDWriteTextFormat>>,
    pub(crate) icons: RefCell<HashMap<&'static str, ID2D1PathGeometry>>,
    layers: RefCell<Vec<ID2D1Layer>>,
    /// The last few glows, so an island at rest doesn't compute its light again.
    glows: RefCell<Vec<(GlowKey, Rc<Image>)>>,
    depth: RefCell<usize>,
}

thread_local! {
    static GFX: RefCell<Option<Rc<Gfx>>> = const { RefCell::new(None) };
}

pub(crate) fn gfx() -> Rc<Gfx> {
    GFX.with(|g| {
        g.borrow_mut()
            .get_or_insert_with(|| std::rc::Rc::new(Gfx::new().expect("Direct2D is not available")))
            .clone()
    })
}

impl Gfx {
    fn new() -> Result<Gfx> {
        unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0,
                dpiY: 96.0,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };
            let rt = factory.CreateDCRenderTarget(&props)?;
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let brush = rt.CreateSolidColorBrush(&Color::WHITE.d2d(), None)?;
            let round = factory.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    dashCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    miterLimit: 10.0,
                    dashStyle: D2D1_DASH_STYLE_SOLID,
                    dashOffset: 0.0,
                },
                None,
            )?;
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            Ok(Gfx {
                factory,
                dw,
                rt,
                brush,
                round,
                formats: Default::default(),
                icons: Default::default(),
                layers: Default::default(),
                depth: RefCell::new(0),
                glows: Default::default(),
            })
        }
    }

    fn format(&self, size: f32, weight: u32, align: Align, wrap: bool) -> Option<IDWriteTextFormat> {
        let key = ((size * 4.0) as u32, weight, align, wrap);
        if let Some(f) = self.formats.borrow().get(&key) {
            return Some(f.clone());
        }
        unsafe {
            let f = self
                .dw
                .CreateTextFormat(if size >= 40.0 { w!("Segoe UI Variable Display") } else { w!("Segoe UI Variable Text") }, None, DWRITE_FONT_WEIGHT(weight as i32), DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, w!("en-us"))
                .ok()?;
            let _ = f.SetTextAlignment(match align {
                Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
            });
            if wrap {
                let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
                let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
            } else {
                let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                if let Ok(sign) = self.dw.CreateEllipsisTrimmingSign(&f) {
                    let _ = f.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 }, &sign);
                }
            }
            self.formats.borrow_mut().insert(key, f.clone());
            Some(f)
        }
    }
}

/// Bound to one window's bitmap for the length of one paint.
pub struct Canvas {
    g: Rc<Gfx>,
    ox: f32,
    oy: f32,
    scale: f32,
}

fn rr(x: f32, y: f32, w: f32, h: f32, r: f32) -> D2D1_ROUNDED_RECT {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h }, radiusX: r, radiusY: r }
}

fn mat(k: f32, x: f32, y: f32) -> Matrix3x2 {
    Matrix3x2 { m11: k, m12: 0.0, m21: 0.0, m22: k, m31: x, m32: y }
}

impl Canvas {
    /// Start drawing into the `area` of `dc` (in pixels) at `scale` pixels per DIP. Coordinates stay
    /// those of the whole window; everything outside the area is left as it was.
    pub(crate) fn begin(dc: HDC, area: RECT, scale: f32) -> Result<Canvas> {
        let (ox, oy) = (-area.left as f32 / scale, -area.top as f32 / scale);
        let g = gfx();
        unsafe {
            g.rt.SetDpi(96.0 * scale, 96.0 * scale);
            g.rt.BindDC(dc, &area)?;
            g.rt.BeginDraw();
            g.rt.Clear(Some(&Color::CLEAR.d2d()));
            g.rt.SetTransform(&mat(1.0, ox, oy));
        }
        Ok(Canvas { g, ox, oy, scale })
    }

    pub(crate) fn end(self) -> Result<()> {
        unsafe { self.g.rt.EndDraw(None, None) }
    }

    /// Move the origin (nests: pass negative values to undo).
    pub fn translate(&mut self, dx: f32, dy: f32) {
        self.ox += dx;
        self.oy += dy;
        unsafe { self.g.rt.SetTransform(&mat(1.0, self.ox, self.oy)) }
    }
    /// Pixels per DIP.
    pub fn scale(&self) -> f32 {
        self.scale
    }

    fn brush(&self, c: Color) -> &ID2D1SolidColorBrush {
        unsafe { self.g.brush.SetColor(&c.d2d()) };
        &self.g.brush
    }

    pub fn fill(&self, x: f32, y: f32, w: f32, h: f32, r: f32, c: Color) {
        if c.a <= 0.0 || w <= 0.0 || h <= 0.0 {
            return;
        }
        unsafe { self.g.rt.FillRoundedRectangle(&rr(x, y, w, h, r), self.brush(c)) }
    }

    pub fn stroke(&self, x: f32, y: f32, w: f32, h: f32, r: f32, width: f32, c: Color) {
        unsafe { self.g.rt.DrawRoundedRectangle(&rr(x, y, w, h, r), self.brush(c), width, None) }
    }

    pub fn circle(&self, cx: f32, cy: f32, r: f32, c: Color) {
        unsafe { self.g.rt.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { x: cx, y: cy }, radiusX: r, radiusY: r }, self.brush(c)) }
    }

    pub fn ellipse(&self, x: f32, y: f32, w: f32, h: f32, c: Color) {
        unsafe { self.g.rt.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { x: x + w / 2.0, y: y + h / 2.0 }, radiusX: w / 2.0, radiusY: h / 2.0 }, self.brush(c)) }
    }

    /// A round-ended curve: start, two points that pull it, end.
    pub fn curve(&self, p: [(f32, f32); 4], width: f32, c: Color) {
        let v = |p: (f32, f32)| Vector2 { x: p.0, y: p.1 };
        unsafe {
            let Ok(geo) = self.g.factory.CreatePathGeometry() else { return };
            let Ok(sink) = geo.Open() else { return };
            sink.BeginFigure(v(p[0]), D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: v(p[1]), point2: v(p[2]), point3: v(p[3]) });
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            let _ = sink.Close();
            self.g.rt.DrawGeometry(&geo, self.brush(c), width, &self.g.round);
        }
    }

    pub fn ring(&self, cx: f32, cy: f32, r: f32, width: f32, c: Color) {
        unsafe { self.g.rt.DrawEllipse(&D2D1_ELLIPSE { point: Vector2 { x: cx, y: cy }, radiusX: r, radiusY: r }, self.brush(c), width, None) }
    }

    pub fn line(&self, x1: f32, y1: f32, x2: f32, y2: f32, width: f32, c: Color) {
        unsafe { self.g.rt.DrawLine(Vector2 { x: x1, y: y1 }, Vector2 { x: x2, y: y2 }, self.brush(c), width, &self.g.round) }
    }

    /// A progress arc from 12 o'clock, clockwise, `frac` of a full turn.
    pub fn arc(&self, cx: f32, cy: f32, r: f32, width: f32, frac: f32, c: Color) {
        let frac = frac.clamp(0.0, 1.0);
        if frac >= 0.999 {
            return self.ring(cx, cy, r, width, c);
        }
        if frac <= 0.0 {
            return;
        }
        let a = frac * std::f32::consts::TAU;
        unsafe {
            let Ok(geo) = self.g.factory.CreatePathGeometry() else { return };
            let Ok(sink) = geo.Open() else { return };
            sink.BeginFigure(Vector2 { x: cx, y: cy - r }, D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: Vector2 { x: cx + r * a.sin(), y: cy - r * a.cos() },
                size: D2D_SIZE_F { width: r, height: r },
                rotationAngle: 0.0,
                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                arcSize: if frac > 0.5 { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL },
            });
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            let _ = sink.Close();
            self.g.rt.DrawGeometry(&geo, self.brush(c), width, &self.g.round);
        }
    }

    /// Light around a rounded rectangle, the same on every side: strong at the edge, fading like
    /// real light to nothing at `ext`. Blends from `c[0]` on the left to `c[1]` on the right.
    pub fn glow(&self, r: Rect, rad: f32, ext: f32, c: [Color; 2], opacity: f32) {
        if opacity < 0.004 {
            return;
        }
        let q = |v: f32| (v * 16.0).round() as i32;
        let key: GlowKey = [q(r.w), q(r.h), q(rad), q(ext), q(self.scale * 4.0), rgb(c[0]), rgb(c[1])];
        let hit = self.g.glows.borrow().iter().find(|g| g.0 == key).map(|g| g.1.clone());
        let img = hit.or_else(|| {
            let i = Rc::new(glow_image(r.w, r.h, rad, ext, c, 2.0 / self.scale)?);
            let mut l = self.g.glows.borrow_mut();
            if l.len() >= 4 {
                l.remove(0);
            }
            l.push((key, i.clone()));
            Some(i)
        });
        if let Some(i) = img {
            let s = 2.0 / self.scale;
            self.image(&i, r.x - ext, r.y - ext, i.w as f32 * s, i.h as f32 * s, 0.0, opacity.min(1.0));
        }
    }

    pub fn poly(&self, pts: &[(f32, f32)], c: Color) {
        if pts.len() < 3 {
            return;
        }
        unsafe {
            let Ok(geo) = self.g.factory.CreatePathGeometry() else { return };
            let Ok(sink) = geo.Open() else { return };
            sink.BeginFigure(Vector2 { x: pts[0].0, y: pts[0].1 }, D2D1_FIGURE_BEGIN_FILLED);
            let rest: Vec<Vector2> = pts[1..].iter().map(|&(x, y)| Vector2 { x, y }).collect();
            sink.AddLines(&rest);
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            let _ = sink.Close();
            self.g.rt.FillGeometry(&geo, self.brush(c), None);
        }
    }

    /// One line of text, cut with "…" when it doesn't fit. `weight`: 400 normal, 600 semibold, 700 bold.
    pub fn text(&self, s: &str, x: f32, y: f32, w: f32, h: f32, size: f32, weight: u32, align: Align, c: Color) {
        if s.is_empty() || w <= 0.0 || c.a <= 0.0 {
            return;
        }
        let Some(f) = self.g.format(size, weight, align, false) else { return };
        unsafe {
            self.g.rt.DrawText(
                &crate::util::wide(s),
                &f,
                &D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h },
                self.brush(c),
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    /// Wrapped text from the top of the box; returns the height used.
    pub fn text_wrap(&self, s: &str, x: f32, y: f32, w: f32, max_h: f32, size: f32, weight: u32, align: Align, c: Color) -> f32 {
        let Some(f) = self.g.format(size, weight, align, true) else { return 0.0 };
        unsafe {
            let Ok(l) = self.g.dw.CreateTextLayout(&crate::util::wide(s), &f, w.max(1.0), max_h.max(1.0)) else { return 0.0 };
            self.g.rt.DrawTextLayout(Vector2 { x, y }, &l, self.brush(c), D2D1_DRAW_TEXT_OPTIONS_CLIP);
            let mut m = DWRITE_TEXT_METRICS::default();
            let _ = l.GetMetrics(&mut m);
            m.height.min(max_h)
        }
    }

    /// A paragraph measured before, see `para`.
    pub fn para(&self, p: &Para, x: f32, y: f32, c: Color) {
        unsafe { self.g.rt.DrawTextLayout(Vector2 { x, y }, &p.0, self.brush(c), D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT) }
    }

    /// Width of one line of text.
    pub fn measure(&self, s: &str, size: f32, weight: u32) -> f32 {
        measure(s, size, weight)
    }

    /// Draw `img` to cover the box (centre-cropped), clipped to its rounded corners.
    pub fn image(&self, img: &Image, x: f32, y: f32, w: f32, h: f32, r: f32, opacity: f32) {
        let k = (w / img.w as f32).max(h / img.h as f32);
        let dx = x + (w - img.w as f32 * k) / 2.0;
        let dy = y + (h - img.h as f32 * k) / 2.0;
        unsafe {
            img.brush.SetTransform(&mat(k, dx, dy));
            img.brush.SetOpacity(opacity);
            self.g.rt.FillRoundedRectangle(&rr(x, y, w, h, r), &img.brush);
        }
    }

    /// Everything until `pop_clip` is clipped to this rectangle.
    pub fn clip(&self, x: f32, y: f32, w: f32, h: f32) {
        unsafe { self.g.rt.PushAxisAlignedClip(&D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h }, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) }
    }
    pub fn pop_clip(&self) {
        unsafe { self.g.rt.PopAxisAlignedClip() }
    }

    /// Everything until `pop_layer` is drawn at `opacity`, clipped to a rounded rectangle.
    pub fn layer(&self, x: f32, y: f32, w: f32, h: f32, r: f32, opacity: f32) {
        unsafe {
            let mut depth = self.g.depth.borrow_mut();
            let mut layers = self.g.layers.borrow_mut();
            if layers.len() <= *depth {
                match self.g.rt.CreateLayer(None) {
                    Ok(l) => layers.push(l),
                    Err(_) => return,
                }
            }
            let mask: Option<ID2D1Geometry> = self
                .g
                .factory
                .CreateRoundedRectangleGeometry(&rr(x, y, w, h, r))
                .ok()
                .and_then(|m| windows_core::Interface::cast(&m).ok());
            let mut params = D2D1_LAYER_PARAMETERS {
                contentBounds: D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h },
                geometricMask: std::mem::ManuallyDrop::new(mask),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: mat(1.0, 0.0, 0.0),
                opacity,
                opacityBrush: std::mem::ManuallyDrop::new(None),
                layerOptions: D2D1_LAYER_OPTIONS_NONE,
            };
            self.g.rt.PushLayer(&params, &layers[*depth]);
            std::mem::ManuallyDrop::drop(&mut params.geometricMask);
            *depth += 1;
        }
    }
    pub fn pop_layer(&self) {
        unsafe {
            let mut depth = self.g.depth.borrow_mut();
            if *depth > 0 {
                *depth -= 1;
                self.g.rt.PopLayer();
            }
        }
    }

    /// A 24×24 icon (see `icons.rs`) at `size` DIP, stroked like the design's line icons.
    pub fn icon(&self, path: &'static str, x: f32, y: f32, size: f32, c: Color) {
        self.icon_ex(path, x, y, size, c, false);
    }
    /// The same icon, filled.
    pub fn icon_fill(&self, path: &'static str, x: f32, y: f32, size: f32, c: Color) {
        self.icon_ex(path, x, y, size, c, true);
    }
    fn icon_ex(&self, path: &'static str, x: f32, y: f32, size: f32, c: Color, filled: bool) {
        let Some(geo) = super::icons::geometry(&self.g, path) else { return };
        let k = size / 24.0;
        unsafe {
            self.g.rt.SetTransform(&Matrix3x2 { m11: k, m12: 0.0, m21: 0.0, m22: k, m31: self.ox + x, m32: self.oy + y });
            if filled {
                self.g.rt.FillGeometry(&geo, self.brush(c), None);
            } else {
                self.g.rt.DrawGeometry(&geo, self.brush(c), 2.0, &self.g.round);
            }
            self.g.rt.SetTransform(&mat(1.0, self.ox, self.oy));
        }
    }
}

/// Wrapped text whose letters can be found: for the text editor.
pub struct Para(IDWriteTextLayout);

pub fn para(s: &[u16], size: f32, weight: u32, w: f32) -> Option<Para> {
    let g = gfx();
    let f = g.format(size, weight, Align::Left, true)?;
    unsafe { g.dw.CreateTextLayout(s, &f, w, 1e6).ok().map(Para) }
}

impl Para {
    pub fn height(&self) -> f32 {
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe {
            let _ = self.0.GetMetrics(&mut m);
        }
        m.height
    }
    /// Where the caret goes before the letter at `i`: left, top and height.
    pub fn caret(&self, i: usize) -> (f32, f32, f32) {
        let (mut x, mut y, mut m) = (0.0, 0.0, DWRITE_HIT_TEST_METRICS::default());
        unsafe {
            let _ = self.0.HitTestTextPosition(i as u32, false, &mut x, &mut y, &mut m);
        }
        (x, y, m.height)
    }
    /// The letter boundary closest to a point.
    pub fn at(&self, x: f32, y: f32) -> usize {
        let (mut after, mut inside, mut m) = (BOOL(0), BOOL(0), DWRITE_HIT_TEST_METRICS::default());
        unsafe {
            let _ = self.0.HitTestPoint(x, y, &mut after, &mut inside, &mut m);
        }
        (m.textPosition + if after.as_bool() { m.length } else { 0 }) as usize
    }
}

/// How tall text gets when wrapped to `w`.
pub fn wrapped(s: &str, w: f32, size: f32, weight: u32) -> f32 {
    para(&crate::util::wide(s), size, weight, w).map(|p| p.height()).unwrap_or(0.0)
}

pub fn measure(s: &str, size: f32, weight: u32) -> f32 {
    let g = gfx();
    let Some(f) = g.format(size, weight, Align::Left, false) else { return 0.0 };
    unsafe {
        let Ok(l) = g.dw.CreateTextLayout(&crate::util::wide(s), &f, 10000.0, 100.0) else { return 0.0 };
        let mut m = DWRITE_TEXT_METRICS::default();
        let _ = l.GetMetrics(&mut m);
        m.widthIncludingTrailingWhitespace
    }
}

type GlowKey = [i32; 7];

fn rgb(c: Color) -> i32 {
    ((c.r * 255.0) as i32) << 16 | ((c.g * 255.0) as i32) << 8 | (c.b * 255.0) as i32
}

/// How bright the light is `d` away from the edge (1 at the edge, 0 at `ext`).
pub fn falloff(d: f32, ext: f32) -> f32 {
    if d <= 0.0 {
        return 1.0;
    }
    let t = d / ext;
    if t >= 1.0 {
        return 0.0;
    }
    // a tight halo inside a wide one, eased to exactly nothing so there is no visible rim
    let (near, wide) = (t / 0.16, t / 0.46);
    (0.26 * (-near * near).exp() + 0.74 * (-wide * wide).exp()) * (1.0 - t * t)
}

/// The glow as a picture, `step` DIP per pixel (it is smooth, so half resolution is plenty).
fn glow_image(w: f32, h: f32, rad: f32, ext: f32, c: [Color; 2], step: f32) -> Option<Image> {
    let (nx, ny) = (((w + 2.0 * ext) / step).ceil() as usize, ((h + 2.0 * ext) / step).ceil() as usize);
    if nx == 0 || ny == 0 || nx * ny > 4_000_000 {
        return None;
    }
    let (hw, hh) = (w / 2.0, h / 2.0);
    let rad = rad.min(hw).min(hh);
    let table: Vec<f32> = (0..=256).map(|i| falloff(i as f32 / 256.0 * ext, ext)).collect();
    let cols: Vec<[f32; 3]> = (0..nx)
        .map(|i| {
            let t = (((i as f32 + 0.5) * step - ext) / w).clamp(0.0, 1.0);
            let m = c[0].mix(c[1], t * t * (3.0 - 2.0 * t));
            [m.b, m.g, m.r]
        })
        .collect();
    let qx: Vec<f32> = (0..nx).map(|i| ((i as f32 + 0.5) * step - ext - hw).abs() - hw + rad).collect();
    let mut px = vec![0u8; nx * ny * 4];
    let mut seed = 0x9e3779b9u32;
    for (y, row) in px.chunks_exact_mut(nx * 4).enumerate() {
        let qy = ((y as f32 + 0.5) * step - ext - hh).abs() - hh + rad;
        for (x, p) in row.chunks_exact_mut(4).enumerate() {
            let qx = qx[x];
            let d = if qx > 0.0 && qy > 0.0 { (qx * qx + qy * qy).sqrt() } else { qx.max(qy) } - rad;
            let f = if d <= 0.0 { 1.0 } else { table[((d / ext * 256.0) as usize).min(256)] };
            if f <= 0.0 {
                continue;
            }
            // a trace of noise hides the steps between the 256 shades
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let n = (seed >> 24) as f32 / 256.0;
            let a = (f * 255.0 + n).min(255.0).floor();
            for (o, k) in p.iter_mut().zip(cols[x]) {
                *o = (f * k * 255.0 + n).floor().min(a) as u8;
            }
            p[3] = a as u8;
        }
    }
    Image::from_bgra(&px, nx as u32, ny as u32)
}

impl Image {
    /// From premultiplied BGRA pixels.
    pub fn from_bgra(px: &[u8], w: u32, h: u32) -> Option<Image> {
        let g = gfx();
        unsafe {
            let bmp = g
                .rt
                .CreateBitmap(
                    D2D_SIZE_U { width: w, height: h },
                    Some(px.as_ptr() as _),
                    w * 4,
                    &D2D1_BITMAP_PROPERTIES {
                        pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                        dpiX: 96.0,
                        dpiY: 96.0,
                    },
                )
                .ok()?;
            let brush = g
                .rt
                .CreateBitmapBrush(
                    &bmp,
                    Some(&D2D1_BITMAP_BRUSH_PROPERTIES {
                        extendModeX: D2D1_EXTEND_MODE_CLAMP,
                        extendModeY: D2D1_EXTEND_MODE_CLAMP,
                        interpolationMode: D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    }),
                    None,
                )
                .ok()?;
            Some(Image { brush, w, h })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn light_fades_evenly() {
        let v: Vec<f32> = (0..=40).map(|d| falloff(d as f32, 40.0)).collect();
        assert_eq!((v[0], v[40]), (1.0, 0.0));
        assert!(v.windows(2).all(|p| p[1] <= p[0]), "always dimmer further out");
        assert!(v[38] < 0.01, "no visible rim: {}", v[38]);
    }
}
