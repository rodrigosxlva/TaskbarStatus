//! Logitech HID++ 2.0 reads through the USB receiver.
//! The G703 only answers feature 0x1001 (battery voltage); its flags byte carries the charging bit.

use hidapi::{HidApi, HidDevice};
use std::time::{Duration, Instant};

const REPORT_LONG: u8 = 0x11;

/// Points subtracted from the voltage table, matched to G HUB (one reference point each):
/// discharging: 3795 mV -> G HUB 37 % (table 45 %), so -8.
/// charging:    4119 mV -> G HUB 47 % (table 94 %), so -47.
const CAL_OFFSET_DISCHARGE: i32 = -8;
const CAL_OFFSET_CHARGE: i32 = -47;

fn call(dev: &HidDevice, idx: u8, feat: u8, func: u8, params: &[u8]) -> Option<[u8; 20]> {
    let mut buf = [0u8; 20];
    buf[0] = REPORT_LONG;
    buf[1] = idx;
    buf[2] = feat;
    buf[3] = (func << 4) | 0x01;
    buf[4..4 + params.len()].copy_from_slice(params);
    dev.write(&buf).ok()?;
    let until = Instant::now() + Duration::from_millis(1000);
    let mut r = [0u8; 20];
    while Instant::now() < until {
        let n = dev.read_timeout(&mut r, 100).ok()?;
        if n >= 4 && r[1] == idx && (r[2] == feat || r[2] == 0xFF) {
            return Some(r);
        }
    }
    None
}

/// Feature index for `feature_id` on device `idx`, if supported.
fn feature_index(dev: &HidDevice, idx: u8, feature_id: u16) -> Option<u8> {
    let r = call(dev, idx, 0x00, 0, &[(feature_id >> 8) as u8, feature_id as u8])?;
    match r[4] {
        0 | 0xFF => None,
        i => Some(i),
    }
}

/// Voltage (mV) to percent, lookup table from the Solaar project (Li-ion).
pub fn voltage_to_percent(mv: u32) -> u32 {
    const TABLE: [(u32, u32); 11] = [
        (4186, 100), (4067, 90), (3989, 80), (3922, 70), (3859, 60),
        (3811, 50), (3775, 40), (3740, 30), (3705, 20), (3669, 10), (3620, 5),
    ];
    if mv >= TABLE[0].0 {
        return 100;
    }
    for w in TABLE.windows(2) {
        let (hi_mv, hi_p) = w[0];
        let (lo_mv, lo_p) = w[1];
        if mv >= lo_mv {
            return lo_p + (mv - lo_mv) * (hi_p - lo_p) / (hi_mv - lo_mv);
        }
    }
    0
}

/// Percent for this G703 from millivolts, calibrated to G HUB.
pub fn calibrated_percent(mv: u32, charging: bool) -> u32 {
    let off = if charging { CAL_OFFSET_CHARGE } else { CAL_OFFSET_DISCHARGE };
    (voltage_to_percent(mv) as i32 + off).clamp(0, 100) as u32
}

fn open_receiver(api: &HidApi) -> Option<HidDevice> {
    let info = api
        .device_list()
        .find(|d| d.vendor_id() == 0x046d && d.usage_page() == 0xff00 && d.usage() == 2)?;
    api.open_path(info.path()).ok()
}

/// (millivolts, charging) from the first slot that answers. The receiver answers on every
/// index with the same device, so the first answer is enough.
pub fn read_voltage() -> Option<(u32, bool)> {
    let api = HidApi::new().ok()?;
    let dev = open_receiver(&api)?;
    for idx in 1u8..=6 {
        if let Some(fi) = feature_index(&dev, idx, 0x1001) {
            if let Some(r) = call(&dev, idx, fi, 0, &[]) {
                let mv = ((r[4] as u32) << 8) | r[5] as u32;
                // Flags byte: bit 7 = charging (0x80 while on the cable).
                return Some((mv, r[6] & 0x80 != 0));
            }
        }
    }
    None
}

/// True while the Logitech receiver (HID++ interface) is plugged in.
pub fn receiver_present() -> bool {
    match HidApi::new() {
        Ok(api) => open_receiver_info(&api),
        Err(_) => false,
    }
}

fn open_receiver_info(api: &HidApi) -> bool {
    api.device_list()
        .any(|d| d.vendor_id() == 0x046d && d.usage_page() == 0xff00 && d.usage() == 2)
}

#[cfg(test)]
mod tests {
    use super::{calibrated_percent, voltage_to_percent};

    #[test]
    fn voltage_table_bounds() {
        assert_eq!(voltage_to_percent(4300), 100);
        assert_eq!(voltage_to_percent(4186), 100);
        assert_eq!(voltage_to_percent(3620), 5);
        assert_eq!(voltage_to_percent(3000), 0);
    }

    #[test]
    fn voltage_table_interpolates() {
        let p = voltage_to_percent(3722);
        assert!((24..=26).contains(&p), "got {}", p);
    }

    #[test]
    fn calibration_clamps() {
        assert_eq!(calibrated_percent(3000, false), 0);
        assert_eq!(calibrated_percent(4300, true), 53);
    }
}
