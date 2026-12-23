/// A slightly bouncy spring on real elapsed time.
#[derive(Clone, Copy, Debug)]
pub struct Spring {
    pub v: f32,
    pub vel: f32,
    pub t: f32,
    eps: f32,
    k: f32,
    c: f32,
}

impl Spring {
    pub fn new(v: f32, eps: f32) -> Spring {
        Spring { v, vel: 0.0, t: v, eps, k: 420.0, c: 34.0 }
    }
    /// A spring with no overshoot (for fades).
    pub fn smooth(v: f32, eps: f32) -> Spring {
        Spring { v, vel: 0.0, t: v, eps, k: 300.0, c: 36.0 }
    }
    /// Slow and soft, for light.
    pub fn gentle(v: f32, eps: f32) -> Spring {
        Spring { v, vel: 0.0, t: v, eps, k: 40.0, c: 13.0 }
    }
    pub fn set(&mut self, t: f32) {
        self.t = t;
    }
    pub fn jump(&mut self, v: f32) {
        self.v = v;
        self.t = v;
        self.vel = 0.0;
    }
    pub fn moving(&self) -> bool {
        self.v != self.t || self.vel != 0.0
    }
    /// Returns true while still moving.
    pub fn step(&mut self, dt: f32) -> bool {
        if !self.moving() {
            return false;
        }
        // sub-steps keep it stable when a frame is late
        let n = ((dt / 0.008).ceil() as i32).clamp(1, 8);
        let h = dt / n as f32;
        for _ in 0..n {
            let a = self.k * (self.t - self.v) - self.c * self.vel;
            self.vel += a * h;
            self.v += self.vel * h;
        }
        if (self.t - self.v).abs() < self.eps && self.vel.abs() < self.eps * 10.0 {
            self.jump(self.t);
            return false;
        }
        true
    }
}
