//! Volume of the Spotify audio session only (not the system volume).

use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{mpsc, Mutex, OnceLock};
use std::time::Duration;

use windows::core::{Interface, GUID, HRESULT, PCWSTR};
use windows::Win32::Media::Audio::{
    eCommunications, eConsole, eMultimedia, eRender, ERole, IAudioSessionControl2,
    IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator,
    DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED, STGM_READ,
};
use windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_SHIFT};

use crate::sys;

/// Spotify app volume 0..100 (-1 = no Spotify audio session) and mute state.
pub static VOLUME: AtomicI32 = AtomicI32::new(-1);
pub static MUTED: AtomicBool = AtomicBool::new(false);
/// Current default audio output device info for the switch button.
pub static OUTPUT_IS_HEADPHONE: AtomicBool = AtomicBool::new(false);
pub static OUTPUT_NAME: Mutex<String> = Mutex::new(String::new());
pub static OUTPUT_LABEL: Mutex<String> = Mutex::new(String::new());
/// Volume chosen while Spotify has no audio session yet; applied when the session appears.
static PENDING: AtomicI32 = AtomicI32::new(-1);
/// Leftover wheel movement (a notch is 120; smooth wheels send smaller amounts).
static WHEEL_ACC: AtomicI32 = AtomicI32::new(0);

pub enum VolCmd {
    Delta(i32),
    ToggleMute,
    SwitchOutput,
}

static VOL_TX: OnceLock<Mutex<mpsc::Sender<VolCmd>>> = OnceLock::new();

pub fn send(c: VolCmd) {
    if let Some(tx) = VOL_TX.get() {
        let _ = tx.lock().unwrap().send(c);
    }
}

/// Volume change in percent for a wheel movement: 1 % per notch, 10 % while Shift is held.
/// Returns 0 until a full notch has accumulated.
pub fn wheel_step(delta: i32) -> i32 {
    let acc = WHEEL_ACC.load(Ordering::Relaxed) + delta;
    let notches = acc / 120;
    WHEEL_ACC.store(acc - notches * 120, Ordering::Relaxed);
    let shift = unsafe { GetAsyncKeyState(VK_SHIFT.0 as i32) } as u16 & 0x8000 != 0;
    notches * if shift { 10 } else { 1 }
}

/// Starts the worker thread (once).
pub fn start(wake: fn()) {
    let (tx, rx) = mpsc::channel::<VolCmd>();
    let _ = VOL_TX.set(Mutex::new(tx));
    std::thread::spawn(move || worker(rx, wake));
}

/// True when the process with this id is Spotify.exe.
fn is_spotify_pid(pid: u32) -> bool {
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut len)
            .is_ok();
        let _ = CloseHandle(h);
        ok && String::from_utf16_lossy(&buf[..len as usize]).to_lowercase().ends_with(sys::SPOTIFY_EXE)
    }
}

const CLSID_POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
const PKEY_DEVICE_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
    pid: 14,
};

#[windows::core::interface("f8679f50-850a-41cf-9c72-430f290290c8")]
unsafe trait IPolicyConfig: windows::core::IUnknown {
    fn get_mix_format(&self) -> HRESULT;
    fn get_device_format(&self) -> HRESULT;
    fn reset_device_format(&self) -> HRESULT;
    fn set_device_format(&self) -> HRESULT;
    fn get_processing_period(&self) -> HRESULT;
    fn set_processing_period(&self) -> HRESULT;
    fn get_share_mode(&self) -> HRESULT;
    fn set_share_mode(&self) -> HRESULT;
    fn get_property_value(&self) -> HRESULT;
    fn set_property_value(&self) -> HRESULT;
    fn set_default_endpoint(&self, device_id: PCWSTR, role: ERole) -> HRESULT;
    fn set_endpoint_visibility(&self) -> HRESULT;
}

unsafe fn device_id_string(dev: &IMMDevice) -> Option<String> {
    let raw = dev.GetId().ok()?;
    let s = raw.to_string().ok();
    CoTaskMemFree(Some(raw.0 as *const _));
    s
}

unsafe fn device_friendly_name(dev: &IMMDevice) -> String {
    let Ok(store) = dev.OpenPropertyStore(STGM_READ) else {
        return String::new();
    };
    let Ok(prop) = store.GetValue(&PKEY_DEVICE_FRIENDLY_NAME) else {
        return String::new();
    };
    prop.to_string()
}

fn classify_output(name: &str) -> (bool, &'static str) {
    let n = name.to_lowercase();
    let is_hp = n.contains("head")
        || n.contains("fone")
        || n.contains("ear")
        || n.contains("buds")
        || n.contains("airpods")
        || n.contains("arctis")
        || n.contains("cloud")
        || n.contains("g733")
        || n.contains("g435")
        || n.contains("g535");
    (is_hp, if is_hp { "Fone" } else { "Caixa" })
}

