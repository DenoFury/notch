//! Line icons on a 24×24 grid, written as SVG path data and turned into Direct2D geometry once.
//! Supports M L H V C S Q T A Z (and lower-case relative forms).
use super::canvas::Gfx;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows_numerics::Vector2;

pub const PLAY: &str = "M7 4v16l13-8z";
pub const PAUSE: &str = "M6 4h4v16H6zM14 4h4v16h-4z";
pub const PREV: &str = "M6 5h2v14H6zM20 5v14L9 12z";
pub const NEXT: &str = "M16 5h2v14h-2zM4 5v14l11-7z";
pub const GEAR: &str = "M12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z";
pub const SPEAKER: &str = "M11 5 6 9H2v6h4l5 4zM15.5 8.5a5 5 0 0 1 0 7M19 5a10 10 0 0 1 0 14";
pub const MUTE: &str = "M11 5 6 9H2v6h4l5 4zM22 9l-6 6M16 9l6 6";
pub const SUN: &str = "M12 16a4 4 0 1 0 0-8 4 4 0 0 0 0 8zM12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M6.3 17.7l-1.4 1.4M19.1 4.9l-1.4 1.4";
pub const WIFI: &str = "M5 12.5a10 10 0 0 1 14 0M8.5 16a5 5 0 0 1 7 0M2 8.8a15 15 0 0 1 20 0M12 20h.01";
pub const MIC: &str = "M12 2a3 3 0 0 0-3 3v7a3 3 0 0 0 6 0V5a3 3 0 0 0-3-3zM19 10v2a7 7 0 0 1-14 0v-2M12 19v3";
pub const BELL: &str = "M6 8a6 6 0 0 1 12 0c0 7 3 9 3 9H3s3-2 3-9M10.3 21a1.9 1.9 0 0 0 3.4 0";
pub const CAMERA: &str = "M12 16a6 6 0 1 0 0-12 6 6 0 0 0 0 12zM12 12a2 2 0 1 0 0-4 2 2 0 0 0 0 4zM8 21h8M12 16v5";
pub const TIMER: &str = "M10 2h4M12 14l3-3M12 22a8 8 0 1 0 0-16 8 8 0 0 0 0 16z";
pub const PLUS: &str = "M12 5v14M5 12h14";
pub const CLOSE: &str = "M18 6 6 18M6 6l12 12";
pub const CHECK: &str = "M20 6 9 17l-5-5";
pub const PIN: &str = "M12 17v5M9 10.8a2 2 0 0 1-1.1 1.8l-1.8.9A2 2 0 0 0 5 15.2V16a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1v-.8a2 2 0 0 0-1.1-1.8l-1.8-.9a2 2 0 0 1-1.1-1.8V7a1 1 0 0 1 1-1 2 2 0 0 0 0-4H8a2 2 0 0 0 0 4 1 1 0 0 1 1 1z";
pub const TRASH: &str = "M3 6h18M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2";
pub const SEARCH: &str = "M11 19a8 8 0 1 0 0-16 8 8 0 0 0 0 16zM21 21l-4.3-4.3";
pub const SCREENSHOT: &str = "M3 7V5a2 2 0 0 1 2-2h2M17 3h2a2 2 0 0 1 2 2v2M21 17v2a2 2 0 0 1-2 2h-2M7 21H5a2 2 0 0 1-2-2v-2M8 12h8";
pub const SCISSORS: &str = "M6 9a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM6 21a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM20 4 8.1 15.9M14.5 14.5 20 20M8.1 8.1 12 12";
pub const RECORD: &str = "M12 22a10 10 0 1 0 0-20 10 10 0 0 0 0 20zM12 16a4 4 0 1 0 0-8 4 4 0 0 0 0 8z";
pub const FILE: &str = "M15 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7zM14 2v4a2 2 0 0 0 2 2h4";
pub const IMAGE: &str = "M19 3H5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2V5a2 2 0 0 0-2-2zM9 11a2 2 0 1 0 0-4 2 2 0 0 0 0 4zM21 15l-3.1-3.1a2 2 0 0 0-2.8 0L6 21";
pub const PHONE: &str = "M17 2H7a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V4a2 2 0 0 0-2-2zM12 18h.01";
pub const GLOBE: &str = "M12 22a10 10 0 1 0 0-20 10 10 0 0 0 0 20zM2 12h20M12 2a15 15 0 0 1 0 20 15 15 0 0 1 0-20";
pub const LIST: &str = "M4 6h16M4 12h16M4 18h10";
pub const BATTERY: &str = "M16 6H4a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2zM22 11v2";
pub const BOLT: &str = "M13 2 3 14h9l-1 8 10-12h-9z";
pub const KEYBOARD: &str = "M20 5H4a2 2 0 0 0-2 2v10a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2V7a2 2 0 0 0-2-2zM6 9h.01M10 9h.01M14 9h.01M18 9h.01M7 15h10";
pub const HEADPHONES: &str = "M3 14h3a2 2 0 0 1 2 2v3a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-7a9 9 0 0 1 18 0v7a2 2 0 0 1-2 2h-1a2 2 0 0 1-2-2v-3a2 2 0 0 1 2-2h3";
pub const DOWNLOAD: &str = "M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4M7 10l5 5 5-5M12 15V3";
pub const HOME: &str = "M3 10.2 12 3l9 7.2V20a1 1 0 0 1-1 1h-5v-6h-6v6H4a1 1 0 0 1-1-1z";
pub const MUSIC: &str = "M9 18V5l12-2v13M9 18a3 3 0 1 1-6 0 3 3 0 0 1 6 0zM21 16a3 3 0 1 1-6 0 3 3 0 0 1 6 0z";
pub const TRAY: &str = "M22 12h-6l-2 3h-4l-2-3H2M5.5 5.1 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.5-6.9A2 2 0 0 0 16.8 4H7.2a2 2 0 0 0-1.7 1.1z";
pub const SLIDERS: &str = "M4 21v-7M4 10V3M12 21v-9M12 8V3M20 21v-5M20 12V3M1 14h6M9 8h6M17 16h6";
pub const GRID: &str = "M3 3h7v7H3zM14 3h7v7h-7zM14 14h7v7h-7zM3 14h7v7H3z";
pub const CHEVRON_UP: &str = "M18 15l-6-6-6 6";
pub const STAR: &str = "M12 2.5l2.9 6 6.6.9-4.8 4.6 1.2 6.5-5.9-3.2-5.9 3.2 1.2-6.5L2.5 9.4l6.6-.9z";
pub const LOCK: &str = "M19 11H5a2 2 0 0 0-2 2v7a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-7a2 2 0 0 0-2-2zM7 11V7a5 5 0 0 1 10 0v4";

