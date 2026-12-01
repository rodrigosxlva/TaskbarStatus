import ctypes
from ctypes import wintypes
import subprocess

user32 = ctypes.windll.user32
kernel32 = ctypes.windll.kernel32
gdi32 = ctypes.windll.gdi32
gdiplus = ctypes.windll.gdiplus

# --- Win32 constants ---
WS_CHILD = 0x40000000
WS_VISIBLE = 0x10000000
WS_EX_LAYERED = 0x00080000
WS_EX_TOOLWINDOW = 0x00000080

WM_DESTROY = 0x0002
WM_TIMER = 0x0113
WM_MOUSEMOVE = 0x0200
WM_LBUTTONUP = 0x0202
WM_RBUTTONUP = 0x0205
WM_MOUSELEAVE = 0x02A3

ULW_ALPHA = 0x00000002
AC_SRC_OVER = 0x00
AC_SRC_ALPHA = 0x01
DIB_RGB_COLORS = 0
BI_RGB = 0
SWP_NOACTIVATE = 0x0010
SWP_SHOWWINDOW = 0x0040
HWND_TOP = 0
CREATE_NO_WINDOW = 0x08000000

WNDPROC = ctypes.WINFUNCTYPE(ctypes.c_ssize_t, wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM)

class WNDCLASSEXW(ctypes.Structure):
    _fields_ = [
        ("cbSize", wintypes.UINT),
        ("style", wintypes.UINT),
        ("lpfnWndProc", WNDPROC),
        ("cbClsExtra", ctypes.c_int),
        ("cbWndExtra", ctypes.c_int),
        ("hInstance", wintypes.HINSTANCE),
        ("hIcon", wintypes.HICON),
        ("hCursor", wintypes.HANDLE),
        ("hbrBackground", wintypes.HBRUSH),
        ("lpszMenuName", wintypes.LPCWSTR),
        ("lpszClassName", wintypes.LPCWSTR),
        ("hIconSm", wintypes.HICON),
    ]

class POINT(ctypes.Structure):
    _fields_ = [("x", ctypes.c_long), ("y", ctypes.c_long)]

class SIZE(ctypes.Structure):
    _fields_ = [("cx", ctypes.c_long), ("cy", ctypes.c_long)]

class RECT(ctypes.Structure):
    _fields_ = [("left", ctypes.c_long), ("top", ctypes.c_long), ("right", ctypes.c_long), ("bottom", ctypes.c_long)]

class BLENDFUNCTION(ctypes.Structure):
    _fields_ = [("BlendOp", ctypes.c_byte), ("BlendFlags", ctypes.c_byte), ("SourceConstantAlpha", ctypes.c_byte), ("AlphaFormat", ctypes.c_byte)]

class BITMAPINFOHEADER(ctypes.Structure):
    _fields_ = [
        ("biSize", wintypes.DWORD), ("biWidth", ctypes.c_long), ("biHeight", ctypes.c_long),
        ("biPlanes", wintypes.WORD), ("biBitCount", wintypes.WORD), ("biCompression", wintypes.DWORD),
        ("biSizeImage", wintypes.DWORD), ("biXPelsPerMeter", ctypes.c_long), ("biYPelsPerMeter", ctypes.c_long),
        ("biClrUsed", wintypes.DWORD), ("biClrImportant", wintypes.DWORD),
    ]

class BITMAPINFO(ctypes.Structure):
    _fields_ = [("bmiHeader", BITMAPINFOHEADER), ("bmiColors", wintypes.DWORD * 3)]

class GdiplusStartupInput(ctypes.Structure):
    _fields_ = [("GdiplusVersion", wintypes.UINT), ("DebugEventCallback", ctypes.c_void_p), ("SuppressBackgroundThread", wintypes.BOOL), ("SuppressExternalCodecs", wintypes.BOOL)]

class RectF(ctypes.Structure):
    _fields_ = [("X", ctypes.c_float), ("Y", ctypes.c_float), ("Width", ctypes.c_float), ("Height", ctypes.c_float)]

class TRACKMOUSEEVENT(ctypes.Structure):
    _fields_ = [("cbSize", wintypes.DWORD), ("dwFlags", wintypes.DWORD), ("hwndTrack", wintypes.HWND), ("dwHoverTime", wintypes.DWORD)]

