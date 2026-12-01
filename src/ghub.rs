//! Reads the mouse battery percentage that G HUB shows, from its local settings log (read-only).
//! G HUB writes "battery/<device>/percentage" entries with a UTC time into settings.db-wal.

use std::fs::OpenOptions;
use std::os::windows::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

/// FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE: G HUB keeps the file open.
const SHARE_ALL: u32 = 0x1 | 0x2 | 0x4;
/// Device key used by G HUB for the G703 (battery/g703hero/percentage).
const DEVICE_KEY: &str = "g703";
/// G HUB values older than this are not mirrored.
const MAX_AGE_SECS: i64 = 30 * 60;

fn wal_path() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|b| PathBuf::from(b).join("LGHUB").join("settings.db-wal"))
}

/// Unix seconds from "YYYY-MM-DDTHH:MM:SSZ".
pub fn parse_iso(s: &str) -> Option<i64> {
    let y: i64 = s.get(0..4)?.parse().ok()?;
    let mo: i64 = s.get(5..7)?.parse().ok()?;
    let d: i64 = s.get(8..10)?.parse().ok()?;
    let h: i64 = s.get(11..13)?.parse().ok()?;
    let mi: i64 = s.get(14..16)?.parse().ok()?;
    let se: i64 = s.get(17..19)?.parse().ok()?;
    // Days since 1970-01-01 (proleptic Gregorian, H. Hinnant's algorithm).
    let y2 = if mo <= 2 { y - 1 } else { y };
    let era = if y2 >= 0 { y2 } else { y2 - 399 } / 400;
    let yoe = y2 - era * 400;
    let mp = (mo + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + h * 3600 + mi * 60 + se)
}

/// Newest G HUB percentage for the device in `text`, with its unix time.
pub fn parse_latest(text: &str) -> Option<(u32, i64)> {
    let mut best: Option<(u32, i64)> = None;
    for (i, _) in text.match_indices("\"percentage\": ") {
        // The key of this entry is the last "battery/..." key before it, close by.
        let Some(k) = text[..i].rfind("\"battery/") else { continue };
        if i - k > 80 {
            continue;
        }
        let key = &text[k..i];
        if !key.contains(DEVICE_KEY) || key.contains("warning") {
            continue;
        }
        let digits: String = text[i + 14..].chars().take_while(|c| c.is_ascii_digit()).collect();
        let Ok(pct) = digits.parse::<u32>() else { continue };
        let after = &text[i..(i + 200).min(text.len())];
        let Some(j) = after.find("\"time\": \"") else { continue };
        let iso: String = after[j + 9..].chars().take_while(|c| *c != '"').collect();
        let Some(ts) = parse_iso(&iso) else { continue };
        if best.map_or(true, |(_, bt)| ts > bt) {
            best = Some((pct, ts));
        }
    }
    best
}

/// Maximum bytes to read from the tail of settings.db-wal (avoids loading huge WAL files).
const WAL_TAIL_BYTES: u64 = 128 * 1024;

/// G HUB's current percentage for the mouse, if G HUB wrote one in the last 30 minutes.
pub fn fresh_percent() -> Option<u32> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = OpenOptions::new()
        .read(true)
        .share_mode(SHARE_ALL)
        .open(wal_path()?)
        .ok()?;
    let len = file.metadata().ok()?.len();
    if len > WAL_TAIL_BYTES {
        file.seek(SeekFrom::End(-(WAL_TAIL_BYTES as i64))).ok()?;
    }
    let mut bytes = Vec::with_capacity(len.min(WAL_TAIL_BYTES) as usize);
    file.read_to_end(&mut bytes).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let (pct, ts) = parse_latest(&text)?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs() as i64;
    (now - ts < MAX_AGE_SECS).then_some(pct)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_to_unix() {
        assert_eq!(parse_iso("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_iso("1970-01-02T00:00:00Z"), Some(86_400));
        assert_eq!(parse_iso("2000-03-01T00:00:00Z"), Some(951_868_800));
        assert_eq!(parse_iso("bad"), None);
    }

    #[test]
    fn picks_newest_g703_percentage() {
        let text = r#"
            "battery/g703hero/percentage": {
              "millivolts": 3760, "percentage": 34, "time": "2026-11-22T02:59:49Z" },
            "battery/g703hero/warning": { "deviceId": "x", "percentage": 99, "time": "1795310739" },
            "battery/g703hero/percentage": {
              "millivolts": 4119, "percentage": 52, "time": "2026-11-22T04:15:23Z" },
            "battery/other/percentage": { "percentage": 80, "time": "2026-11-22T05:00:00Z" }
        "#;
        assert_eq!(parse_latest(text), Some((52, parse_iso("2026-11-22T04:15:23Z").unwrap())));
    }
}
