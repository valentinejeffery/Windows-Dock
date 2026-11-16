using System.Threading;
using System.Windows;

namespace WinDock;

public partial class App : Application
{
    private Mutex? _singleInstanceMutex;

    protected override void OnStartup(StartupEventArgs e)
    {
        _singleInstanceMutex = new Mutex(true, "WinDock_SingleInstance_Mutex_v1", out bool createdNew);
        if (!createdNew)
        {
            Shutdown();
            return;
        }

        AppDomain.CurrentDomain.UnhandledException += (_, _) =>
        {
            TaskbarHelper.RestoreTaskbar();
        };

        DispatcherUnhandledException += (_, args) =>
        {
            TaskbarHelper.RestoreTaskbar();
            args.Handled = true;
        };

        base.OnStartup(e);
    }

    protected override void OnExit(ExitEventArgs e)
    {
        // Always restore the native Windows 10 taskbar on exit
        TaskbarHelper.RestoreTaskbar();

        if (_singleInstanceMutex != null)
        {
            try
            {
                _singleInstanceMutex.ReleaseMutex();
                _singleInstanceMutex.Dispose();
            }
            catch
            {
                // Ignore mutex release errors
            }
        }

        base.OnExit(e);
    }
}