# --- Audio helpers ---
PS_GET_CURRENT = r"""
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
[ComImport, Guid("BCDE0395-E52F-467C-8E3D-C4579291692E")] class MMDeviceEnumerator {}
[Guid("A95664D2-9614-4F35-A746-DE8DB63617E6"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IMMDeviceEnumerator { int EnumAudioEndpoints(int f, int s, out IntPtr d); int GetDefaultAudioEndpoint(int f, int r, out IMMDevice d); }
[Guid("D666063F-1587-4E43-81F1-B948E807363F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IMMDevice { int Activate(ref Guid iid, int c, IntPtr p, out IntPtr i); int OpenPropertyStore(int a, out IPropertyStore s); int GetId([MarshalAs(UnmanagedType.LPWStr)] out string id); }
[Guid("886d8eeb-8cf2-4446-8d02-cdba1dbdcf99"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IPropertyStore { int GetCount(out uint c); int GetAt(uint i, out PROPERTYKEY k); int GetValue(ref PROPERTYKEY k, out PROPVARIANT v); }
[StructLayout(LayoutKind.Sequential)] struct PROPERTYKEY { public Guid fmtid; public uint pid; }
[StructLayout(LayoutKind.Sequential)] struct PROPVARIANT { public ushort vt, r1, r2, r3; public IntPtr p, p2; }
public static class A {
    public static string Name() {
        var e = (IMMDeviceEnumerator)new MMDeviceEnumerator();
        IMMDevice d; e.GetDefaultAudioEndpoint(0, 1, out d);
        IPropertyStore s; d.OpenPropertyStore(0, out s);
        var k = new PROPERTYKEY { fmtid = new Guid("a45c254e-df1c-4efd-8020-67d146a850e0"), pid = 14 };
        PROPVARIANT v; s.GetValue(ref k, out v);
        return Marshal.PtrToStringUni(v.p) ?? "Audio";
    }
}
"@
[A]::Name()
"""

PS_SWITCH_NEXT = r"""
Add-Type -TypeDefinition @"
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
[ComImport, Guid("870af99c-171d-4f9e-af0d-e63df40c2bc9")] class PolicyConfigClient {}
[Guid("f8679f50-850a-41cf-9c72-430f290290c8"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IPolicyConfig {
    int a1(); int a2(); int a3(); int a4(); int a5(); int a6(); int a7(); int a8(); int a9(); int a10();
    int SetDefaultEndpoint([MarshalAs(UnmanagedType.LPWStr)] string id, int role);
}
[ComImport, Guid("BCDE0395-E52F-467C-8E3D-C4579291692E")] class MMDeviceEnumerator {}
[Guid("A95664D2-9614-4F35-A746-DE8DB63617E6"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IMMDeviceEnumerator { int EnumAudioEndpoints(int f, int s, out IMMDeviceCollection d); int GetDefaultAudioEndpoint(int f, int r, out IMMDevice d); }
[Guid("0BD7A1BE-7A1A-44DB-8397-CC5392387B5E"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IMMDeviceCollection { int GetCount(out uint c); int Item(uint i, out IMMDevice d); }
[Guid("D666063F-1587-4E43-81F1-B948E807363F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IMMDevice { int Activate(ref Guid iid, int c, IntPtr p, out IntPtr i); int OpenPropertyStore(int a, out IntPtr s); int GetId([MarshalAs(UnmanagedType.LPWStr)] out string id); }
public static class S {
    public static void Next() {
        var e = (IMMDeviceEnumerator)new MMDeviceEnumerator();
        IMMDeviceCollection col; e.EnumAudioEndpoints(0, 1, out col);
        uint n; col.GetCount(out n);
        if (n < 2) return;
        IMMDevice cur; e.GetDefaultAudioEndpoint(0, 1, out cur);
        string cid; cur.GetId(out cid);
        var ids = new List<string>();
        for (uint i = 0; i < n; i++) { IMMDevice d; col.Item(i, out d); string id; d.GetId(out id); ids.Add(id); }
        int idx = ids.IndexOf(cid);
        string next = ids[(idx + 1) % ids.Count];
        var p = (IPolicyConfig)new PolicyConfigClient();
        p.SetDefaultEndpoint(next, 0); p.SetDefaultEndpoint(next, 1); p.SetDefaultEndpoint(next, 2);
    }
}
"@
[S]::Next()
"""

