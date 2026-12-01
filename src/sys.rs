//! Small helpers shared by the modules: time, icons, theme, registry startup entry, log.

use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;
pub const SPOTIFY_EXE: &str = "spotify.exe";

// Segoe Fluent Icons / MDL2 glyphs
pub const ICON_PREV: &str = "\u{E892}";
pub const ICON_PLAY: &str = "\u{E768}";
pub const ICON_PAUSE: &str = "\u{E769}";
pub const ICON_NEXT: &str = "\u{E893}";
pub const ICON_MOUSE: &str = "\u{E962}";
pub const ICON_HEADPHONE: &str = "\u{E7F6}";
pub const ICON_BATTERY: &str = "\u{E83F}";
pub const ICON_VOLUME: &str = "\u{E767}";
pub const ICON_MUTE: &str = "\u{E74F}";

const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_NAME: &str = "TaskbarStatus";

pub fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}


pub fn icon_for(name: &str) -> &'static str {
    let n = name.to_lowercase();
    if n.contains("mouse") || n.contains("logi") {
        ICON_MOUSE
    } else if n.contains("head") || n.contains("fone") || n.contains("buds") || n.contains("audio") {
        ICON_HEADPHONE
    } else {
        ICON_BATTERY
    }
}

/// True when Windows uses the light theme (text is drawn dark).
pub fn is_light() -> bool {
    static LIGHT: OnceLock<bool> = OnceLock::new();
    *LIGHT.get_or_init(|| {
        Command::new("reg")
            .args([
                "query",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
                "/v",
                "SystemUsesLightTheme",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).contains("0x1"))
            .unwrap_or(false)
    })
}

pub fn autostart_enabled() -> bool {
    Command::new("reg")
        .args(["query", RUN_KEY, "/v", RUN_NAME])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

pub fn set_autostart(on: bool) {
    let args: Vec<String> = if on {
        let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
        vec![
            "add".into(), RUN_KEY.into(), "/v".into(), RUN_NAME.into(), "/t".into(), "REG_SZ".into(),
            "/d".into(), format!("\"{}\"", exe), "/f".into(),
        ]
    } else {
        vec!["delete".into(), RUN_KEY.into(), "/v".into(), RUN_NAME.into(), "/f".into()]
    };
    let _ = Command::new("reg").args(&args).creation_flags(CREATE_NO_WINDOW).status();
}

