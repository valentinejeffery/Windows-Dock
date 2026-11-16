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
        // Simulate pressing and releasing the Left Windows key to open the native Windows 10 Start Menu
        Win32.keybd_event(Win32.VK_LWIN, 0, Win32.KEYEVENTF_EXTENDEDKEY, UIntPtr.Zero);
        Win32.keybd_event(Win32.VK_LWIN, 0, Win32.KEYEVENTF_EXTENDEDKEY | Win32.KEYEVENTF_KEYUP, UIntPtr.Zero);
    }
}
