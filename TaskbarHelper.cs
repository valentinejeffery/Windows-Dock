namespace WinDock;

public static class TaskbarHelper
{
    private const string PrimaryTaskbarClass = "Shell_TrayWnd";
    private const string SecondaryTaskbarClass = "Shell_SecondaryTrayWnd";

    public static void SetTaskbarVisibility(bool visible)
    {
        int cmd = visible ? Win32.SW_SHOW : Win32.SW_HIDE;

        IntPtr primary = Win32.FindWindow(PrimaryTaskbarClass, null);
        if (primary != IntPtr.Zero)
        {
            Win32.ShowWindow(primary, cmd);
        }

        IntPtr secondary = IntPtr.Zero;
        while ((secondary = Win32.FindWindowEx(IntPtr.Zero, secondary, SecondaryTaskbarClass, null)) != IntPtr.Zero)
        {
            Win32.ShowWindow(secondary, cmd);
        }
    }

    public static void RestoreTaskbar()
    {
        SetTaskbarVisibility(true);
    }

    public static void ToggleStartMenu()
    {
        // Send standard Shell SC_TASKLIST system command to open the native Windows 10 Start Menu
        // without using keyboard-injection APIs (avoids antivirus heuristic warnings)
        IntPtr trayHwnd = Win32.FindWindow(PrimaryTaskbarClass, null);
        if (trayHwnd != IntPtr.Zero)
        {
            Win32.PostMessage(trayHwnd, Win32.WM_SYSCOMMAND, new IntPtr(Win32.SC_TASKLIST), IntPtr.Zero);
        }
    }
}