unsafe fn refresh_default_output(enumerator: &IMMDeviceEnumerator) -> bool {
    let Ok(dev) = enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia) else {
        return false;
    };
    let name = device_friendly_name(&dev);
    if name.is_empty() {
        return false;
    }
    let (is_hp, label) = classify_output(&name);
    let mut changed = OUTPUT_IS_HEADPHONE.swap(is_hp, Ordering::Relaxed) != is_hp;
    {
        let mut cur_name = OUTPUT_NAME.lock().unwrap();
        if *cur_name != name {
            *cur_name = name;
            changed = true;
        }
    }
    {
        let mut cur_label = OUTPUT_LABEL.lock().unwrap();
        if *cur_label != label {
            *cur_label = label.to_string();
            changed = true;
        }
    }
    changed
}

unsafe fn switch_default_output(enumerator: &IMMDeviceEnumerator) {
    let Ok(collection) = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else {
        return;
    };
    let Ok(count) = collection.GetCount() else {
        return;
    };
    if count < 2 {
        return;
    }
    let cur_id = enumerator
        .GetDefaultAudioEndpoint(eRender, eMultimedia)
        .ok()
        .and_then(|d| device_id_string(&d))
        .unwrap_or_default();

    let mut ids = Vec::with_capacity(count as usize);
    for i in 0..count {
        if let Ok(dev) = collection.Item(i) {
            if let Some(id) = device_id_string(&dev) {
                ids.push(id);
            }
        }
    }
    if ids.len() < 2 {
        return;
    }
    let cur_idx = ids.iter().position(|id| id == &cur_id).unwrap_or(0);
    let next_id = &ids[(cur_idx + 1) % ids.len()];
    let wide: Vec<u16> = next_id.encode_utf16().chain(std::iter::once(0)).collect();

    if let Ok(policy) = CoCreateInstance::<_, IPolicyConfig>(&CLSID_POLICY_CONFIG, None, CLSCTX_ALL) {
        let pcw = PCWSTR(wide.as_ptr());
        let _ = policy.set_default_endpoint(pcw, eConsole);
        let _ = policy.set_default_endpoint(pcw, eMultimedia);
        let _ = policy.set_default_endpoint(pcw, eCommunications);
    }
}

fn worker(rx: mpsc::Receiver<VolCmd>, wake: fn()) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let Ok(enumerator) =
            CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
        else {
            return;
        };
        if refresh_default_output(&enumerator) {
            wake();
        }
        loop {
            // Apply a pending command right away, otherwise poll every 300 ms.
            let cmd = rx.recv_timeout(Duration::from_millis(300)).ok();
            if matches!(cmd, Some(VolCmd::SwitchOutput)) {
                switch_default_output(&enumerator);
            }
            if refresh_default_output(&enumerator) {
                wake();
            }
            let read = (|| -> Option<(i32, bool)> {
                let dev = enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia).ok()?;
                let mgr: IAudioSessionManager2 = dev.Activate(CLSCTX_ALL, None).ok()?;
                let sessions = mgr.GetSessionEnumerator().ok()?;
                let count = sessions.GetCount().ok()?;
                for i in 0..count {
                    let Ok(ctl) = sessions.GetSession(i) else { continue };
                    let Ok(ctl2) = ctl.cast::<IAudioSessionControl2>() else { continue };
                    let Ok(pid) = ctl2.GetProcessId() else { continue };
                    if !is_spotify_pid(pid) {
                        continue;
                    }
                    let Ok(vol) = ctl.cast::<ISimpleAudioVolume>() else { continue };
                    let pending = PENDING.swap(-1, Ordering::Relaxed);
                    if pending >= 0 {
                        vol.SetMasterVolume(pending as f32 / 100.0, std::ptr::null()).ok()?;
                    }
                    match cmd {
                        Some(VolCmd::Delta(d)) => {
                            let cur = (vol.GetMasterVolume().ok()? * 100.0).round() as i32;
                            let new = (cur + d).clamp(0, 100);
                            vol.SetMasterVolume(new as f32 / 100.0, std::ptr::null()).ok()?;
                            if d > 0 {
                                vol.SetMute(false, std::ptr::null()).ok()?;
                            }
                        }
                        Some(VolCmd::ToggleMute) => {
                            let m = vol.GetMute().ok()?.as_bool();
                            vol.SetMute(!m, std::ptr::null()).ok()?;
                        }
                        Some(VolCmd::SwitchOutput) | None => {}
                    }
                    let level = vol.GetMasterVolume().ok()?;
                    let muted = vol.GetMute().ok()?.as_bool();
                    return Some(((level * 100.0).round() as i32, muted));
                }
                None
            })();
            match read {
                Some((v, m)) => {
                    let changed = VOLUME.swap(v, Ordering::Relaxed) != v
                        || MUTED.swap(m, Ordering::Relaxed) != m;
                    if changed {
                        wake();
                    }
                }
                None => {
                    // No audio session (Spotify open but not playing): keep the value and apply it
                    // once the session appears.
                    if let Some(VolCmd::Delta(d)) = cmd {
                        let cur = VOLUME.load(Ordering::Relaxed);
                        let base = if cur < 0 { 100 } else { cur };
                        let new = (base + d).clamp(0, 100);
                        VOLUME.store(new, Ordering::Relaxed);
                        PENDING.store(new, Ordering::Relaxed);
                        wake();
                    }
                }
            }
        }
    }
}
