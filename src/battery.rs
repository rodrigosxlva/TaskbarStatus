//! Battery readings for the device cells: G HUB value when fresh, HID++ voltage otherwise,
//! plus Windows PnP batteries (keyboard, headset). Keeps a history for the autonomy estimate.

use std::collections::HashMap;
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use crate::{ghub, hidpp, sys};

/// Device battery at or below this percent is drawn red (unless charging).
pub const LOW_PCT: u32 = 15;
/// Readings older than this are drawn dimmed.
const STALE_AFTER: Duration = Duration::from_secs(600);
/// History kept for the autonomy estimate.
const HISTORY_WINDOW_SECS: u64 = 72 * 3600;
/// Name of the HID++ device (shown in the tooltip, matched for the icon).
const MOUSE_NAME: &str = "Logitech G703";

#[derive(Clone, PartialEq)]
pub struct Dev {
    pub icon: &'static str,
    pub pct: u32,
    pub charging: bool,
    pub stale: bool,
    pub tip: String,
}

/// Device cells, in display order.
pub static DEVICES: Mutex<Vec<Dev>> = Mutex::new(Vec::new());
/// A click on a device cell asks the worker to read again now.
pub static REFRESH: AtomicBool = AtomicBool::new(false);

fn history_path() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("taskbar-status").join("bateria.csv")
}

/// Readings per device from the history file, last HISTORY_WINDOW_SECS only.
fn load_history() -> HashMap<String, Vec<(u64, u32)>> {
    let mut map: HashMap<String, Vec<(u64, u32)>> = HashMap::new();
    let now = sys::now_secs();
    if let Ok(text) = std::fs::read_to_string(history_path()) {
        for line in text.lines() {
            let mut parts = line.splitn(3, ',');
            let (Some(t), Some(name), Some(p)) = (parts.next(), parts.next(), parts.next()) else { continue };
            let (Ok(t), Ok(p)) = (t.parse::<u64>(), p.parse::<u32>()) else { continue };
            if now.saturating_sub(t) <= HISTORY_WINDOW_SECS {
                map.entry(name.to_string()).or_default().push((t, p));
            }
        }
    }
    map
}

/// True when the percent went up since the last stored reading of this device.
fn rising(hist: &HashMap<String, Vec<(u64, u32)>>, name: &str, pct: u32) -> bool {
    hist.get(name).and_then(|v| v.last()).map_or(false, |&(_, last)| pct > last)
}

/// Stores a reading when the percent changed, in memory and in the history file.
fn record(hist: &mut HashMap<String, Vec<(u64, u32)>>, name: &str, t: u64, pct: u32) {
    let v = hist.entry(name.to_string()).or_default();
    if v.last().map_or(true, |&(_, p)| p != pct) {
        v.push((t, pct));
        v.retain(|&(ts, _)| t.saturating_sub(ts) <= HISTORY_WINDOW_SECS);
        let path = history_path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(f, "{},{},{}", t, name, pct);
        }
    }
}

/// Hours until empty from (unix secs, percent) readings, using only the readings since the
/// last charge (a rise of more than 2 %). None when not discharging or too little data.
pub fn hours_left(points: &[(u64, u32)]) -> Option<f64> {
    let mut seg: Vec<(u64, u32)> = Vec::new();
    for &(t, p) in points {
        let last = seg.last().map(|&(_, l)| l);
        if let Some(l) = last {
            if p > l + 2 {
                seg.clear();
            }
        }
        seg.push((t, p));
    }
    let (t0, _) = *seg.first()?;
    let (t1, p1) = *seg.last()?;
    if t1 - t0 < 6 * 3600 {
        return None;
    }
    let n = seg.len() as f64;
    let xs: Vec<f64> = seg.iter().map(|&(t, _)| (t - t0) as f64 / 3600.0).collect();
    let ys: Vec<f64> = seg.iter().map(|&(_, p)| p as f64).collect();
    let mx = xs.iter().sum::<f64>() / n;
    let my = ys.iter().sum::<f64>() / n;
    let cov: f64 = xs.iter().zip(&ys).map(|(x, y)| (x - mx) * (y - my)).sum();
    let var: f64 = xs.iter().map(|x| (x - mx).powi(2)).sum();
    if var == 0.0 {
        return None;
    }
    let slope = cov / var; // percent per hour
    if slope >= -0.01 {
        return None;
    }
    Some(p1 as f64 / -slope)
}

pub fn fmt_left(hours: f64) -> String {
    if hours >= 48.0 {
        format!("~{} dias", (hours / 24.0).round())
    } else {
        format!("~{} h", hours.round())
    }
}

fn age_text(secs: u64) -> String {
    if secs < 90 {
        "agora".into()
    } else {
        format!("há {} min", secs / 60)
    }
}

