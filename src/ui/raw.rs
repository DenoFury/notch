//! Simple shapes and pictures written straight into a window's pixels. Opening Direct2D costs about a
//! millisecond each time, whatever is drawn; for motion that is mostly moving pictures this is ten
//! times cheaper. Pixels are premultiplied BGRA, coordinates are pixels.
use super::Color;
use crate::services::img::Pixels;

pub struct Raw<'a> {
    pub px: &'a mut [u8],
    pub stride: usize, // in pixels
    pub w: i32,
    pub h: i32,
}

fn bytes(c: Color) -> [f32; 4] {
    let a = c.a * 255.0;
    [c.b * a, c.g * a, c.r * a, a]
}

/// One box blur along lines of `n` values `step` apart; there are `lines` of them, `next` apart.
fn blur(a: &[f32], b: &mut [f32], n: usize, lines: usize, step: usize, next: usize, r: usize) {
    let k = 1.0 / (2 * r + 1) as f32;
    for l in 0..lines {
        let at = |i: usize| l * next + i * step;
        let mut sum: f32 = (0..=r.min(n - 1)).map(|i| a[at(i)]).sum();
        for i in 0..n {
            b[at(i)] = sum * k;
            if i + r + 1 < n {
                sum += a[at(i + r + 1)];
            }
            if i >= r {
                sum -= a[at(i - r)];
            }
        }
    }
}