pub(crate) fn geometry(g: &Gfx, path: &'static str) -> Option<ID2D1PathGeometry> {
    if let Some(geo) = g.icons.borrow().get(path) {
        return Some(geo.clone());
    }
    let geo = unsafe { build(g, path) }?;
    g.icons.borrow_mut().insert(path, geo.clone());
    Some(geo)
}

struct Tok<'a> {
    s: &'a [u8],
    i: usize,
}
impl Tok<'_> {
    fn skip(&mut self) {
        while self.i < self.s.len() && (self.s[self.i] == b' ' || self.s[self.i] == b',') {
            self.i += 1;
        }
    }
    fn cmd(&mut self) -> Option<u8> {
        self.skip();
        let c = *self.s.get(self.i)?;
        if c.is_ascii_alphabetic() {
            self.i += 1;
            Some(c)
        } else {
            None
        }
    }
    fn has_num(&mut self) -> bool {
        self.skip();
        matches!(self.s.get(self.i), Some(c) if c.is_ascii_digit() || *c == b'-' || *c == b'.' || *c == b'+')
    }
    fn num(&mut self) -> f32 {
        self.skip();
        let st = self.i;
        if matches!(self.s.get(self.i), Some(b'-') | Some(b'+')) {
            self.i += 1;
        }
        let mut dot = false;
        while let Some(&c) = self.s.get(self.i) {
            if c.is_ascii_digit() {
                self.i += 1;
            } else if c == b'.' && !dot {
                dot = true;
                self.i += 1;
            } else if c == b'e' || c == b'E' {
                self.i += 1;
                if matches!(self.s.get(self.i), Some(b'-') | Some(b'+')) {
                    self.i += 1;
                }
            } else {
                break;
            }
        }
        std::str::from_utf8(&self.s[st..self.i]).ok().and_then(|t| t.parse().ok()).unwrap_or(0.0)
    }
    fn flag(&mut self) -> bool {
        self.skip();
        let c = self.s.get(self.i).copied();
        self.i += 1;
        c == Some(b'1')
    }
}

