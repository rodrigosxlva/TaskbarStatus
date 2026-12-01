#![windows_subsystem = "windows"]

mod battery;
mod ghub;
mod hidpp;
mod media;
mod sys;
mod volume;

use std::cell::RefCell;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, Ordering};
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::GdiPlus as gp;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateMutexW};
use windows::Win32::UI::HiDpi::{GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::WindowsAndMessaging::*;

use battery::Dev;
use media::Media;
use sys::{ICON_HEADPHONE, ICON_MUTE, ICON_NEXT, ICON_PAUSE, ICON_PLAY, ICON_PREV, ICON_VOLUME};

/// Host the widget as a child of the taskbar (needs the app manifest next to the exe).
const USE_CHILD: bool = true;
/// Space after the media group. Device cells sit edge to edge, like the Windows tray icons.
const GAP: i32 = 8;
/// Width of one device/volume cell: about the pitch of the Windows tray icons (~31 px).
const CELL_W: i32 = 32;
const BTN_W: i32 = 24;
const ART: i32 = 30;
const MAX_TEXT: f32 = 108.0;
const COLOR_LOW: u32 = 0x00FF_4D4D;
const COLOR_CHARGING: u32 = 0x0040_D96A;

const TIMER_REPOS: usize = 1;
const TIMER_ANIM: usize = 2;
const TIMER_RAISE: usize = 3;
const WM_MOUSELEAVE_MSG: u32 = 0x02A3;

const MENU_QUIT: usize = 1;
const MENU_RESTART: usize = 2;
const MENU_AUTOSTART: usize = 3;
const MENU_ALERTS: usize = 4;

// Tooltip control (comctl32 "tooltips_class32"); constants written out to avoid extra imports.
const TTF_SUBCLASS: u32 = 0x0010;
const TTM_ADDTOOLW: u32 = 0x0432; // WM_USER + 50
const TTM_UPDATETIPTEXTW: u32 = 0x0439; // WM_USER + 57
const TTS_ALWAYSTIP: u32 = 0x01;
const TTS_NOPREFIX: u32 = 0x02;

static HWND_RAW: AtomicIsize = AtomicIsize::new(0);
static TIP_HWND: AtomicIsize = AtomicIsize::new(0);
/// Layout from the last render: (x, width, kind: 0 media, 1 volume, 2 device).
static LAYOUT: Mutex<Vec<(i32, i32, u8)>> = Mutex::new(Vec::new());
/// Button under the mouse (0..2 media, 3 volume), -1 = none; and device index, -1 = none.
static HOVER: AtomicI32 = AtomicI32::new(-1);
static DEV_HOVER: AtomicI32 = AtomicI32::new(-1);
/// Eased hover amounts: [prev, play, next] and per device (up to 8).
static ANIM: Mutex<[f32; 3]> = Mutex::new([0.0; 3]);
static DEV_ANIM: Mutex<[f32; 8]> = Mutex::new([0.0; 8]);
/// Low-battery and charging colors on/off (menu).
static ALERTS: AtomicBool = AtomicBool::new(true);
static IS_CHILD: AtomicBool = AtomicBool::new(false);
static SCALE: Mutex<f32> = Mutex::new(1.0);

fn scale() -> f32 {
    *SCALE.lock().unwrap()
}

/// ARGB color with the theme's foreground and the given alpha.
fn fg(alpha: f32) -> u32 {
    let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u32;
    let c = if sys::is_light() { 0x20 } else { 0xFF };
    (a << 24) | (c << 16) | (c << 8) | c
}

/// Asks the UI thread to redraw.
pub fn wake() {
    let h = HWND_RAW.load(Ordering::Relaxed);
    if h != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(h as *mut _)), WM_APP, WPARAM(0), LPARAM(0));
        }
    }
}

// ---------- GDI+ drawing ----------

