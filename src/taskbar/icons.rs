//! App icons at exactly the sizes they're drawn, made on a worker thread and kept.
use crate::services::img::{self, Pixels};
use crate::ui::{Canvas, Image};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use windows::Win32::Foundation::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Where a picture comes from.
#[derive(Clone)]
pub enum From {
    /// A program, shortcut or Store app, else the icon its window carries.
    App(isize),
    /// What the app sent to the tray, its program and process.
    Tray(Arc<Pixels>, String, u32),
}

#[derive(Default)]
pub struct Icons {
    map: HashMap<(String, u32), (Image, Pixels)>,
    asked: HashSet<(String, u32)>,
    /// Goes up when pictures arrive.
    pub made: u32,
}

fn window_icon(h: isize) -> Option<Pixels> {
    let h = HWND(h as _);
    unsafe {
        let mut r = 0usize;
        SendMessageTimeoutW(h, WM_GETICON, WPARAM(ICON_BIG as usize), LPARAM(0), SMTO_ABORTIFHUNG, 100, Some(&mut r));
        if r == 0 {
            r = GetClassLongPtrW(h, GCLP_HICON);
        }
        (r != 0).then(|| img::from_hicon(HICON(r as _))).flatten()
    }
}

/// A tray icon's key without the number of its picture.
fn place(key: &str) -> &str {
    &key[..key.rfind(':').map_or(0, |i| i + 1)]
}

/// How different two pictures of the same size look, 0 to 255.
fn distance(a: &Pixels, b: &Pixels) -> u32 {
    let sum: u64 = a.px.iter().zip(&b.px).map(|(x, y)| x.abs_diff(*y) as u64).sum();
    (sum / a.px.len().max(1) as u64) as u32
}

fn make(key: &str, from: &From, sizes: &[u32]) -> Vec<(u32, Pixels)> {
    let small;
    let big = match from {
        From::App(h) => {
            small = false;
            img::shell_icon(key).or_else(|| if *h != 0 { window_icon(*h) } else { None })
        }
        From::Tray(p, exe, pid) => {
            // tray pictures are tiny. When the app's own large icon shows the same thing, use that:
            // it's sharp. When they differ (an unread badge, a status), the app's picture wins.
            let own = img::shell_icon(&super::wins::icon_source(exe, *pid));
            let same = own.as_ref().and_then(|o| img::resize(o, p.w, p.h)).is_some_and(|o| distance(&o, p) < 22);
            small = !same;
            if same { own } else { Some((**p).clone()) }
        }
    };
    let Some(big) = big else { return Vec::new() };
    sizes
        .iter()
        .filter_map(|s| {
            // a small tray picture stays as it is: enlarging would blur it
            let s2 = if small { (*s).min(big.w.max(big.h)) } else { *s };
            let k = s2 as f32 / big.w.max(big.h) as f32;
            let d = |v: u32| ((v as f32 * k).round() as u32).max(1);
            Some((*s, img::resize(&big, d(big.w), d(big.h))?))
        })
        .collect()
}

impl Icons {
    /// Make what's missing; the bars repaint when it's there.
    pub fn want(&mut self, list: Vec<(String, From, Vec<u32>)>) {
        let todo: Vec<_> = list
            .into_iter()
            .filter_map(|(k, f, mut s)| {
                s.retain(|s| self.asked.insert((k.clone(), *s)));
                (!s.is_empty()).then_some((k, f, s))
            })
            .collect();
        if todo.is_empty() {
            return;
        }
        crate::app::background(
            move || {
                unsafe {
                    use windows::Win32::System::Com::*;
                    let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                }
                todo.into_iter().flat_map(|(k, f, s)| make(&k, &f, &s).into_iter().map(move |(n, p)| (k.clone(), n, p))).collect::<Vec<_>>()
            },
            |a, made| {
                a.bars.icons.made += 1;
                for (k, n, p) in made {
                    if let Some(i) = Image::from_bgra(&p.px, p.w, p.h) {
                        a.bars.icons.map.insert((k, n), (i, p));
                    }
                }
                a.bars.paint(&a.st);
            },
        );
    }

    /// Forget tray pictures that have been replaced.
    pub fn keep_tray(&mut self, live: &HashSet<String>) {
        let keep = |k: &(String, u32)| !k.0.starts_with("tray:") || live.contains(&k.0);
        self.asked.retain(keep);
        // the last one stays until the new one is made, or the icon would flicker
        let waiting: HashSet<&str> = live.iter().filter(|l| !self.map.keys().any(|k| k.0 == **l)).map(|l| place(l)).collect();
        let old: Vec<_> = self.map.keys().filter(|k| !keep(k) && !waiting.contains(place(&k.0))).cloned().collect();
        for k in old {
            self.map.remove(&k);
        }
    }

    pub fn pixels(&self, key: &str, px: u32) -> Option<&Pixels> {
        self.map.get(&(key.to_string(), px)).map(|m| &m.1)
    }

    /// Draw centred on (x, y), `size` DIPs wide, on whole pixels so it stays sharp.
    /// `px`: which of the made sizes to use. False when there's no picture (yet).
    pub fn draw(&self, c: &Canvas, key: &str, px: u32, x: f32, y: f32, size: f32, scale: f32) -> bool {
        let before = || {
            let same = |k: &(String, u32)| k.1 == px && k.0.starts_with("tray:") && place(&k.0) == place(key);
            self.map.iter().filter(|(k, _)| same(k)).max_by_key(|(k, _)| k.0[place(&k.0).len()..].parse::<u32>().unwrap_or(0)).map(|m| m.1)
        };
        let Some((i, _)) = self.map.get(&(key.to_string(), px)).or_else(before) else { return false };
        let k = (size * scale / px as f32).max(0.01);
        let (w, h) = (i.w as f32 * k / scale, i.h as f32 * k / scale);
        let snap = |v: f32| (v * scale).round() / scale;
        c.image(i, snap(x - w / 2.0), snap(y - h / 2.0), w, h, 0.0, 1.0);
        true
    }
}
