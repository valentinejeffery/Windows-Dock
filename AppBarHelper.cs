using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Interop;
using System.Windows.Media;

namespace WinDock;

public class AppBarHelper : IDisposable
{
    private readonly Window _window;
    private IntPtr _hWnd;
    private uint _callbackMessageId;
    private bool _isRegistered;
    private int _reservedHeightPx = 76;
    private HwndSource? _hwndSource;

    public bool IsRegistered => _isRegistered;

    public AppBarHelper(Window window)
    {
        _window = window;
    }

    public void Register(double reservedHeightDip)
    {
        _hWnd = new WindowInteropHelper(_window).Handle;
        if (_hWnd == IntPtr.Zero)
            return;

        var dpi = VisualTreeHelper.GetDpi(_window);
        _reservedHeightPx = Math.Max(48, (int)Math.Round(reservedHeightDip * dpi.DpiScaleY));

        if (!_isRegistered)
        {
            _callbackMessageId = Win32.RegisterWindowMessage("WinDock_AppBarCallbackMessage");
            var abd = CreateAppBarData();
            abd.uCallbackMessage = _callbackMessageId;

            Win32.SHAppBarMessage(Win32.ABM_NEW, ref abd);
            _isRegistered = true;

            _hwndSource = HwndSource.FromHwnd(_hWnd);
            _hwndSource?.AddHook(WndProc);
        }

        UpdateAppBarPosition();
    }

    public void Unregister()
    {
        if (!_isRegistered || _hWnd == IntPtr.Zero)
            return;

        if (_hwndSource != null)
        {
            _hwndSource.RemoveHook(WndProc);
            _hwndSource = null;
        }

        var abd = CreateAppBarData();
        Win32.SHAppBarMessage(Win32.ABM_REMOVE, ref abd);
        _isRegistered = false;
    }

    public void UpdateAppBarPosition()
    {
        if (!_isRegistered || _hWnd == IntPtr.Zero)
            return;

        var dpi = VisualTreeHelper.GetDpi(_window);
        int screenWidthPx = (int)Math.Round(SystemParameters.PrimaryScreenWidth * dpi.DpiScaleX);
        int screenHeightPx = (int)Math.Round(SystemParameters.PrimaryScreenHeight * dpi.DpiScaleY);

        var abd = CreateAppBarData();
        abd.uEdge = Win32.ABE_BOTTOM;
        abd.rc.Left = 0;
        abd.rc.Right = screenWidthPx;
        abd.rc.Bottom = screenHeightPx;
        abd.rc.Top = screenHeightPx - _reservedHeightPx;

        Win32.SHAppBarMessage(Win32.ABM_QUERYPOS, ref abd);
        abd.rc.Top = abd.rc.Bottom - _reservedHeightPx;
        Win32.SHAppBarMessage(Win32.ABM_SETPOS, ref abd);
    }

    private IntPtr WndProc(IntPtr hwnd, int msg, IntPtr wParam, IntPtr lParam, ref bool handled)
    {
        if (_isRegistered && _callbackMessageId != 0 && msg == (int)_callbackMessageId)
        {
            int notification = wParam.ToInt32();
            if (notification == Win32.ABN_POSCHANGED)
            {
                UpdateAppBarPosition();
            }
        }
        return IntPtr.Zero;
    }

    private Win32.APPBARDATA CreateAppBarData()
    {
        return new Win32.APPBARDATA
        {
            cbSize = Marshal.SizeOf<Win32.APPBARDATA>(),
            hWnd = _hWnd
        };
    }

    public void Dispose()
    {
        Unregister();
    }
}
