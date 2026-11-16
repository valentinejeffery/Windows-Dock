# WinDock — macOS X Style Dock for Windows 10

**WinDock** is a native C# / WPF (`.NET 8`) macOS X-style floating glass dock designed to replace or complement the Windows 10 taskbar with zero external NuGet dependencies.

## Features

- **macOS X 60fps Hover Magnification**: Smooth parabolic bell-curve icon magnification driven by `CompositionTarget.Rendering` at 60fps, complete with launch bounce animations and floating hover title pills.
- **Pinned Application Launcher**:
  - Pre-configured with common Windows 10 utilities (File Explorer, Microsoft Edge, PowerShell, Command Prompt, Notepad, Calculator, Task Manager).
  - **Drag-and-drop** any `.exe` file directly onto the dock to pin it.
  - Right-click any icon to **Pin / Unpin**, **Move Left / Move Right**, or **Open a New Window**.
- **Live Running Window Switcher**:
  - Enumerates top-level desktop windows via `EnumWindows` and filters out cloaked UWP background windows (`DWMWA_CLOAKED`) and tool windows.
  - Displays indicator dots beneath running apps (glowing blue pill for the currently focused window, subtle silver dot for background windows).
  - Click a running app to focus, minimize, or cycle through multiple open windows of the same application.
  - Right-click any running app to jump directly to a specific window, minimize/restore, or close all windows.
- **Windows 10 Taskbar & Desktop Integration**:
  - **Start Button**: Opens the native Windows 10 Start Menu (`VK_LWIN`).
  - **Live Clock & Date Widget**: Displays current time and date; click to open Windows Date & Time settings.
  - **AppBar Space Reservation (`SHAppBarMessage`)**: Reserves bottom screen work area so maximized Windows 10 applications sit cleanly above the dock.
  - **Auto-Hide Mode**: Smoothly slides the dock off-screen when not in use and reveals it when the mouse approaches the bottom screen edge.
  - **Optional Windows 10 Taskbar Hiding**: Hides `Shell_TrayWnd` & `Shell_SecondaryTrayWnd` while running and **automatically restores** the native Windows 10 taskbar on exit or crash (`App.xaml.cs`).
  - **Per-Monitor V2 High-DPI Aware**: Crisp icons and typography across 100%, 125%, 150%, and 200% Windows 10 display scaling.

---

## Project Structure

| File | Description |
| :--- | :--- |
| `WinDock.csproj` | .NET 8 WPF project (`net8.0-windows`) with zero external NuGet dependencies |
| `app.manifest` | `PerMonitorV2` DPI awareness manifest for sharp icons on Windows 10 displays |
| `Win32.cs` | P/Invoke declarations for `SHAppBarMessage`, `EnumWindows`, `DwmGetWindowAttribute` (`DWMWA_CLOAKED`), `SHGetFileInfo`, `ExtractIconEx`, and taskbar/Start menu control |
| `MainWindow.xaml` / `.cs` | Floating glass dock UI, 60fps magnification, drag-and-drop pinning, window switcher, Start button, and live clock |
| `SettingsWindow.xaml` / `.cs` | Preferences dialog for auto-hide, AppBar mode, taskbar visibility, magnification zoom, and base icon size |
| `AppBarHelper.cs` | Registers and updates desktop work-area space reservation via `SHAppBarMessage` |
| `WindowTrackerService.cs` | Tracks open desktop windows, focus/minimized state, and multi-window cycling |
| `IconExtractor.cs` | Extracts and caches high-DPI application icons from `.exe` files and window handles |
| `ConfigService.cs` | Persists user settings and pinned apps to `%AppData%\WinDock\config.json` |
| `TaskbarHelper.cs` | Controls native Windows 10 taskbar visibility and triggers the Start menu |
| `App.xaml` / `.cs` | Single-instance guard and crash/exit safety handler that guarantees Windows 10 taskbar restoration |

---

## Building & Publishing on Windows 10

### Prerequisites
- [.NET 8 SDK](https://dotnet.microsoft.com/download/dotnet/8.0) on Windows 10/11 (or download the pre-built artifact from **GitHub Actions**).

### Run in Development
```powershell
dotnet run -c Release
```

### Publish Standalone Single-File Executable (`WinDock.exe`)
To produce a self-contained single-file `.exe` that runs on any Windows 10 x64 PC without requiring .NET to be installed:

```powershell
dotnet publish -c Release -r win-x64 --self-contained true `
  -p:PublishSingleFile=true `
  -p:IncludeNativeLibrariesForSelfExtract=true `
  -o ./publish
```

The standalone executable will be generated at `./publish/WinDock.exe`.

---

## Run Automatically on Windows 10 Startup

1. Press **`Win + R`**, type `shell:startup`, and press **Enter** to open your Windows Startup folder.
2. Right-click inside the Startup folder and select **New -> Shortcut**.
3. Browse to your published `WinDock.exe` and finish creating the shortcut.
4. `WinDock` will now launch automatically whenever you sign in to Windows 10.