impl Raw<'_> {
    fn at(&self, x: i32, y: i32) -> usize {
        (y as usize * self.stride + x as usize) * 4
    }

    pub fn clear(&mut self) {
        for y in 0..self.h {
            let a = self.at(0, y);
            self.px[a..a + self.w as usize * 4].fill(0);
        }
    }

    fn over(&mut self, i: usize, c: &[f32; 4], cover: f32) {
        let keep = 1.0 - c[3] / 255.0 * cover;
        for (p, v) in self.px[i..i + 4].iter_mut().zip(c) {
            *p = (*p as f32 * keep + v * cover + 0.5) as u8;
        }
    }

    /// A filled rectangle with round corners.
    pub fn fill(&mut self, x: f32, y: f32, w: f32, h: f32, rad: f32, c: Color) {
        let col = bytes(c);
        let solid = col.map(|v| (v + 0.5) as u8);
        let (cx, cy) = (x + w / 2.0, y + h / 2.0);
        for py in (y.floor() as i32).max(0)..((y + h).ceil() as i32).min(self.h) {
            let dy = (py as f32 + 0.5 - cy).abs() - h / 2.0 + rad;
            let (x0, x1) = ((x.floor() as i32).max(0), ((x + w).ceil() as i32).min(self.w));
            // the middle of a row is plain; only its ends need care
            let edge = (rad.ceil() as i32 + 1).min((x1 - x0) / 2 + 1);
            let plain = c.a >= 1.0 && dy <= rad - 0.5;
            let mut px = x0;
            while px < x1 {
                if plain && px == x0 + edge && x1 - edge > px {
                    let (a, b) = (self.at(px, py), self.at(x1 - edge, py));
                    self.px[a..b].chunks_exact_mut(4).for_each(|p| p.copy_from_slice(&solid));
                    px = x1 - edge;
                    continue;
                }
                let dx = (px as f32 + 0.5 - cx).abs() - w / 2.0 + rad;
                let d = if dx > 0.0 && dy > 0.0 { dx.hypot(dy) } else { dx.max(dy) };
                let cover = (rad - d + 0.5).clamp(0.0, 1.0);
                if cover > 0.0 {
                    let i = self.at(px, py);
                    self.over(i, &col, cover);
                }
                px += 1;
            }
        }
    }

    /// Put a picture there as it is, replacing what was.
    pub fn put(&mut self, p: &Pixels, x: i32, y: i32) {
        let (x0, x1) = (x.max(0), (x + p.w as i32).min(self.w));
        if x1 <= x0 {
            return;
        }
        for py in y.max(0)..(y + p.h as i32).min(self.h) {
            let (a, b) = (self.at(x0, py), self.at(x1, py));
            let s = ((py - y) as usize * p.w as usize + (x0 - x) as usize) * 4;
            self.px[a..b].copy_from_slice(&p.px[s..s + b - a]);
        }
    }

    /// Draw a picture scaled into a rectangle, over what's there.
    pub fn scaled(&mut self, p: &Pixels, x: f32, y: f32, w: f32, h: f32) {
        let (sx, sy) = (p.w as f32 / w, p.h as f32 / h);
        // a pixel of the picture, or nothing outside it, so its edges stay soft
        let get = |ix: i32, iy: i32| -> [f32; 4] {
            if ix < 0 || iy < 0 || ix >= p.w as i32 || iy >= p.h as i32 {
                return [0.0; 4];
            }
            let i = (iy as usize * p.w as usize + ix as usize) * 4;
            [p.px[i] as f32, p.px[i + 1] as f32, p.px[i + 2] as f32, p.px[i + 3] as f32]
        };
        for py in (y.floor() as i32).max(0)..((y + h).ceil() as i32).min(self.h) {
            let v = (py as f32 + 0.5 - y) * sy - 0.5;
            let (iy, fy) = (v.floor() as i32, v - v.floor());
            for px in (x.floor() as i32).max(0)..((x + w).ceil() as i32).min(self.w) {
                let u = (px as f32 + 0.5 - x) * sx - 0.5;
                let (ix, fx) = (u.floor() as i32, u - u.floor());
                let q = [get(ix, iy), get(ix + 1, iy), get(ix, iy + 1), get(ix + 1, iy + 1)];
                let k = [(1.0 - fx) * (1.0 - fy), fx * (1.0 - fy), (1.0 - fx) * fy, fx * fy];
                let mut c = [0f32; 4];
                for (q, k) in q.iter().zip(k) {
                    c.iter_mut().zip(q).for_each(|(c, q)| *c += q * k);
                }
                if c[3] > 0.5 {
                    let i = self.at(px, py);
                    self.over(i, &c, 1.0);
                }
            }
        }
    }

    /// Put soft black shadows under what is drawn: (blur, how far down, how dark) each, in pixels. Blurring
    /// here instead of drawing the text many times over keeps Direct2D from caching every copy.
    pub fn shadow(&mut self, layers: &[(usize, i32, f32)]) {
        let (w, h) = (self.w as usize, self.h as usize);
        let mut sum = vec![0f32; w * h];
        for (r, down, dark) in layers {
            let mut a: Vec<f32> = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).map(|(x, y)| self.px[(y * self.stride + x) * 4 + 3] as f32 / 255.0).collect();
            let mut b = vec![0f32; w * h];
            // three box blurs are as good as a real one
            for _ in 0..3 {
                blur(&a, &mut b, w, h, 1, w, *r);
                blur(&b, &mut a, h, w, w, 1, *r);
            }
            for y in 0..h {
                let from = y as i32 - down;
                if from >= 0 && from < h as i32 {
                    for x in 0..w {
                        let s = &mut sum[y * w + x];
                        *s += (1.0 - *s) * a[from as usize * w + x] * dark;
                    }
                }
            }
        }
        for y in 0..h {
            for x in 0..w {
                let p = &mut self.px[(y * self.stride + x) * 4 + 3];
                *p = (*p as f32 + sum[y * w + x] * (255.0 - *p as f32) + 0.5) as u8; // black: only the cover changes
            }
        }
    }

    /// Fill what is still see-through with a rounded black plate, under everything drawn.
    pub fn plate(&mut self, rad: f32, a: f32) {
        let old = self.take(0, 0, self.w, self.h);
        let Some(old) = old else { return };
        self.clear();
        self.fill(0.0, 0.0, self.w as f32, self.h as f32, rad, Color::BLACK.alpha(a));
        for y in 0..self.h {
            for x in 0..self.w {
                let i = self.at(x, y);
                let o = ((y * self.w + x) * 4) as usize;
                let keep = 1.0 - old.px[o + 3] as f32 / 255.0;
                for k in 0..4 {
                    self.px[i + k] = (old.px[o + k] as f32 + self.px[i + k] as f32 * keep + 0.5) as u8;
                }
            }
        }
    }

    /// Copy a part of the window out.
    pub fn take(&self, x: i32, y: i32, w: i32, h: i32) -> Option<Pixels> {
        if x < 0 || y < 0 || w <= 0 || h <= 0 || x + w > self.w || y + h > self.h {
            return None;
        }
        let px = (y..y + h).flat_map(|py| self.px[self.at(x, py)..self.at(x, py) + w as usize * 4].iter().copied()).collect();
        Some(Pixels { px, w: w as u32, h: h as u32 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shapes_and_pictures() {
        let mut b = vec![0u8; 40 * 20 * 4];
        let mut r = Raw { px: &mut b, stride: 40, w: 32, h: 20 };
        r.fill(2.0, 2.0, 28.0, 16.0, 6.0, Color::WHITE);
        let a = |r: &Raw, x: i32, y: i32| r.px[r.at(x, y) + 3];
        assert_eq!((a(&r, 16, 10), a(&r, 2, 10), a(&r, 1, 10), a(&r, 2, 2), a(&r, 31, 10)), (255, 255, 0, 0, 0));
        assert!((1..255).contains(&a(&r, 4, 3)) || (1..255).contains(&a(&r, 3, 4)), "soft corners");
        assert_eq!(a(&r, 3, 4), a(&r, 28, 4), "both sides the same");
        let dot = Pixels { px: vec![0, 0, 200, 255].repeat(16), w: 4, h: 4 };
        r.scaled(&dot, 10.0, 6.0, 4.0, 4.0);
        assert_eq!(r.take(10, 6, 4, 4).unwrap().px, dot.px, "at its own size nothing changes");
        r.scaled(&dot, 10.0, 6.0, 8.0, 8.0);
        assert_eq!(r.take(12, 8, 1, 1).unwrap().px, [0, 0, 200, 255]);
        r.put(&dot, 30, 18); // half outside
        let mut b = vec![0u8; 44 * 40 * 4];
        let mut r2 = Raw { px: &mut b, stride: 44, w: 40, h: 40 };
        r2.fill(15.0, 15.0, 10.0, 10.0, 0.0, Color::WHITE);
        r2.shadow(&[(2, 0, 0.5)]);
        let a = |r: &Raw, x: i32, y: i32| r.px[r.at(x, y) + 3];
        assert_eq!((a(&r2, 20, 20), a(&r2, 0, 0)), (255, 0));
        assert!(a(&r2, 13, 20) > a(&r2, 11, 20) && a(&r2, 11, 20) > 0, "fades out");
        assert_eq!((a(&r2, 13, 20), a(&r2, 20, 13)), (a(&r2, 26, 20), a(&r2, 20, 26)), "the same on all sides");
        assert!(r.take(30, 18, 4, 4).is_none());
    }
}