struct Gfx {
    _mbmp: *mut gp::GpBitmap,
    f_title: *mut gp::GpFont,
    f_artist: *mut gp::GpFont,
    f_pct: *mut gp::GpFont,
    f_btn: *mut gp::GpFont,
    f_dev: *mut gp::GpFont,
    fmt_cc: *mut gp::GpStringFormat,
    fmt_lb: *mut gp::GpStringFormat,
    fmt_lt: *mut gp::GpStringFormat,
    fmt_cb: *mut gp::GpStringFormat,
    fmt_ct: *mut gp::GpStringFormat,
}

struct DibCache {
    w: i32,
    h: i32,
    dib: HBITMAP,
    bits: *mut core::ffi::c_void,
}

thread_local! {
    static GFX: RefCell<Option<Gfx>> = const { RefCell::new(None) };
    static DIB_CACHE: RefCell<Option<DibCache>> = const { RefCell::new(None) };
}

unsafe fn family(primary: PCWSTR, fallback: PCWSTR) -> *mut gp::GpFontFamily {
    let mut f: *mut gp::GpFontFamily = null_mut();
    if gp::GdipCreateFontFamilyFromName(primary, null_mut(), &mut f).0 != 0 || f.is_null() {
        f = null_mut();
        gp::GdipCreateFontFamilyFromName(fallback, null_mut(), &mut f);
    }
    f
}

unsafe fn font(fam: *mut gp::GpFontFamily, px: f32) -> *mut gp::GpFont {
    let mut f: *mut gp::GpFont = null_mut();
    gp::GdipCreateFont(fam, px, 0, gp::Unit(2), &mut f); // UnitPixel
    f
}

unsafe fn format(h_align: i32, v_align: i32) -> *mut gp::GpStringFormat {
    let mut f: *mut gp::GpStringFormat = null_mut();
    gp::GdipCreateStringFormat(0x1000 | 0x4000, 0, &mut f); // NoWrap | NoClip
    gp::GdipSetStringFormatAlign(f, gp::StringAlignment(h_align));
    gp::GdipSetStringFormatLineAlign(f, gp::StringAlignment(v_align));
    gp::GdipSetStringFormatTrimming(f, gp::StringTrimming(3)); // ellipsis
    f
}

unsafe fn init_gfx() {
    let input = gp::GdiplusStartupInput { GdiplusVersion: 1, ..Default::default() };
    let mut token = 0usize;
    gp::GdiplusStartup(&mut token, &input, null_mut());

    let text = family(w!("Segoe UI Variable Text"), w!("Segoe UI"));
    let semi = family(w!("Segoe UI Variable Text Semibold"), w!("Segoe UI Semibold"));
    let icons = family(w!("Segoe Fluent Icons"), w!("Segoe MDL2 Assets"));

    let mut mbmp: *mut gp::GpBitmap = null_mut();
    gp::GdipCreateBitmapFromScan0(1, 1, 0, 0x0026200A, None, &mut mbmp);

    let g = Gfx {
        _mbmp: mbmp,
        f_title: font(semi, 13.0),
        f_artist: font(text, 11.0),
        f_pct: font(text, 12.0),
        f_btn: font(icons, 12.0),
        f_dev: font(icons, 13.0),
        fmt_cc: format(1, 1),
        fmt_lb: format(0, 2),
        fmt_lt: format(0, 0),
        fmt_cb: format(1, 2),
        fmt_ct: format(1, 0),
    };
    GFX.with(|c| *c.borrow_mut() = Some(g));
}

unsafe fn text(
    g: *mut gp::GpGraphics, f: *mut gp::GpFont, fmt: *mut gp::GpStringFormat, color: u32,
    s: &str, x: f32, y: f32, w: f32, h: f32,
) {
    let wide: Vec<u16> = s.encode_utf16().collect();
    let rect = gp::RectF { X: x, Y: y, Width: w, Height: h };
    let mut brush: *mut gp::GpSolidFill = null_mut();
    gp::GdipCreateSolidFill(color, &mut brush);
    gp::GdipDrawString(
        g, PCWSTR(wide.as_ptr()), wide.len() as i32, f, &rect, fmt, brush as *mut gp::GpBrush,
    );
    gp::GdipDeleteBrush(brush as *mut gp::GpBrush);
}

