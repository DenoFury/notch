//! The calculator widget: numbers, + - * / % ^, brackets and a few functions.

struct P<'a> {
    s: &'a [u8],
    i: usize,
    depth: u32,
}

const FUNCS: [(&str, fn(f64) -> f64); 9] =
    [("sqrt", f64::sqrt), ("sin", f64::sin), ("cos", f64::cos), ("tan", f64::tan), ("log", f64::log10), ("ln", f64::ln), ("abs", f64::abs), ("round", f64::round), ("floor", f64::floor)];

impl P<'_> {
    fn peek(&mut self) -> u8 {
        while self.s.get(self.i) == Some(&b' ') {
            self.i += 1;
        }
        self.s.get(self.i).copied().unwrap_or(0)
    }
    fn eat(&mut self, c: u8) -> bool {
        let y = self.peek() == c;
        self.i += y as usize;
        y
    }

    fn sum(&mut self) -> Option<f64> {
        let mut v = self.product()?;
        loop {
            if self.eat(b'+') {
                v += self.product()?;
            } else if self.eat(b'-') {
                v -= self.product()?;
            } else {
                return Some(v);
            }
        }
    }

    fn product(&mut self) -> Option<f64> {
        let mut v = self.signed()?;
        loop {
            if self.eat(b'*') {
                v *= self.signed()?;
            } else if self.eat(b'/') {
                v /= self.signed()?;
            } else if self.eat(b'%') {
                v %= self.signed()?;
            } else if self.peek() == b'(' || self.s.get(self.i).is_some_and(|c| c.is_ascii_alphabetic()) {
                v *= self.signed()?; // 2(3+4), 2pi
            } else {
                return Some(v);
            }
        }
    }

    fn signed(&mut self) -> Option<f64> {
        // the text can be long: brackets and signs may not pile up endlessly
        self.depth += 1;
        if self.depth > 60 {
            return None;
        }
        let v = if self.eat(b'-') {
            self.signed().map(|v| -v)
        } else if self.eat(b'+') {
            self.signed()
        } else {
            self.power()
        };
        self.depth -= 1;
        v
    }

    fn power(&mut self) -> Option<f64> {
        let mut v = self.atom()?;
        // "15%" on its own is 0.15; "15 % 4" is the remainder
        let at = self.i;
        if self.eat(b'%') && !(self.peek().is_ascii_alphanumeric() || matches!(self.peek(), b'(' | b'.')) {
            v /= 100.0;
        } else {
            self.i = at;
        }
        if self.eat(b'^') { Some(v.powf(self.signed()?)) } else { Some(v) }
    }

    fn atom(&mut self) -> Option<f64> {
        if self.eat(b'(') {
            let v = self.sum()?;
            return self.eat(b')').then_some(v);
        }
        self.peek();
        let from = self.i;
        let c = |p: &Self| p.s.get(p.i).copied().unwrap_or(0);
        if c(self).is_ascii_alphabetic() {
            while c(self).is_ascii_alphabetic() {
                self.i += 1;
            }
            let name = std::str::from_utf8(&self.s[from..self.i]).ok()?;
            return match name {
                "pi" => Some(std::f64::consts::PI),
                "e" => Some(std::f64::consts::E),
                _ => {
                    let f = FUNCS.iter().find(|f| f.0 == name)?.1;
                    self.eat(b'(').then_some(())?;
                    let v = self.sum()?;
                    self.eat(b')').then(|| f(v))
                }
            };
        }
        while c(self).is_ascii_digit() || c(self) == b'.' {
            self.i += 1;
        }
        std::str::from_utf8(&self.s[from..self.i]).ok()?.parse().ok()
    }
}

/// The result, or None while it isn't a complete sum.
pub fn eval(s: &str) -> Option<f64> {
    // "of" as in "15% of 80"; a comma is a decimal point
    let s = s.to_lowercase().replace('×', "*").replace('÷', "/").replace("**", "^").replace(',', ".").replace("% of ", "/100*");
    if s.trim().is_empty() || s.len() > 200 || !s.is_ascii() {
        return None;
    }
    let mut p = P { s: s.as_bytes(), i: 0, depth: 0 };
    let v = p.sum()?;
    (p.peek() == 0 && v.is_finite()).then_some(v)
}

/// At most ten figures, without the noise of binary fractions (0.1 + 0.2 = 0.3).
pub fn show(v: f64) -> String {
    if v == 0.0 {
        return "0".into();
    }
    let size = v.abs().log10().floor() as i32;
    if !(-6..=14).contains(&size) {
        let s = format!("{v:.6e}");
        let (m, e) = s.split_once('e').unwrap_or((&s, "0"));
        return format!("{}e{e}", if m.contains('.') { m.trim_end_matches('0').trim_end_matches('.') } else { m });
    }
    let s = format!("{v:.*}", (9 - size).max(0) as usize);
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sums() {
        for (s, want) in [
            ("1+2*3", "7"),
            ("12*(3+4)", "84"),
            ("0,1 + 0,2", "0.3"),
            ("2^3^2", "512"),
            ("-2^2", "-4"),
            ("2^-1", "0.5"),
            ("15%", "0.15"),
            ("15% of 80", "12"),
            ("15%*80", "12"),
            ("17 % 5", "2"),
            ("sqrt(16) + abs(-3)", "7"),
            ("2pi", "6.283185307"),
            ("2(3+4)", "14"),
            ("10/4", "2.5"),
            ("1234567*1000", "1234567000"),
            ("9^99", "2.951267e94"),
            ("6÷3×2", "4"),
        ] {
            assert_eq!(eval(s).map(show).as_deref(), Some(want), "{s}");
        }
        for s in ["", "1+", "(1", "1/0", "abc", "1 2", "sqrt", "2**", "9^999999", "sqrt(-1)"] {
            assert!(eval(s).is_none(), "{s}");
        }
        assert!(eval(&"(".repeat(190)).is_none() && eval(&"-".repeat(190)).is_none());
    }
}