def run_ps(script: str) -> str:
    try:
        res = subprocess.run(
            ["powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", script],
            capture_output=True, text=True, creationflags=CREATE_NO_WINDOW, timeout=5,
        )
        return res.stdout.strip()
    except Exception:
        return ""

state = {"hover": False, "is_hp": False}

def refresh_audio():
    name = run_ps(PS_GET_CURRENT).lower()
    state["is_hp"] = any(k in name for k in ("head", "fone", "ear", "buds", "airpods", "arctis", "cloud"))

def render(hwnd):
    tray = user32.FindWindowW("Shell_TrayWnd", None)
    notify = user32.FindWindowExW(tray, None, "TrayNotifyWnd", None)
    if not tray or not notify:
        return
    tr, nr = RECT(), RECT()
    user32.GetWindowRect(tray, ctypes.byref(tr))
    user32.GetWindowRect(notify, ctypes.byref(nr))
    h = max(24, tr.bottom - tr.top)
    w = 46
    x = max(0, (nr.left - tr.left) - w - 270)

    screen = user32.GetDC(None)
    bmi = BITMAPINFO()
    bmi.bmiHeader.biSize = ctypes.sizeof(BITMAPINFOHEADER)
    bmi.bmiHeader.biWidth = w
    bmi.bmiHeader.biHeight = -h
    bmi.bmiHeader.biPlanes = 1
    bmi.bmiHeader.biBitCount = 32
    bmi.bmiHeader.biCompression = BI_RGB
    bits = ctypes.c_void_p()
    dib = gdi32.CreateDIBSection(screen, ctypes.byref(bmi), DIB_RGB_COLORS, ctypes.byref(bits), None, 0)
    if not bits.value:
        user32.ReleaseDC(None, screen)
        return

    bmp = ctypes.c_void_p()
    gdiplus.GdipCreateBitmapFromScan0(w, h, w * 4, 0x000E200B, bits, ctypes.byref(bmp))
    gr = ctypes.c_void_p()
    gdiplus.GdipGetImageGraphicsContext(bmp, ctypes.byref(gr))
    gdiplus.GdipSetTextRenderingHint(gr, 3)

    # Background hit area (subtle hover)
    bg_col = 0x30FFFFFF if state["hover"] else 0x01000000
    brush = ctypes.c_void_p()
    gdiplus.GdipCreateSolidFill(bg_col, ctypes.byref(brush))
    gdiplus.GdipFillRectangleI(gr, brush, 0, 0, w, h)
    gdiplus.GdipDeleteBrush(brush)

    # Draw icon + label
    fam_icon = ctypes.c_void_p()
    gdiplus.GdipCreateFontFamilyFromName("Segoe Fluent Icons", None, ctypes.byref(fam_icon))
    f_icon = ctypes.c_void_p()
    gdiplus.GdipCreateFont(fam_icon, ctypes.c_float(14.0), 0, 2, ctypes.byref(f_icon))

    fam_txt = ctypes.c_void_p()
    gdiplus.GdipCreateFontFamilyFromName("Segoe UI", None, ctypes.byref(fam_txt))
    f_txt = ctypes.c_void_p()
    gdiplus.GdipCreateFont(fam_txt, ctypes.c_float(10.0), 0, 2, ctypes.byref(f_txt))

    sf = ctypes.c_void_p()
    gdiplus.GdipCreateStringFormat(0x1000 | 0x4000, 0, ctypes.byref(sf))
    gdiplus.GdipSetStringFormatAlign(sf, 1)
    gdiplus.GdipSetStringFormatLineAlign(sf, 1)

    fg = ctypes.c_void_p()
    gdiplus.GdipCreateSolidFill(0xFFFFFFFF, ctypes.byref(fg))

    icon = "\uE7F6" if state["is_hp"] else "\uE767"
    label = "Fone" if state["is_hp"] else "Caixa"
    r1 = RectF(0.0, 2.0, float(w), float(h) / 2.0)
    r2 = RectF(0.0, float(h) / 2.0 - 2.0, float(w), float(h) / 2.0)
    gdiplus.GdipDrawString(gr, icon, -1, f_icon, ctypes.byref(r1), sf, fg)
    gdiplus.GdipDrawString(gr, label, -1, f_txt, ctypes.byref(r2), sf, fg)

    for obj in (fg, sf, f_txt, fam_txt, f_icon, fam_icon):
        if obj.value:
            pass
    gdiplus.GdipDeleteBrush(fg)
    gdiplus.GdipDeleteStringFormat(sf)
    gdiplus.GdipDeleteFont(f_txt)
    gdiplus.GdipDeleteFontFamily(fam_txt)
    gdiplus.GdipDeleteFont(f_icon)
    gdiplus.GdipDeleteFontFamily(fam_icon)
    gdiplus.GdipDeleteGraphics(gr)
    gdiplus.GdipDisposeImage(bmp)

    user32.SetWindowPos(hwnd, HWND_TOP, x, 0, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW)
    mem = gdi32.CreateCompatibleDC(screen)
    old = gdi32.SelectObject(mem, dib)
    sz = SIZE(w, h)
    src = POINT(0, 0)
    dst = POINT(x, 0)
    blend = BLENDFUNCTION(AC_SRC_OVER, 0, 255, AC_SRC_ALPHA)
    user32.UpdateLayeredWindow(hwnd, screen, ctypes.byref(dst), ctypes.byref(sz), mem, ctypes.byref(src), 0, ctypes.byref(blend), ULW_ALPHA)
    gdi32.SelectObject(mem, old)
    gdi32.DeleteDC(mem)
    gdi32.DeleteObject(dib)
    user32.ReleaseDC(None, screen)