/// One block of the bar, from left to right.
enum Cell {
    Media(Media),
    Volume(&'static str, String),
    Device(Dev),
    OutputSwitch(&'static str, String),
}

// ---------- tooltip ----------

#[repr(C)]
struct ToolInfoW {
    size: u32,
    flags: u32,
    hwnd: HWND,
    id: usize,
    rect: RECT,
    hinst: *mut core::ffi::c_void,
    text: *mut u16,
    lparam: isize,
    reserved: *mut core::ffi::c_void,
}

fn tool_info(hwnd: HWND, text: *mut u16) -> ToolInfoW {
    ToolInfoW {
        size: std::mem::size_of::<ToolInfoW>() as u32,
        flags: TTF_SUBCLASS,
        hwnd,
        id: 1,
        rect: RECT { left: 0, top: 0, right: 10000, bottom: 10000 },
        hinst: null_mut(),
        text,
        lparam: 0,
        reserved: null_mut(),
    }
}

/// Sets the tooltip text; an empty text hides it.
unsafe fn set_tip(text: &str) {
    let tip = HWND(TIP_HWND.load(Ordering::Relaxed) as *mut _);
    if tip.0.is_null() {
        return;
    }
    let hwnd = HWND(HWND_RAW.load(Ordering::Relaxed) as *mut _);
    let mut buf: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let mut ti = tool_info(hwnd, buf.as_mut_ptr());
    SendMessageW(tip, TTM_UPDATETIPTEXTW, Some(WPARAM(0)), Some(LPARAM(&mut ti as *mut _ as isize)));
}

// ---------- rendering ----------

/// Lays out the cells, renders them into a per-pixel-alpha bitmap and updates the window.
unsafe fn render(hwnd: HWND) {
    let media = media::STATE.lock().unwrap().clone();
    let devs = battery::DEVICES.lock().unwrap().clone();
    let alerts = ALERTS.load(Ordering::Relaxed);
    let has_vol = media.as_ref().map_or(false, |m| m.spotify);

    let mut cells: Vec<Cell> = Vec::new();
    if let Some(m) = media {
        cells.push(Cell::Media(m));
    }
    if has_vol {
        let vol = volume::VOLUME.load(Ordering::Relaxed);
        let icon = if volume::MUTED.load(Ordering::Relaxed) || vol == 0 { ICON_MUTE } else { ICON_VOLUME };
        let label = if vol < 0 { "--".to_string() } else { format!("{}%", vol) };
        cells.push(Cell::Volume(icon, label));
    }
    for d in devs.iter() {
        cells.push(Cell::Device(d.clone()));
    }
    let out_label = volume::OUTPUT_LABEL.lock().unwrap().clone();
    if !out_label.is_empty() {
        let out_icon = if volume::OUTPUT_IS_HEADPHONE.load(Ordering::Relaxed) {
            ICON_HEADPHONE
        } else {
            ICON_VOLUME
        };
        cells.push(Cell::OutputSwitch(out_icon, out_label));
    }
    if cells.is_empty() {
        LAYOUT.lock().unwrap().clear();
        set_tip("");
        let _ = ShowWindow(hwnd, SW_HIDE);
        return;
    }

    // --- measure ---
    let mut layout: Vec<(i32, i32, u8)> = Vec::new();
    let mut x = 0;
    let mut last_gap = 0;
    for c in &cells {
        let (w, kind): (i32, u8) = match c {
            // Fixed width: the widget never moves when the title changes.
            Cell::Media(_) => (3 * BTN_W + 10 + ART + 8 + MAX_TEXT.ceil() as i32, 0),
            Cell::Volume(..) => (CELL_W, 1),
            Cell::Device(_) => (CELL_W, 2),
            Cell::OutputSwitch(..) => (CELL_W + 4, 3),
        };
        layout.push((x, w, kind));
        last_gap = if kind == 0 { GAP } else { 0 };
        x += w + last_gap;
    }
    let total = (x - last_gap).max(1);
    *LAYOUT.lock().unwrap() = layout.clone();

    // --- taskbar geometry ---
    let tray = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()).unwrap_or_default();
    let notify = FindWindowExW(Some(tray), None, w!("TrayNotifyWnd"), PCWSTR::null()).unwrap_or_default();
    let mut tray_rect = RECT::default();
    let mut notify_rect = RECT::default();
    let _ = GetWindowRect(tray, &mut tray_rect);
    let _ = GetWindowRect(notify, &mut notify_rect);
    let s = scale();
    let child = IS_CHILD.load(Ordering::Relaxed);
    let h = (tray_rect.bottom - tray_rect.top).max(1); // physical px
    let total_p = ((total as f32) * s).ceil() as i32;
    // As a child of the taskbar, coordinates are relative to its client area.
    let left = if child { notify_rect.left - tray_rect.left - total_p } else { notify_rect.left - total_p };
    let top = if child { 0 } else { tray_rect.top };
    let z = if child { HWND_TOP } else { HWND_TOPMOST };

    // --- bitmap backed by a cached DIB section (premultiplied ARGB) ---
    let screen = GetDC(None);
    let (dib, bits) = DIB_CACHE.with(|c| {
        let mut cache = c.borrow_mut();
        if let Some(ref entry) = *cache {
            if entry.w == total_p && entry.h == h && !entry.bits.is_null() {
                core::ptr::write_bytes(entry.bits as *mut u8, 0, (total_p * h * 4) as usize);
                return (entry.dib, entry.bits);
            }
            let _ = DeleteObject(entry.dib.into());
        }
        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = total_p;
        bmi.bmiHeader.biHeight = -h;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB.0;
        let mut bits: *mut core::ffi::c_void = null_mut();
        let dib = CreateDIBSection(Some(screen), &bmi, DIB_RGB_COLORS, &mut bits, None, 0).unwrap_or_default();
        if !bits.is_null() {
            *cache = Some(DibCache { w: total_p, h, dib, bits });
        } else {
            *cache = None;
        }
        (dib, bits)
    });
    if bits.is_null() {
        ReleaseDC(None, screen);
        return;
    }
    let mut bmp: *mut gp::GpBitmap = null_mut();
    gp::GdipCreateBitmapFromScan0(total_p, h, total_p * 4, 0x000E200B, Some(bits as *const u8), &mut bmp);
    let mut gr: *mut gp::GpGraphics = null_mut();
    gp::GdipGetImageGraphicsContext(bmp as *mut gp::GpImage, &mut gr);
    gp::GdipSetTextRenderingHint(gr, gp::TextRenderingHint(3));
    gp::GdipSetSmoothingMode(gr, gp::SmoothingMode(4));
    gp::GdipSetInterpolationMode(gr, gp::InterpolationMode(7));

    // Near-invisible fill so the whole area receives mouse events.
    let mut hit: *mut gp::GpSolidFill = null_mut();
    gp::GdipCreateSolidFill(0x0100_0000, &mut hit);
    gp::GdipFillRectangleI(gr, hit as *mut gp::GpBrush, 0, 0, total_p, h);
    gp::GdipDeleteBrush(hit as *mut gp::GpBrush);

    gp::GdipScaleWorldTransform(gr, s, s, gp::MatrixOrder(0)); // draw in logical px
    let hf = h as f32 / s;
    let anim = *ANIM.lock().unwrap();
    let dev_anim = *DEV_ANIM.lock().unwrap();
    let dev_hover = DEV_HOVER.load(Ordering::Relaxed);

    let guard = GFX.with(|c| c.borrow().as_ref().map(|g| (g.f_title, g.f_artist, g.f_pct, g.f_btn, g.f_dev, g.fmt_cc, g.fmt_lb, g.fmt_lt, g.fmt_cb, g.fmt_ct)));
    if let Some((f_title, f_artist, f_pct, f_btn, f_dev, fmt_cc, fmt_lb, fmt_lt, fmt_cb, fmt_ct)) = guard {
        let mut dev_i = 0i32;
        for (c, (bx, _w, _kind)) in cells.iter().zip(layout.iter()) {
            let bx = *bx as f32;
            match c {
                Cell::Media(m) => {
                    let icons = [ICON_PREV, if m.playing { ICON_PAUSE } else { ICON_PLAY }, ICON_NEXT];
                    for (i, icon) in icons.iter().enumerate() {
                        let a = 0.72 + 0.28 * anim[i];
                        text(gr, f_btn, fmt_cc, fg(a), icon, bx + (i as i32 * BTN_W) as f32, 0.0, BTN_W as f32, hf);
                    }
                    let ax = bx + (3 * BTN_W + 10) as f32;
                    if let Some(px) = &m.art {
                        let mut abmp: *mut gp::GpBitmap = null_mut();
                        gp::GdipCreateBitmapFromScan0(
                            media::ART_PX, media::ART_PX, media::ART_PX * 4, 0x0026200A, Some(px.as_ptr()), &mut abmp,
                        );
                        let ay = (hf as i32 - ART) / 2;
                        gp::GdipDrawImageRectI(gr, abmp as *mut gp::GpImage, ax as i32, ay, ART, ART);
                        gp::GdipDisposeImage(abmp as *mut gp::GpImage);
                    }
                    let tx = ax + (ART + 8) as f32;
                    let tw = MAX_TEXT + 6.0;
                    text(gr, f_title, fmt_lb, fg(1.0), &m.title, tx, 0.0, tw, hf / 2.0 + 1.0);
                    text(gr, f_artist, fmt_lt, fg(0.8), &m.artist, tx, hf / 2.0 - 1.0, tw, hf / 2.0 + 1.0);
                }
                Cell::Volume(icon, label) | Cell::OutputSwitch(icon, label) => {
                    text(gr, f_dev, fmt_cb, fg(1.0), icon, bx, 0.0, CELL_W as f32, hf / 2.0 + 2.0);
                    text(gr, f_pct, fmt_ct, fg(1.0), label, bx, hf / 2.0 + 1.0, CELL_W as f32, hf / 2.0);
                }
                Cell::Device(d) => {
                    let my = dev_i as usize;
                    dev_i += 1;
                    // Hover only brightens the cell a little (no scale, no background).
                    let e = dev_anim.get(my).copied().unwrap_or(0.0);
                    let a = (if d.stale { 0.45 } else { 1.0 }) * (0.8 + 0.2 * e);
                    let col = if d.charging {
                        (fg(a) & 0xFF00_0000) | COLOR_CHARGING
                    } else if alerts && d.pct <= battery::LOW_PCT {
                        (fg(a) & 0xFF00_0000) | COLOR_LOW
                    } else {
                        fg(a)
                    };
                    text(gr, f_dev, fmt_cb, col, d.icon, bx, 0.0, CELL_W as f32, hf / 2.0 + 2.0);
                    text(gr, f_pct, fmt_ct, col, &format!("{}%", d.pct), bx, hf / 2.0 + 1.0, CELL_W as f32, hf / 2.0);
                }
            }
        }
    }
    gp::GdipDeleteGraphics(gr);
    gp::GdipDisposeImage(bmp as *mut gp::GpImage);

    // Tooltip for the hovered device.
    let tip = if dev_hover >= 0 {
        devs.get(dev_hover as usize).map(|d| d.tip.clone()).unwrap_or_default()
    } else {
        String::new()
    };
    set_tip(&tip);

    // --- push to the layered window ---
    let _ = SetWindowPos(hwnd, Some(z), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
    let mem = CreateCompatibleDC(Some(screen));
    let old = SelectObject(mem, dib.into());
    let size = SIZE { cx: total_p, cy: h };
    let src = POINT { x: 0, y: 0 };
    let dst = POINT { x: left, y: top };
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    let _ = UpdateLayeredWindow(
        hwnd, Some(screen), Some(&dst), Some(&size), Some(mem), Some(&src), COLORREF(0), Some(&blend), ULW_ALPHA,
    );
    SelectObject(mem, old);
    let _ = DeleteDC(mem);
    ReleaseDC(None, screen);
}

// ---------- interaction ----------

/// Hit test: 0..2 = media prev / play-pause / next, 3 = volume button, -1 = nothing.
fn button_at(x: i32) -> i32 {
    let x = (x as f32 / scale()) as i32;
    if let Ok(layout) = LAYOUT.lock() {
        for (bx, w, kind) in layout.iter() {
            if *kind == 0 {
                for i in 0..3 {
                    let s = bx + i * BTN_W;
                    if x >= s && x < s + BTN_W {
                        return i;
                    }
                }
            } else if *kind == 1 && x >= *bx && x < bx + w {
                return 3;
            } else if *kind == 3 && x >= *bx && x < bx + w {
                return 4;
            }
        }
    }
    -1
}

/// Device index of the battery cell under x (-1 = none).
fn device_at(x: i32) -> i32 {
    let x = (x as f32 / scale()) as i32;
    if let Ok(layout) = LAYOUT.lock() {
        let mut di = 0;
        for (bx, w, kind) in layout.iter() {
            if *kind == 2 {
                if x >= *bx && x < bx + w {
                    return di;
                }
                di += 1;
            }
        }
    }
    -1
}

/// Eases the hover amounts toward their targets; redraws while any is moving.
unsafe fn step_animation(hwnd: HWND) {
    let hover = HOVER.load(Ordering::Relaxed);
    let dev_hover = DEV_HOVER.load(Ordering::Relaxed);
    let mut moving = false;
    if let Ok(mut d) = DEV_ANIM.lock() {
        for (i, v) in d.iter_mut().enumerate() {
            let target = if dev_hover == i as i32 { 1.0 } else { 0.0 };
            let delta = target - *v;
            if delta.abs() < 0.02 {
                *v = target;
            } else {
                *v += delta * 0.3;
                moving = true;
            }
        }
    }
    if let Ok(mut a) = ANIM.lock() {
        for i in 0..3 {
            let target = if hover == i as i32 { 1.0 } else { 0.0 };
            let delta = target - a[i];
            if delta.abs() < 0.02 {
                a[i] = target;
            } else {
                a[i] += delta * 0.3;
                moving = true;
            }
        }
    }
    render(hwnd);
    if !moving {
        let _ = KillTimer(Some(hwnd), TIMER_ANIM);
    }
}

/// Low-level mouse hook. The taskbar swallows wheel events (it changes the SYSTEM volume), so a
/// wheel over the volume button is caught here and applied to Spotify only.
unsafe extern "system" fn mouse_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 && wp.0 as u32 == WM_MOUSEWHEEL {
        let info = &*(lp.0 as *const MSLLHOOKSTRUCT);
        let raw = HWND_RAW.load(Ordering::Relaxed);
        if raw != 0 {
            let hwnd = HWND(raw as *mut _);
            let mut pt = info.pt;
            let mut client = RECT::default();
            if IsWindowVisible(hwnd).as_bool()
                && ScreenToClient(hwnd, &mut pt).as_bool()
                && GetClientRect(hwnd, &mut client).is_ok()
                && pt.y >= 0
                && pt.y < client.bottom
                && button_at(pt.x) == 3
            {
                let delta = (info.mouseData >> 16) as u16 as i16 as i32;
                let step = volume::wheel_step(delta);
                if step != 0 {
                    volume::send(volume::VolCmd::Delta(step));
                }
                return LRESULT(1); // swallow: the taskbar must not change the system volume
            }
        }
    }
    CallNextHookEx(None, code, wp, lp)
}

/// Right-click menu on the widget.
unsafe fn show_menu(hwnd: HWND) {
    let Ok(menu) = CreatePopupMenu() else { return };
    let auto = sys::autostart_enabled();
    let alerts = ALERTS.load(Ordering::Relaxed);
    let _ = AppendMenuW(
        menu,
        MF_STRING | if auto { MF_CHECKED } else { MF_UNCHECKED },
        MENU_AUTOSTART,
        w!("Iniciar com o Windows"),
    );
    let _ = AppendMenuW(
        menu,
        MF_STRING | if alerts { MF_CHECKED } else { MF_UNCHECKED },
        MENU_ALERTS,
        w!("Alertas de bateria (vermelho/verde)"),
    );
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    let _ = AppendMenuW(menu, MF_STRING, MENU_RESTART, w!("Reiniciar"));
    let _ = AppendMenuW(menu, MF_STRING, MENU_QUIT, w!("Sair"));

    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let _ = SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, Some(0), hwnd, None).0 as usize;
    let _ = DestroyMenu(menu);