/// Windows battery property of present devices: (name, percent), one per icon and percent.
fn read_pnp() -> Vec<(String, u32)> {
    const PS: &str = "Get-PnpDevice -PresentOnly | ForEach-Object { $n = $_.FriendlyName; $p = Get-PnpDeviceProperty -InstanceId $_.InstanceId -KeyName '{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2' -ErrorAction SilentlyContinue; if ($p -and $p.Data -ne $null) { \"$n|$($p.Data)\" } }";
    let mut result: Vec<(String, u32)> = Vec::new();
    let out = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", PS])
        .creation_flags(sys::CREATE_NO_WINDOW)
        .output();
    if let Ok(out) = out {
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            if let Some((name, pct)) = line.rsplit_once('|') {
                if let Ok(p) = pct.trim().parse::<u32>() {
                    let name = name.trim().to_string();
                    let icon = sys::icon_for(&name);
                    if !result.iter().any(|(n, q)| sys::icon_for(n) == icon && *q == p) {
                        result.push((name, p));
                    }
                }
            }
        }
    }
    result
}

/// Background worker: reads every ~15 s (or sooner on a click) and publishes DEVICES.
pub fn worker(wake: fn()) {
    let mut hist = load_history();
    // Last mouse reading: (percent, charging, when it was read).
    let mut mouse: Option<(u32, bool, Instant)> = None;
    loop {
        let voltage = hidpp::read_voltage();
        let ghub_pct = ghub::fresh_percent();
        match (voltage, ghub_pct) {
            (Some((mv, chg)), g) => {
                // G HUB number when it is fresh, otherwise the calibrated voltage.
                let pct = g.unwrap_or_else(|| hidpp::calibrated_percent(mv, chg));
                mouse = Some((pct, chg, Instant::now()));
            }
            (None, Some(g)) => {
                let chg = mouse.map_or(false, |m| m.1);
                mouse = Some((g, chg, Instant::now()));
            }
            (None, None) => {
                if !hidpp::receiver_present() {
                    mouse = None;
                }
            }
        }

        let mut devs: Vec<Dev> = Vec::new();
        if let Some((pct, chg, t)) = mouse {
            record(&mut hist, MOUSE_NAME, sys::now_secs(), pct);
            let mut parts = vec![MOUSE_NAME.to_string(), format!("{}%", pct)];
            if chg {
                parts.push("carregando".into());
            } else if let Some(h) = hist.get(MOUSE_NAME).and_then(|p| hours_left(p)) {
                parts.push(format!("autonomia {}", fmt_left(h)));
            }
            parts.push(age_text(t.elapsed().as_secs()));
            devs.push(Dev {
                icon: sys::icon_for(MOUSE_NAME),
                pct,
                charging: chg,
                stale: t.elapsed() > STALE_AFTER,
                tip: parts.join(" · "),
            });
        }
        *DEVICES.lock().unwrap() = devs.clone();
        wake();

        for (name, pct) in read_pnp() {
            let icon = sys::icon_for(&name);
            if devs.iter().any(|d| d.icon == icon && d.pct == pct) {
                continue;
            }
            // Windows gives no charging flag: a rising percent means it is charging.
            let charging = rising(&hist, &name, pct);
            record(&mut hist, &name, sys::now_secs(), pct);
            devs.push(Dev {
                icon,
                pct,
                charging,
                stale: false,
                tip: if charging {
                    format!("{} · {}% · carregando", name, pct)
                } else {
                    format!("{} · {}%", name, pct)
                },
            });
        }
        *DEVICES.lock().unwrap() = devs;
        wake();

        // Sleep 15 s, but wake early when the user clicks a device cell.
        for _ in 0..15 {
            if REFRESH.swap(false, Ordering::Relaxed) {
                break;
            }
            thread::sleep(Duration::from_secs(1));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{fmt_left, hours_left};

    #[test]
    fn linear_discharge() {
        let h = 3600u64;
        let pts = [(0, 100), (10 * h, 90), (20 * h, 80), (30 * h, 70)];
        let left = hours_left(&pts).expect("should estimate");
        assert!((left - 70.0).abs() < 0.5, "got {}", left);
    }

    #[test]
    fn ignores_readings_before_charge() {
        let h = 3600u64;
        let pts = [(0, 50), (10 * h, 40), (20 * h, 30), (21 * h, 100), (30 * h, 95), (40 * h, 90)];
        let left = hours_left(&pts).expect("should estimate");
        assert!((left - 171.0).abs() < 1.0, "got {}", left);
    }

    #[test]
    fn needs_data() {
        let h = 3600u64;
        assert!(hours_left(&[]).is_none());
        assert!(hours_left(&[(0, 50), (2 * h, 49)]).is_none());
        assert!(hours_left(&[(0, 50), (10 * h, 50), (20 * h, 50)]).is_none());
    }

    #[test]
    fn units() {
        assert_eq!(fmt_left(5.4), "~5 h");
        assert_eq!(fmt_left(72.0), "~3 dias");
    }
}
