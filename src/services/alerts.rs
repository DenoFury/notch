//! Price alerts and watched websites: checked every five minutes, only while there are any.
use super::{net, widgets};
use crate::app::{background, App, State};
use crate::island::popup::{Act, Popup, GREEN, RED};
use crate::ui::icons;
use std::collections::{HashMap, HashSet};
use windows::Win32::UI::WindowsAndMessaging::*;

pub const T_ALERTS: usize = 17;

#[derive(Default)]
pub struct Alerts {
    fired: HashSet<String>,
    /// Address -> (answers, ms)
    pub sites: HashMap<String, (bool, f64)>,
}

/// "BTC-USD>70000" as (symbol, above, value).
pub fn rule(s: &str) -> Option<(String, bool, f64)> {
    let i = s.find(['>', '<'])?;
    let (sym, v) = (s[..i].trim(), s[i + 1..].trim().replace(',', ""));
    (!sym.is_empty()).then_some((sym.to_string(), s.as_bytes()[i] == b'>', v.parse().ok()?))
}

fn alerts(st: &State) -> Vec<String> {
    widgets::strings(st, "price_alerts", 20)
}

fn host(url: &str) -> String {
    url.split_once("://").map(|p| p.1).unwrap_or(url).split('/').next().unwrap_or(url).to_string()
}

impl App {
    /// Start or stop checking, after a start or a change of settings.
    pub fn watch_alerts(&mut self) {
        let rules = alerts(&self.st);
        self.st.alerts.fired.retain(|r| rules.contains(r));
        let sites = widgets::strings(&self.st, "uptime_urls", 3);
        self.st.alerts.sites.retain(|s, _| sites.contains(s));
        unsafe {
            if rules.is_empty() && sites.is_empty() {
                let _ = KillTimer(Some(self.msg), T_ALERTS);
            } else {
                SetTimer(Some(self.msg), T_ALERTS, 5000, None);
            }
        }
    }

    pub fn check_alerts(&mut self) {
        unsafe {
            SetTimer(Some(self.msg), T_ALERTS, 300_000, None);
        }
        let rules: Vec<String> = alerts(&self.st).into_iter().filter(|r| !self.st.alerts.fired.contains(r)).collect();
        if !rules.is_empty() {
            background(
                move || {
                    let mut seen: HashMap<String, Option<widgets::Quote>> = HashMap::new();
                    rules
                        .into_iter()
                        .filter_map(|r| {
                            let (sym, above, v) = rule(&r)?;
                            let p = seen.entry(sym.clone()).or_insert_with(|| widgets::quote(&sym)).as_ref()?.price;
                            (if above { p > v } else { p < v }).then_some((r, sym, p, above, v))
                        })
                        .collect::<Vec<_>>()
                },
                |a, hit| {
                    for (r, sym, p, above, v) in hit {
                        // removed or answered meanwhile?
                        if !alerts(&a.st).contains(&r) || !a.st.alerts.fired.insert(r) {
                            continue;
                        }
                        let mut m = Popup::new(icons::BELL, "Price alert", format!("{sym} {}", widgets::number(p, 2)), 10.0);
                        m.body = format!("{} {}", if above { "Above" } else { "Below" }, widgets::number(v, 2));
                        a.popup(m);
                        a.chime();
                    }
                },
            );
        }
        for url in widgets::strings(&self.st, "uptime_urls", 3) {
            let u = url.clone();
            background(
                move || {
                    let r = net::probe(&u);
                    if r.0 {
                        return r;
                    }
                    // one lost connection isn't an outage
                    std::thread::sleep(std::time::Duration::from_secs(8));
                    net::probe(&u)
                },
                move |a, now| {
                    if !widgets::strings(&a.st, "uptime_urls", 3).contains(&url) {
                        return;
                    }
                    let was = a.st.alerts.sites.insert(url.clone(), now);
                    a.st.widgets.rev += 1;
                    a.island.paint(&a.st);
                    if was.is_some_and(|w| w.0 != now.0) {
                        let mut p = Popup::new(icons::GLOBE, if now.0 { "Website back up" } else { "Website down" }, host(&url), 6.0);
                        p.tint = Some(if now.0 { GREEN } else { RED });
                        p.click = Act::Open(url);
                        a.popup(p);
                    }
                },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rules() {
        assert_eq!(rule("BTC-USD>70000"), Some(("BTC-USD".into(), true, 70000.0)));
        assert_eq!(rule(" AAPL < 180.5"), Some(("AAPL".into(), false, 180.5)));
        assert!(rule(">5").is_none() && rule("AAPL").is_none() && rule("AAPL>x").is_none());
        assert_eq!(host("https://example.com/a"), "example.com");
    }
}
