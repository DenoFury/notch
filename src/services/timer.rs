//! The focus timer (5 / 25 / 50 minute presets, or any length).
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Timer {
    pub end: Option<Instant>,
    pub minutes: u32,
    pub paused_left: Option<Duration>,
    pub rest: bool, // a break, not a focus session
}

impl Timer {
    pub fn start(&mut self, minutes: u32, rest: bool) {
        self.rest = rest;
        self.minutes = minutes;
        self.end = Some(Instant::now() + Duration::from_secs(minutes as u64 * 60));
        self.paused_left = None;
    }
    pub fn stop(&mut self) {
        self.end = None;
        self.paused_left = None;
    }
    pub fn running(&self) -> bool {
        self.end.is_some() || self.paused_left.is_some()
    }
    pub fn left(&self) -> Duration {
        if let Some(p) = self.paused_left {
            return p;
        }
        self.end.map(|e| e.saturating_duration_since(Instant::now())).unwrap_or_default()
    }
    pub fn name(&self) -> &'static str {
        if self.rest { "Break" } else { "Focus" }
    }
    /// 0 → 1 as the session goes by.
    pub fn progress(&self) -> f32 {
        let total = self.minutes.max(1) as f32 * 60.0;
        1.0 - self.left().as_secs_f32() / total
    }
    pub fn label(&self) -> String {
        let s = self.left().as_secs();
        format!("{}:{:02}", s / 60, s % 60)
    }
    /// True once, when the time is up.
    pub fn finished(&mut self) -> bool {
        if let Some(e) = self.end {
            if Instant::now() >= e {
                self.end = None;
                return true;
            }
        }
        false
    }
}
