//! Now-playing block: Spotify first, otherwise any app. Uses the Windows media session API.

use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use windows::Graphics::Imaging::{
    BitmapAlphaMode, BitmapDecoder, BitmapPixelFormat, BitmapTransform, ColorManagementMode,
    ExifOrientationMode,
};
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession, GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionMediaProperties,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};

use crate::sys;

/// Album art decode size (pixels, BGRA).
pub const ART_PX: i32 = 64;
/// A paused Spotify block is hidden after this long.
const AUTO_HIDE_PAUSED: Duration = Duration::from_secs(300);

#[derive(Clone, PartialEq)]
pub struct Media {
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub art: Option<Vec<u8>>,
    pub spotify: bool,
}

/// Latest media state (written by the media thread).
pub static STATE: Mutex<Option<Media>> = Mutex::new(None);

type Session = GlobalSystemMediaTransportControlsSession;

fn is_playing(s: &Session) -> bool {
    s.GetPlaybackInfo()
        .ok()
        .and_then(|i| i.PlaybackStatus().ok())
        .map(|st| st == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
        .unwrap_or(false)
}

/// Spotify session if there is one, otherwise a playing app, otherwise any app.
/// The bool is true for Spotify.
fn media_session(mgr: &GlobalSystemMediaTransportControlsSessionManager) -> Option<(Session, bool)> {
    let sessions = mgr.GetSessions().ok()?;
    let count = sessions.Size().ok()?;
    let all: Vec<Session> = (0..count).filter_map(|i| sessions.GetAt(i).ok()).collect();
    for s in &all {
        let app = s.SourceAppUserModelId().map(|h| h.to_string().to_lowercase()).unwrap_or_default();
        if app.contains("spotify") {
            return Some((s.clone(), true));
        }
    }
    let pick = all.iter().find(|s| is_playing(s)).or(all.first())?.clone();
    Some((pick, false))
}

fn fetch_art(props: &GlobalSystemMediaTransportControlsSessionMediaProperties) -> Option<Vec<u8>> {
    let thumb = props.Thumbnail().ok()?;
    let stream = thumb.OpenReadAsync().ok()?.get().ok()?;
    let decoder = BitmapDecoder::CreateAsync(&stream).ok()?.get().ok()?;
    let transform = BitmapTransform::new().ok()?;
    transform.SetScaledWidth(ART_PX as u32).ok()?;
    transform.SetScaledHeight(ART_PX as u32).ok()?;
    let data = decoder
        .GetPixelDataTransformedAsync(
            BitmapPixelFormat::Bgra8,
            BitmapAlphaMode::Straight,
            &transform,
            ExifOrientationMode::IgnoreExifOrientation,
            ColorManagementMode::DoNotColorManage,
        )
        .ok()?
        .get()
        .ok()?;
    Some(data.DetachPixelData().ok()?.to_vec())
}

fn read_media(
    mgr: &GlobalSystemMediaTransportControlsSessionManager,
    art_cache: &mut (String, Option<Vec<u8>>),
) -> Option<Media> {
    let (session, spotify) = media_session(mgr)?;
    let props = session.TryGetMediaPropertiesAsync().ok()?.get().ok()?;
    let title: String = props.Title().ok()?.to_string().chars().take(60).collect();
    let artist: String = props.Artist().ok()?.to_string().chars().take(60).collect();
    let playing = is_playing(&session);
    let key = format!("{}|{}", title, artist);
    if art_cache.0 != key || art_cache.1.is_none() {
        art_cache.1 = fetch_art(&props);
        art_cache.0 = key;
    }
    Some(Media { title, artist, playing, art: art_cache.1.clone(), spotify })
}

/// Background worker: publishes STATE every 400 ms and calls `wake` on changes.
pub fn worker(wake: fn()) {
    let mut cache: (String, Option<Vec<u8>>) = (String::new(), None);
    let mut last_seen = Instant::now();
    let mut paused_since: Option<Instant> = None;
    let mut mgr: Option<GlobalSystemMediaTransportControlsSessionManager> = None;
    loop {
        if mgr.is_none() {
            mgr = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
                .ok()
                .and_then(|op| op.get().ok());
        }
        let mut new = mgr.as_ref().and_then(|m| read_media(m, &mut cache));
        if let Some(m) = &new {
            last_seen = Instant::now();
            if m.playing {
                paused_since = None;
            } else if paused_since.is_none() {
                paused_since = Some(Instant::now());
            }
        } else if spotify_running() && last_seen.elapsed() < Duration::from_secs(6) {
            // A failed read while Spotify runs must not make the widget flicker: keep the last state.
            new = STATE.lock().unwrap().clone();
        }
        // Spotify paused for a long time: hide its block; it returns when playback resumes.
        let hide = matches!(&new, Some(m) if m.spotify)
            && paused_since.map_or(false, |s| s.elapsed() > AUTO_HIDE_PAUSED);
        if hide {
            new = None;
        }
        let changed = {
            let mut s = STATE.lock().unwrap();
            if *s != new {
                *s = new;
                true
            } else {
                false
            }
        };
        if changed {
            wake();
        }
        thread::sleep(Duration::from_millis(400));
    }
}

/// True while a Spotify.exe process exists.
fn spotify_running() -> bool {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    };
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return false;
        };
        let mut entry = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut found = false;
        if Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                let len = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
                if String::from_utf16_lossy(&entry.szExeFile[..len]).to_lowercase() == sys::SPOTIFY_EXE {
                    found = true;
                    break;
                }
                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
        found
    }
}

/// Play/pause/prev/next on the current session (button index 0..2).
pub fn control(button: i32) {
    thread::spawn(move || {
        let Some(mgr) = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
            .ok()
            .and_then(|op| op.get().ok())
        else {
            return;
        };
        if let Some((session, _)) = media_session(&mgr) {
            let _ = match button {
                0 => session.TrySkipPreviousAsync().and_then(|op| op.get()).map(|_| ()),
                1 => session.TryTogglePlayPauseAsync().and_then(|op| op.get()).map(|_| ()),
                _ => session.TrySkipNextAsync().and_then(|op| op.get()).map(|_| ()),
            };
        }
    });
}
