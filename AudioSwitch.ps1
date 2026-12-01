Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing

$code = @"
using System;
using System.Collections.Generic;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Text;
using System.Runtime.InteropServices;
using System.Windows.Forms;

namespace TaskbarAudioSwitch {
    [ComImport, Guid("870af99c-171d-4f9e-af0d-e63df40c2bc9")]
    class PolicyConfigClient { }

    [Guid("f8679f50-850a-41cf-9c72-430f290290c8"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IPolicyConfig {
        int GetMixFormat(string pszDeviceName, IntPtr ppFormat);
        int GetDeviceFormat(string pszDeviceName, int bDefault, IntPtr ppFormat);
        int ResetDeviceFormat(string pszDeviceName);
        int SetDeviceFormat(string pszDeviceName, IntPtr pEndpointFormat, IntPtr MixFormat);
        int GetProcessingPeriod(string pszDeviceName, int bDefault, IntPtr pmftDefaultPeriod, IntPtr pmftMinimumPeriod);
        int SetProcessingPeriod(string pszDeviceName, IntPtr pmftPeriod);
        int GetShareMode(string pszDeviceName, IntPtr pMode);
        int SetShareMode(string pszDeviceName, IntPtr mode);
        int GetPropertyValue(string pszDeviceName, int bFxStore, IntPtr key, IntPtr pv);
        int SetPropertyValue(string pszDeviceName, int bFxStore, IntPtr key, IntPtr pv);
        int SetDefaultEndpoint([MarshalAs(UnmanagedType.LPWStr)] string pszDeviceName, int role);
        int SetEndpointVisibility(string pszDeviceName, int bVisible);
    }

    [ComImport, Guid("BCDE0395-E52F-467C-8E3D-C4579291692E")]
    class MMDeviceEnumerator { }

    [Guid("A95664D2-9614-4F35-A746-DE8DB63617E6"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IMMDeviceEnumerator {
        int EnumAudioEndpoints(int dataFlow, int dwStateMask, out IMMDeviceCollection ppDevices);
        int GetDefaultAudioEndpoint(int dataFlow, int role, out IMMDevice ppEndpoint);
        int GetDevice(string pwstrId, out IMMDevice ppDevice);
        int RegisterEndpointNotificationCallback(IntPtr pClient);
        int UnregisterEndpointNotificationCallback(IntPtr pClient);
    }

    [Guid("0BD7A1BE-7A1A-44DB-8397-CC5392387B5E"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IMMDeviceCollection {
        int GetCount(out uint pcDevices);
        int Item(uint nDevice, out IMMDevice ppDevice);
    }

    [Guid("D666063F-1587-4E43-81F1-B948E807363F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IMMDevice {
        int Activate(ref Guid iid, int dwClsCtx, IntPtr pActivationParams, [MarshalAs(UnmanagedType.IUnknown)] out object ppInterface);
        int OpenPropertyStore(int stgmAccess, out IPropertyStore ppProperties);
        int GetId([MarshalAs(UnmanagedType.LPWStr)] out string ppstrId);
        int GetState(out int pdwState);
    }

    [Guid("886d8eeb-8cf2-4446-8d02-cdba1dbdcf99"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IPropertyStore {
        int GetCount(out uint cProps);
        int GetAt(uint iProp, out PROPERTYKEY pkey);
        int GetValue(ref PROPERTYKEY key, out PROPVARIANT pv);
        int SetValue(ref PROPERTYKEY key, ref PROPVARIANT propvar);
        int Commit();
    }

    [StructLayout(LayoutKind.Sequential)]
    struct PROPERTYKEY {
        public Guid fmtid;
        public uint pid;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct PROPVARIANT {
        public ushort vt;
        public ushort wReserved1;
        public ushort wReserved2;
        public ushort wReserved3;
        public IntPtr p;
        public IntPtr p2;
    }

    public static class AudioHelper {
        static PROPERTYKEY PKEY_FriendlyName = new PROPERTYKEY {
            fmtid = new Guid("a45c254e-df1c-4efd-8020-67d146a850e0"),
            pid = 14
        };

        public static void GetCurrent(out string id, out string name) {
            id = "";
            name = "Áudio";
            try {
                var enumerator = (IMMDeviceEnumerator)new MMDeviceEnumerator();
                IMMDevice dev;
                if (enumerator.GetDefaultAudioEndpoint(0, 1, out dev) == 0 && dev != null) {
                    dev.GetId(out id);
                    IPropertyStore store;
                    if (dev.OpenPropertyStore(0, out store) == 0 && store != null) {
                        PROPVARIANT pv;
                        if (store.GetValue(ref PKEY_FriendlyName, out pv) == 0 && pv.vt == 31 && pv.p != IntPtr.Zero) {
                            name = Marshal.PtrToStringUni(pv.p) ?? "Áudio";
                        }
                    }
                }
            } catch { }
        }

        public static void SwitchNext() {
            try {
                var enumerator = (IMMDeviceEnumerator)new MMDeviceEnumerator();
                IMMDeviceCollection col;
                if (enumerator.EnumAudioEndpoints(0, 1, out col) != 0 || col == null) return;
                uint count;
                col.GetCount(out count);
                if (count < 2) return;

                string curId, curName;
                GetCurrent(out curId, out curName);

                var ids = new List<string>();
                for (uint i = 0; i < count; i++) {
                    IMMDevice d;
                    if (col.Item(i, out d) == 0 && d != null) {
                        string did;
                        if (d.GetId(out did) == 0 && !string.IsNullOrEmpty(did)) ids.Add(did);
                    }
                }
                if (ids.Count < 2) return;

                int idx = ids.IndexOf(curId);
                string nextId = ids[(idx + 1) % ids.Count];
                var policy = (IPolicyConfig)new PolicyConfigClient();
                policy.SetDefaultEndpoint(nextId, 0);
                policy.SetDefaultEndpoint(nextId, 1);
                policy.SetDefaultEndpoint(nextId, 2);
            } catch { }
        }
    }

    public class SwitchForm : Form {
        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        static extern IntPtr FindWindow(string cls, string win);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string cls, string win);
        [DllImport("user32.dll")]
        static extern bool GetWindowRect(IntPtr hWnd, out RECT rect);
        [DllImport("user32.dll")]
        static extern bool SetWindowPos(IntPtr hWnd, IntPtr hWndInsertAfter, int X, int Y, int cx, int cy, uint uFlags);

        [StructLayout(LayoutKind.Sequential)]
        public struct RECT { public int Left, Top, Right, Bottom; }

        bool hover = false;
        string devName = "";
        bool isHeadphone = false;
        ToolTip tip = new ToolTip();
        Timer timer = new Timer();

        public SwitchForm() {
            FormBorderStyle = FormBorderStyle.None;
            ShowInTaskbar = false;
            TopMost = true;
            DoubleBuffered = true;
            BackColor = Color.FromArgb(32, 32, 32);
            Width = 54;
            Height = 40;
            Cursor = Cursors.Hand;

            MouseEnter += (s, e) => { hover = true; Invalidate(); };
            MouseLeave += (s, e) => { hover = false; Invalidate(); };
            MouseUp += (s, e) => {
                if (e.Button == MouseButtons.Left) {
                    AudioHelper.SwitchNext();
                    RefreshAudio();
                } else if (e.Button == MouseButtons.Right) {
                    Application.Exit();
                }
            };

            timer.Interval = 1500;
            timer.Tick += (s, e) => { RefreshAudio(); Reposition(); };
            timer.Start();

            RefreshAudio();
            Reposition();
        }

        void RefreshAudio() {
            string id, name;
            AudioHelper.GetCurrent(out id, out name);
            if (name != devName) {
                devName = name;
                string low = name.ToLowerInvariant();
                isHeadphone = low.Contains("head") || low.Contains("fone") || low.Contains("ear") || low.Contains("buds") || low.Contains("airpods") || low.Contains("arctis") || low.Contains("cloud");
                tip.SetToolTip(this, devName + " (clique para alternar, direito para fechar)");
                Invalidate();
            }
        }

        void Reposition() {
            IntPtr tray = FindWindow("Shell_TrayWnd", null);
            IntPtr notify = FindWindowEx(tray, IntPtr.Zero, "TrayNotifyWnd", null);
            RECT tr, nr;
            if (tray != IntPtr.Zero && notify != IntPtr.Zero && GetWindowRect(tray, out tr) && GetWindowRect(notify, out nr)) {
                Height = Math.Max(24, tr.Bottom - tr.Top);
                bool hasTaskbarStatus = System.Diagnostics.Process.GetProcessesByName("taskbar-status").Length > 0;
                int offset = hasTaskbarStatus ? 270 : 4;
                Left = nr.Left - Width - offset;
                Top = tr.Top;
                SetWindowPos(Handle, new IntPtr(-1), Left, Top, Width, Height, 0x0010 | 0x0040);
            }
        }

        protected override void OnPaint(PaintEventArgs e) {
            var g = e.Graphics;
            g.TextRenderingHint = TextRenderingHint.AntiAliasGridFit;
            g.SmoothingMode = SmoothingMode.AntiAlias;

            if (hover) {
                using (var b = new SolidBrush(Color.FromArgb(55, 55, 55))) {
                    g.FillRectangle(b, 2, 4, Width - 4, Height - 8);
                }
            }

            string icon = isHeadphone ? "\uE7F6" : "\uE767";
            string label = isHeadphone ? "Fone" : "Caixa";

            using (var fIcon = new Font("Segoe Fluent Icons", 11f, GraphicsUnit.Point))
            using (var fText = new Font("Segoe UI", 7.5f, GraphicsUnit.Point))
            using (var brush = new SolidBrush(Color.White))
            using (var sf = new StringFormat { Alignment = StringAlignment.Center, LineAlignment = StringAlignment.Center }) {
                g.DrawString(icon, fIcon, brush, new RectangleF(0, 4, Width, Height / 2f), sf);
                g.DrawString(label, fText, brush, new RectangleF(0, Height / 2f - 1, Width, Height / 2f), sf);
            }
        }
    }
}
"@

Add-Type -TypeDefinition $code -ReferencedAssemblies System.Windows.Forms, System.Drawing
[System.Windows.Forms.Application]::EnableVisualStyles()
[System.Windows.Forms.Application]::Run((New-Object TaskbarAudioSwitch.SwitchForm))
