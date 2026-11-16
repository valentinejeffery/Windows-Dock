using System.Diagnostics;
using System.IO;
using System.Text;

namespace WinDock;

public class RunningWindowInfo
{
    public IntPtr Handle { get; set; }
    public string Title { get; set; } = string.Empty;
    public string ExePath { get; set; } = string.Empty;
    public uint ProcessId { get; set; }
    public bool IsFocused { get; set; }
    public bool IsMinimized { get; set; }
}

public class WindowTrackerService
{
    private readonly int _currentProcessId = Environment.ProcessId;
    private readonly Dictionary<string, int> _cycleIndexByKey = new(StringComparer.OrdinalIgnoreCase);
    private readonly Dictionary<uint, string> _exePathByPid = new();

    public List<RunningWindowInfo> GetOpenApplicationWindows(IntPtr dockHwnd)
    {
        var windows = new List<RunningWindowInfo>();
        var activePids = new HashSet<uint>();
        IntPtr foregroundHwnd = Win32.GetForegroundWindow();

        Win32.EnumWindows((hWnd, lParam) =>
        {
            if (hWnd == dockHwnd)
                return true;

            if (!IsTaskbarEligibleWindow(hWnd))
                return true;

            int length = Win32.GetWindowTextLength(hWnd);
            if (length <= 0)
                return true;

            var sb = new StringBuilder(length + 1);
            Win32.GetWindowText(hWnd, sb, sb.Capacity);
            string title = sb.ToString().Trim();
            if (string.IsNullOrEmpty(title))
                return true;

            // Ignore Program Manager / Desktop shell window
            if (string.Equals(title, "Program Manager", StringComparison.OrdinalIgnoreCase))
                return true;

            Win32.GetWindowThreadProcessId(hWnd, out uint pid);
            if (pid == 0 || pid == (uint)_currentProcessId)
                return true;

            activePids.Add(pid);
            if (!_exePathByPid.TryGetValue(pid, out string? exePath))
            {
                exePath = Win32.GetProcessExecutablePath(pid) ?? string.Empty;
                _exePathByPid[pid] = exePath;
            }

            windows.Add(new RunningWindowInfo
            {
                Handle = hWnd,
                Title = title,
                ExePath = exePath,
                ProcessId = pid,
                IsFocused = hWnd == foregroundHwnd,
                IsMinimized = Win32.IsIconic(hWnd)
            });

            return true;
        }, IntPtr.Zero);

        // Prune exited PIDs from cache
        if (_exePathByPid.Count > 128)
        {
            var stalePids = _exePathByPid.Keys.Where(p => !activePids.Contains(p)).ToList();
            foreach (uint stale in stalePids)
            {
                _exePathByPid.Remove(stale);
            }
        }

        return windows;
    }

    private static bool IsTaskbarEligibleWindow(IntPtr hWnd)
    {
        if (!Win32.IsWindowVisible(hWnd))
            return false;

        long exStyle = Win32.GetWindowLong(hWnd, Win32.GWL_EXSTYLE);
        bool isAppWindow = (exStyle & Win32.WS_EX_APPWINDOW) != 0;
        bool isToolWindow = (exStyle & Win32.WS_EX_TOOLWINDOW) != 0;

        if (isToolWindow && !isAppWindow)
            return false;

        IntPtr owner = Win32.GetWindow(hWnd, Win32.GW_OWNER);
        if (owner != IntPtr.Zero && !isAppWindow)
            return false;

        // Filter out cloaked UWP / virtual desktop hidden windows on Windows 10
        if (Win32.DwmGetWindowAttribute(hWnd, Win32.DWMWA_CLOAKED, out int cloaked, sizeof(int)) == 0 && cloaked != 0)
            return false;

        return true;
    }

    public void ActivateOrCycleWindows(string appKey, IReadOnlyList<RunningWindowInfo> windows)
    {
        if (windows.Count == 0)
            return;

        if (windows.Count == 1)
        {
            var win = windows[0];
            if (win.IsMinimized)
            {
                Win32.ShowWindowAsync(win.Handle, Win32.SW_RESTORE);
                Win32.SetForegroundWindow(win.Handle);
            }
            else if (win.IsFocused)
            {
                Win32.ShowWindowAsync(win.Handle, Win32.SW_MINIMIZE);
            }
            else
            {
                Win32.SetForegroundWindow(win.Handle);
            }
            return;
        }

        // Multiple windows: cycle through them on click
        if (!_cycleIndexByKey.TryGetValue(appKey, out int idx))
        {
            idx = 0;
        }
        else
        {
            idx = (idx + 1) % windows.Count;
        }

        _cycleIndexByKey[appKey] = idx;
        var target = windows[idx];

        if (target.IsMinimized)
        {
            Win32.ShowWindowAsync(target.Handle, Win32.SW_RESTORE);
        }
        Win32.SetForegroundWindow(target.Handle);
    }

    public static void FocusWindow(IntPtr hWnd)
    {
        if (Win32.IsIconic(hWnd))
        {
            Win32.ShowWindowAsync(hWnd, Win32.SW_RESTORE);
        }
        Win32.SetForegroundWindow(hWnd);
    }

    public static void MinimizeWindows(IEnumerable<RunningWindowInfo> windows)
    {
        foreach (var w in windows)
        {
            Win32.ShowWindowAsync(w.Handle, Win32.SW_MINIMIZE);
        }
    }

    public static void RestoreWindows(IEnumerable<RunningWindowInfo> windows)
    {
        foreach (var w in windows)
        {
            if (Win32.IsIconic(w.Handle))
            {
                Win32.ShowWindowAsync(w.Handle, Win32.SW_RESTORE);
            }
        }
    }

    public static void CloseWindows(IEnumerable<RunningWindowInfo> windows)
    {
        foreach (var w in windows)
        {
            Win32.PostMessage(w.Handle, Win32.WM_CLOSE, IntPtr.Zero, IntPtr.Zero);
        }
    }

    public static string GetFriendlyAppName(string? exePath, string fallbackTitle)
    {
        if (!string.IsNullOrWhiteSpace(exePath) && File.Exists(exePath))
        {
            try
            {
                var info = FileVersionInfo.GetVersionInfo(exePath);
                if (!string.IsNullOrWhiteSpace(info.FileDescription))
                    return info.FileDescription.Trim();
            }
            catch
            {
                // Ignore
            }

            return Path.GetFileNameWithoutExtension(exePath);
        }

        return string.IsNullOrWhiteSpace(fallbackTitle) ? "Application" : fallbackTitle;
    }
}