def wnd_proc(hwnd, msg, wp, lp):
    if msg == WM_TIMER:
        refresh_audio()
        render(hwnd)
        return 0
    if msg == WM_MOUSEMOVE:
        if not state["hover"]:
            state["hover"] = True
            tme = TRACKMOUSEEVENT(ctypes.sizeof(TRACKMOUSEEVENT), 0x00000002, hwnd, 0)
            user32.TrackMouseEvent(ctypes.byref(tme))
            render(hwnd)
        return 0
    if msg == WM_MOUSELEAVE:
        state["hover"] = False
        render(hwnd)
        return 0
    if msg == WM_LBUTTONUP:
        run_ps(PS_SWITCH_NEXT)
        refresh_audio()
        render(hwnd)
        return 0
    if msg == WM_RBUTTONUP:
        user32.PostQuitMessage(0)
        return 0
    if msg == WM_DESTROY:
        user32.PostQuitMessage(0)
        return 0
    return user32.DefWindowProcW(hwnd, msg, wp, lp)

def main():
    token = ctypes.c_size_t()
    inp = GdiplusStartupInput(1, None, False, False)
    gdiplus.GdiplusStartup(ctypes.byref(token), ctypes.byref(inp), None)

    hinst = kernel32.GetModuleHandleW(None)
    proc = WNDPROC(wnd_proc)
    wc = WNDCLASSEXW()
    wc.cbSize = ctypes.sizeof(WNDCLASSEXW)
    wc.lpfnWndProc = proc
    wc.hInstance = hinst
    wc.hCursor = user32.LoadCursorW(None, 32649) # IDC_HAND
    wc.lpszClassName = "TaskbarAudioSwitchPy"
    user32.RegisterClassExW(ctypes.byref(wc))

    tray = user32.FindWindowW("Shell_TrayWnd", None)
    hwnd = user32.CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TOOLWINDOW,
        "TaskbarAudioSwitchPy", "",
        WS_CHILD | WS_VISIBLE,
        0, 0, 46, 40,
        tray, None, hinst, None,
    )
    refresh_audio()
    render(hwnd)
    user32.SetTimer(hwnd, 1, 2000, None)

    msg = wintypes.MSG()
    while user32.GetMessageW(ctypes.byref(msg), None, 0, 0) > 0:
        user32.TranslateMessage(ctypes.byref(msg))
        user32.DispatchMessageW(ctypes.byref(msg))

if __name__ == "__main__":
    main()
