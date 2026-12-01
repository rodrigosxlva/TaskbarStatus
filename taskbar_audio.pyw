import ctypes
from ctypes import wintypes
import subprocess
import tkinter as tk

user32 = ctypes.windll.user32

class RECT(ctypes.Structure):
    _fields_ = [
        ("left", ctypes.c_long),
        ("top", ctypes.c_long),
        ("right", ctypes.c_long),
        ("bottom", ctypes.c_long),
    ]

# PowerShell one-liner helper for Core Audio (fast, no external Python packages needed)
PS_GET_CURRENT = r"""
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
[ComImport, Guid("BCDE0395-E52F-467C-8E3D-C4579291692E")] class MMDeviceEnumerator {}
[Guid("A95664D2-9614-4F35-A746-DE8DB63617E6"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IMMDeviceEnumerator {
    int EnumAudioEndpoints(int f, int s, out IntPtr d);
    int GetDefaultAudioEndpoint(int f, int r, out IMMDevice d);
}
[Guid("D666063F-1587-4E43-81F1-B948E807363F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IMMDevice {
    int Activate(ref Guid iid, int c, IntPtr p, out IntPtr i);
    int OpenPropertyStore(int a, out IPropertyStore s);
    int GetId([MarshalAs(UnmanagedType.LPWStr)] out string id);
}
[Guid("886d8eeb-8cf2-4446-8d02-cdba1dbdcf99"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IPropertyStore {
    int GetCount(out uint c);
    int GetAt(uint i, out PROPERTYKEY k);
    int GetValue(ref PROPERTYKEY k, out PROPVARIANT v);
}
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
interface IMMDeviceEnumerator {
    int EnumAudioEndpoints(int f, int s, out IMMDeviceCollection d);
    int GetDefaultAudioEndpoint(int f, int r, out IMMDevice d);
}
[Guid("0BD7A1BE-7A1A-44DB-8397-CC5392387B5E"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IMMDeviceCollection {
    int GetCount(out uint c);
    int Item(uint i, out IMMDevice d);
}
[Guid("D666063F-1587-4E43-81F1-B948E807363F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IMMDevice {
    int Activate(ref Guid iid, int c, IntPtr p, out IntPtr i);
    int OpenPropertyStore(int a, out IntPtr s);
    int GetId([MarshalAs(UnmanagedType.LPWStr)] out string id);
}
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

CREATE_NO_WINDOW = 0x08000000

def run_ps(script: str) -> str:
    try:
        res = subprocess.run(
            ["powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", script],
            capture_output=True,
            text=True,
            creationflags=CREATE_NO_WINDOW,
            timeout=5,
        )
        return res.stdout.strip()
    except Exception:
        return ""

class TaskbarAudioApp:
    def __init__(self):
        self.root = tk.Tk()
        self.root.overrideredirect(True)
        self.root.configure(bg="#202020")
        self.root.attributes("-topmost", True)

        self.btn = tk.Label(
            self.root,
            text="🔊\nSom",
            fg="#FFFFFF",
            bg="#202020",
            font=("Segoe UI", 8),
            cursor="hand2",
            padx=6,
            pady=2,
        )
        self.btn.pack(fill=tk.BOTH, expand=True)
        self.btn.bind("<Enter>", lambda e: self.btn.configure(bg="#383838"))
        self.btn.bind("<Leave>", lambda e: self.btn.configure(bg="#202020"))
        self.btn.bind("<Button-1>", self.on_switch)
        self.btn.bind("<Button-3>", lambda e: self.root.destroy())

        self.attached = False
        self.refresh_audio()
        self.reposition()
        self.root.mainloop()

    def on_switch(self, _event=None):
        run_ps(PS_SWITCH_NEXT)
        self.refresh_audio()

    def refresh_audio(self):
        name = run_ps(PS_GET_CURRENT).lower()
        is_hp = any(k in name for k in ("head", "fone", "ear", "buds", "airpods", "arctis", "cloud"))
        self.btn.configure(text="🎧\nFone" if is_hp else "🔊\nCaixa")
        self.root.after(2000, self.refresh_audio)

    def reposition(self):
        tray = user32.FindWindowW("Shell_TrayWnd", None)
        notify = user32.FindWindowExW(tray, None, "TrayNotifyWnd", None)
        if tray and notify:
            tr = RECT()
            nr = RECT()
            user32.GetWindowRect(tray, ctypes.byref(tr))
            user32.GetWindowRect(notify, ctypes.byref(nr))
            h = max(28, tr.bottom - tr.top)
            w = 48
            if not self.attached:
                self.root.update_idletasks()
                hwnd = self.root.winfo_id()
                style = user32.GetWindowLongW(hwnd, -16)
                user32.SetWindowLongW(hwnd, -16, (style & ~0x80000000) | 0x40000000)
                user32.SetParent(hwnd, tray)
                self.attached = True
            # Position relative to Shell_TrayWnd client area using SetWindowPos
            x = max(0, (nr.left - tr.left) - w - 270)
            user32.SetWindowPos(self.root.winfo_id(), 0, x, 0, w, h, 0x0004 | 0x0010 | 0x0040)
        self.root.after(1500, self.reposition)

if __name__ == "__main__":
    TaskbarAudioApp()
