//! A small cat beside the island. It blinks now and then, bobs its head to the music, and curls up
//! asleep after three quiet minutes; asleep it costs nothing. Only its own corner is redrawn.
use crate::app::State;
use crate::ui::{Align, Canvas, Color, Rect};
use std::time::{Duration, Instant};

pub const W: f32 = 34.0;
pub const H: f32 = 30.0;
const SLEEP: Duration = Duration::from_secs(180);

/// Fur, darker marks, belly.
fn coat(name: &str) -> Option<[u32; 3]> {
    Some(match name {
        "cat" => [0xa7a7ae, 0x6e6e76, 0xe7e7ea],
        "ginger" => [0xf0a35e, 0xc46f2c, 0xfde3c8],
        "black" => [0x34343a, 0x1d1d21, 0x56565e],
        "white" => [0xf4f4f6, 0xc9c9cf, 0xffffff],
        _ => return None,
    })
}

pub struct Pet {
    blink: bool,
    asleep: bool,
    bob: f32,
    tail: f32,
    active: Instant,
    moved: f32,
    pub running: bool,
}

impl Default for Pet {
    fn default() -> Pet {
        Pet { blink: false, asleep: false, bob: 0.0, tail: 0.0, active: Instant::now(), moved: 0.0, running: false }
    }
}

pub fn on(st: &State) -> bool {
    coat(st.cfg.str("pet")).is_some()
}

impl Pet {
    /// Something happens: wake up. Returns whether it was asleep.
    pub fn wake(&mut self) -> bool {
        self.active = Instant::now();
        std::mem::take(&mut self.asleep)
    }

    pub fn resting(&self) -> bool {
        self.asleep
    }

    /// Its timer fired: returns how long until the next change, or None to sleep.
    pub fn next(&mut self) -> Option<u32> {
        if self.blink {
            self.blink = false;
            return Some(crate::util::random(2500, 7000));
        }
        if self.active.elapsed() > SLEEP {
            (self.asleep, self.bob, self.tail) = (true, 0.0, 0.0);
            return None;
        }
        self.blink = true;
        self.tail = crate::util::random(0, 200) as f32 / 100.0 - 1.0;
        Some(140)
    }

    /// Follow the music, about eight times a second. Returns whether to redraw.
    pub fn dance(&mut self, phase: f32, peak: f32) -> bool {
        if (phase - self.moved).abs() < 0.12 {
            return false;
        }
        self.moved = phase;
        self.active = Instant::now();
        self.bob = self.bob * 0.4 + peak.min(1.0) * 0.6;
        self.tail = (phase * 3.0).sin();
        true
    }

    /// Draw it at `r`, its feet on the lower edge.
    pub fn draw(&self, c: &mut Canvas, st: &State, r: Rect) {
        let name = st.cfg.str("pet");
        let Some(fur) = coat(name) else { return };
        let [fur, dark, belly] = fur.map(Color::hex);
        let black = name == "black";
        let edge = if black { fur.mix(Color::WHITE, 0.38) } else { fur.mix(Color::BLACK, 0.62) };
        let eye = if black { Color::hex(0xd9e86a) } else { Color::hex(0x141418) };
        c.translate(r.x, r.y);
        if self.asleep { sleeping(c, fur, edge, eye, st.accent()) } else { self.sitting(c, fur, dark, belly, edge, eye) }
        c.translate(-r.x, -r.y);
    }

    fn sitting(&self, c: &Canvas, fur: Color, dark: Color, belly: Color, edge: Color, eye: Color) {
        let sway = self.tail * 3.0;
        for (w, col) in [(5.2, edge), (3.4, fur)] {
            c.curve([(22.0, 27.0), (30.5, 27.0), (31.0 + sway * 0.6, 18.0), (28.0 + sway * 0.7, 13.0)], w, col);
        }
        oval(c, 7.0, 15.0, 18.0, 14.5, fur, Some(edge));
        oval(c, 12.0, 19.0, 8.0, 9.0, belly, None);
        oval(c, 10.5, 26.0, 5.0, 3.5, belly, Some(edge));
        oval(c, 16.5, 26.0, 5.0, 3.5, belly, Some(edge));
        let y = 3.0 + self.bob * 2.2; // the head goes with the music
        for ear in [[(7.5, y + 6.0), (9.0, y - 1.5), (14.0, y + 3.0)], [(24.5, y + 6.0), (23.0, y - 1.5), (18.0, y + 3.0)]] {
            triangle(c, ear, fur, edge);
        }
        oval(c, 6.5, y + 1.5, 19.0, 15.0, fur, Some(edge));
        for dx in [-2.0, 0.0, 2.0] {
            c.line(16.0 + dx, y + 2.9, 16.0 + dx, y + 5.0, 1.1, dark);
        }
        for x in [10.8, 18.4] {
            if self.blink {
                c.line(x, y + 9.0, x + 2.8, y + 9.0, 1.1, eye);
            } else {
                oval(c, x, y + 7.0, 2.8, 3.6, eye, None);
                oval(c, x + 1.4, y + 7.5, 1.0, 1.0, Color::WHITE.alpha(0.86), None);
            }
        }
        oval(c, 15.1, y + 10.6, 1.8, 1.3, Color::hex(0xff8fa3), None);
        for x in [14.2, 16.0] {
            smile(c, x, y + 11.9, 1.8, 0.9, 0.8, eye.alpha(0.82));
        }
    }
}

fn sleeping(c: &Canvas, fur: Color, edge: Color, eye: Color, z: Color) {
    oval(c, 4.0, 16.0, 26.0, 13.0, fur, Some(edge));
    for (w, col) in [(4.6, edge), (3.0, fur)] {
        c.curve([(28.0, 24.5), (29.5, 28.8), (12.0, 29.0), (8.0, 26.6)], w, col);
    }
    triangle(c, [(7.0, 19.0), (8.5, 13.5), (12.5, 17.0)], fur, edge);
    oval(c, 5.0, 15.5, 12.0, 10.0, fur, Some(edge));
    smile(c, 7.5, 20.4, 3.0, 1.0, 1.0, eye);
    smile(c, 11.5, 20.4, 3.0, 1.0, 1.0, eye);
    c.text("z", 20.0, 3.0, 12.0, 10.0, 8.0, 700, Align::Center, z);
}

fn oval(c: &Canvas, x: f32, y: f32, w: f32, h: f32, fill: Color, edge: Option<Color>) {
    if let Some(e) = edge {
        c.ellipse(x - 0.5, y - 0.5, w + 1.0, h + 1.0, e);
        c.ellipse(x + 0.5, y + 0.5, w - 1.0, h - 1.0, fill);
    } else {
        c.ellipse(x, y, w, h, fill);
    }
}

fn triangle(c: &Canvas, p: [(f32, f32); 3], fill: Color, edge: Color) {
    c.poly(&p, fill);
    for i in 0..2 {
        c.line(p[i].0, p[i].1, p[i + 1].0, p[i + 1].1, 1.1, edge);
    }
}

/// The lower half of an ellipse.
fn smile(c: &Canvas, x: f32, y: f32, w: f32, h: f32, width: f32, col: Color) {
    c.curve([(x, y), (x + w * 0.2, y + h * 1.3), (x + w * 0.8, y + h * 1.3), (x + w, y)], width, col);
}