unsafe fn build(g: &Gfx, path: &str) -> Option<ID2D1PathGeometry> {
    let geo = unsafe { g.factory.CreatePathGeometry() }.ok()?;
    let sink = unsafe { geo.Open() }.ok()?;
    let mut t = Tok { s: path.as_bytes(), i: 0 };
    let (mut x, mut y, mut sx, mut sy) = (0f32, 0f32, 0f32, 0f32);
    let (mut cx, mut cy) = (0f32, 0f32); // last control point, for S/T
    let mut open = false;
    let mut cmd = b'M';
    let p = |x: f32, y: f32| Vector2 { x, y };
    loop {
        if let Some(c) = t.cmd() {
            cmd = c;
        } else if !t.has_num() {
            break;
        }
        let rel = cmd.is_ascii_lowercase();
        let (bx, by) = if rel { (x, y) } else { (0.0, 0.0) };
        unsafe {
            match cmd.to_ascii_uppercase() {
                b'M' => {
                    if open {
                        sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    }
                    x = bx + t.num();
                    y = by + t.num();
                    sx = x;
                    sy = y;
                    sink.BeginFigure(p(x, y), D2D1_FIGURE_BEGIN_FILLED);
                    open = true;
                    cmd = if rel { b'l' } else { b'L' }; // further pairs are lines
                    cx = x;
                    cy = y;
                }
                b'L' => {
                    x = bx + t.num();
                    y = by + t.num();
                    sink.AddLine(p(x, y));
                    cx = x;
                    cy = y;
                }
                b'H' => {
                    x = bx + t.num();
                    sink.AddLine(p(x, y));
                    cx = x;
                    cy = y;
                }
                b'V' => {
                    y = by + t.num();
                    sink.AddLine(p(x, y));
                    cx = x;
                    cy = y;
                }
                b'C' | b'S' => {
                    let (x1, y1) = if cmd.to_ascii_uppercase() == b'C' { (bx + t.num(), by + t.num()) } else { (2.0 * x - cx, 2.0 * y - cy) };
                    let (x2, y2) = (bx + t.num(), by + t.num());
                    let (ex, ey) = (bx + t.num(), by + t.num());
                    sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: p(x1, y1), point2: p(x2, y2), point3: p(ex, ey) });
                    cx = x2;
                    cy = y2;
                    x = ex;
                    y = ey;
                }
                b'Q' | b'T' => {
                    let (x1, y1) = if cmd.to_ascii_uppercase() == b'Q' { (bx + t.num(), by + t.num()) } else { (2.0 * x - cx, 2.0 * y - cy) };
                    let (ex, ey) = (bx + t.num(), by + t.num());
                    sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT { point1: p(x1, y1), point2: p(ex, ey) });
                    cx = x1;
                    cy = y1;
                    x = ex;
                    y = ey;
                }
                b'A' => {
                    let rx = t.num();
                    let ry = t.num();
                    let rot = t.num();
                    let large = t.flag();
                    let sweep = t.flag();
                    let ex = bx + t.num();
                    let ey = by + t.num();
                    sink.AddArc(&D2D1_ARC_SEGMENT {
                        point: p(ex, ey),
                        size: D2D_SIZE_F { width: rx, height: ry },
                        rotationAngle: rot,
                        sweepDirection: if sweep { D2D1_SWEEP_DIRECTION_CLOCKWISE } else { D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE },
                        arcSize: if large { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL },
                    });
                    x = ex;
                    y = ey;
                    cx = x;
                    cy = y;
                }
                b'Z' => {
                    if open {
                        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                        open = false;
                    }
                    x = sx;
                    y = sy;
                    // a new subpath may follow without M; reopen at the start point
                    if t.has_num() || matches!(t.s.get(t.i), Some(c) if !c.is_ascii_alphabetic()) {
                        break;
                    }
                    if let Some(&c) = t.s.get(t.i) {
                        if c != b'M' && c != b'm' && c.is_ascii_alphabetic() {
                            sink.BeginFigure(p(x, y), D2D1_FIGURE_BEGIN_FILLED);
                            open = true;
                        }
                    }
                    continue;
                }
                _ => break,
            }
        }
    }
    unsafe {
        if open {
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
        }
        sink.Close().ok()?;
    }
    Some(geo)
}