    match cmd {
        MENU_QUIT => PostQuitMessage(0),
        MENU_RESTART => {
            if let Ok(exe) = std::env::current_exe() {
                let _ = std::process::Command::new(exe).spawn();
            }
            PostQuitMessage(0);
        }
        MENU_AUTOSTART => sys::set_autostart(!auto),
        MENU_ALERTS => {
            ALERTS.store(!alerts, Ordering::Relaxed);
            render(hwnd);
        }
        _ => {}
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_APP => {
            render(hwnd);
            LRESULT(0)
        }
        WM_TIMER => {
            if wp.0 == TIMER_ANIM {
                step_animation(hwnd);
            } else if wp.0 == TIMER_RAISE {
                // The taskbar re-takes the top of the z-order now and then: take it back.
                let covered = GetWindow(hwnd, GW_HWNDPREV).map(|h| !h.0.is_null()).unwrap_or(false);
                if IsWindowVisible(hwnd).as_bool() && covered {
                    let _ = SetWindowPos(
                        hwnd, Some(if IS_CHILD.load(Ordering::Relaxed) { HWND_TOP } else { HWND_TOPMOST }), 0, 0, 0, 0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
            } else if wp.0 == TIMER_REPOS {
                // Explorer restarted (new taskbar window): start a fresh copy and quit.
                if IS_CHILD.load(Ordering::Relaxed) {
                    let tray = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()).unwrap_or_default();
                    let parent = GetParent(hwnd).unwrap_or_default();
                    if !tray.0.is_null() && parent != tray {
                        if let Ok(exe) = std::env::current_exe() {
                            let _ = std::process::Command::new(exe).spawn();
                        }
                        PostQuitMessage(0);
                        return LRESULT(0);
                    }
                }
                render(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x = (lp.0 & 0xFFFF) as i16 as i32;
            let idx = button_at(x);
            if HOVER.swap(idx, Ordering::Relaxed) != idx {
                SetTimer(Some(hwnd), TIMER_ANIM, 16, None);
            }
            let dev = device_at(x);
            if DEV_HOVER.swap(dev, Ordering::Relaxed) != dev {
                SetTimer(Some(hwnd), TIMER_ANIM, 16, None);
            }
            let mut tme = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            let _ = TrackMouseEvent(&mut tme);
            LRESULT(0)
        }
        WM_MOUSELEAVE_MSG => {
            HOVER.store(-1, Ordering::Relaxed);
            DEV_HOVER.store(-1, Ordering::Relaxed);
            SetTimer(Some(hwnd), TIMER_ANIM, 16, None);
            LRESULT(0)
        }
        WM_SETCURSOR => {
            let hot = HOVER.load(Ordering::Relaxed) >= 0 || DEV_HOVER.load(Ordering::Relaxed) >= 0;
            let id = if hot { IDC_HAND } else { IDC_ARROW };
            if let Ok(c) = LoadCursorW(None, id) {
                SetCursor(Some(c));
            }
            LRESULT(1)
        }
        WM_LBUTTONUP => {
            let x = (lp.0 & 0xFFFF) as i16 as i32;
            let i = button_at(x);
            if i == 3 {
                volume::send(volume::VolCmd::ToggleMute);
            } else if i == 4 {
                volume::send(volume::VolCmd::SwitchOutput);
            } else if i >= 0 {
                media::control(i);
            } else if device_at(x) >= 0 {
                // Battery cell: read the devices again now.
                battery::REFRESH.store(true, Ordering::Relaxed);
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            show_menu(hwnd);
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            // Wheel over the volume button: 1 % per notch (10 % with Shift).
            let delta = ((wp.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
            let mut pt = POINT {
                x: (lp.0 & 0xFFFF) as i16 as i32,
                y: ((lp.0 >> 16) & 0xFFFF) as i16 as i32,
            };
            let _ = ScreenToClient(hwnd, &mut pt);
            if button_at(pt.x) == 3 {
                let step = volume::wheel_step(delta);
                if step != 0 {
                    volume::send(volume::VolCmd::Delta(step));
                }
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn main() {
    unsafe {
        // Single instance. A restarting copy may overlap with the old one for a moment: retry.
        let mut owned = false;
        for _ in 0..60 {
            if let Ok(m) = CreateMutexW(None, true, w!("Local\\TaskbarStatusSingleton")) {
                if GetLastError() != ERROR_ALREADY_EXISTS {
                    let _ = m; // keep the handle open for the life of the process
                    owned = true;
                    break;
                }
                let _ = CloseHandle(m);
            }
            thread::sleep(Duration::from_millis(100));
        }
        if !owned {
            return;
        }
        // At logon the taskbar may not exist yet: wait for it (up to 60 s).
        for _ in 0..120 {
            let t = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()).unwrap_or_default();
            if !t.0.is_null()
                && FindWindowExW(Some(t), None, w!("TrayNotifyWnd"), PCWSTR::null())
                    .map(|n| !n.0.is_null())
                    .unwrap_or(false)
            {
                break;
            }
            thread::sleep(Duration::from_millis(500));
        }
        // Same DPI awareness as Explorer, required to host a window inside the taskbar.
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        init_gfx();

        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let class = w!("TaskbarStatusWnd");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&wc);

        // Preferred: a child of the taskbar (follows it, stays visible under the Start menu).
        // Fallback: a top-most popup.
        let tray = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()).unwrap_or_default();
        let dpi = if tray.0.is_null() { 96 } else { GetDpiForWindow(tray) };
        *SCALE.lock().unwrap() = dpi.max(96) as f32 / 96.0;
        let child = if !USE_CHILD || tray.0.is_null() {
            None
        } else {
            CreateWindowExW(
                WS_EX_LAYERED,
                class,
                w!(""),
                WS_CHILD | WS_VISIBLE,
                0, 0, 10, 10,
                Some(tray),
                None,
                Some(hinst.into()),
                None,
            )
            .ok()
        };
        let hwnd = match child {
            Some(h) => {
                IS_CHILD.store(true, Ordering::Relaxed);
                h
            }
            None => CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_NOACTIVATE,
                class,
                w!(""),
                WS_POPUP,
                0, 0, 10, 10,
                None,
                None,
                Some(hinst.into()),
                None,
            )
            .expect("CreateWindowExW failed"),
        };
        HWND_RAW.store(hwnd.0 as isize, Ordering::Relaxed);

        // Tooltip for the battery cells; render() fills the text.
        let tip = CreateWindowExW(
            WS_EX_TOPMOST,
            w!("tooltips_class32"),
            PCWSTR::null(),
            WS_POPUP | WINDOW_STYLE(TTS_ALWAYSTIP | TTS_NOPREFIX),
            0, 0, 0, 0,
            None,
            None,
            Some(hinst.into()),
            None,
        )
        .unwrap_or_default();
        if !tip.0.is_null() {
            TIP_HWND.store(tip.0 as isize, Ordering::Relaxed);
            let mut empty: Vec<u16> = vec![0];
            let mut ti = tool_info(hwnd, empty.as_mut_ptr());
            SendMessageW(tip, TTM_ADDTOOLW, Some(WPARAM(0)), Some(LPARAM(&mut ti as *mut _ as isize)));
        }

        thread::spawn(|| media::worker(wake));
        thread::spawn(|| battery::worker(wake));
        volume::start(wake);
        let _ = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), Some(hinst.into()), 0);
        SetTimer(Some(hwnd), TIMER_REPOS, 3000, None); // follow taskbar changes
        SetTimer(Some(hwnd), TIMER_RAISE, 20, None);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
