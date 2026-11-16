using System.Diagnostics;
using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Threading;
using Microsoft.Win32;

namespace WinDock;

public partial class MainWindow : Window
{
    private sealed class DockItemEntry
    {
        public string Key { get; init; } = string.Empty;
        public string DisplayName { get; set; } = string.Empty;
        public string? ExePath { get; set; }
        public string Arguments { get; set; } = string.Empty;
        public bool IsStartButton { get; init; }
        public bool IsPinned { get; set; }
        public PinnedApp? PinnedRef { get; set; }
        public List<RunningWindowInfo> Windows { get; set; } = new();

        public Border Container { get; init; } = null!;
        public Image IconImage { get; init; } = null!;
        public Border IndicatorDot { get; init; } = null!;
        public TranslateTransform BounceTransform { get; init; } = null!;

        public double CurrentScale { get; set; } = 1.0;
        public double TargetScale { get; set; } = 1.0;
        public double BouncePhase { get; set; } = -1.0;
    }

    private DockConfig _config = null!;
    private readonly WindowTrackerService _windowTracker = new();
    private AppBarHelper? _appBarHelper;
    private IntPtr _hWnd;

    private readonly List<DockItemEntry> _dockItems = new();
    private Border? _runningSeparator;

    private readonly DispatcherTimer _windowPollTimer = new();
    private readonly DispatcherTimer _clockTimer = new();

    private Point? _lastMousePosInDock;
    private bool _isAutoHidden;
    private double _currentSlideY;
    private double _targetSlideY;
    private string _lastRunningSignature = string.Empty;

    public MainWindow()
    {
        InitializeComponent();
        _config = ConfigService.Load();
    }

    protected override void OnSourceInitialized(EventArgs e)
    {
        base.OnSourceInitialized(e);

        _hWnd = new WindowInteropHelper(this).Handle;

        // Hide WinDock from Alt+Tab switcher by setting WS_EX_TOOLWINDOW
        long exStyle = Win32.GetWindowLong(_hWnd, Win32.GWL_EXSTYLE);
        exStyle |= Win32.WS_EX_TOOLWINDOW;
        exStyle &= ~Win32.WS_EX_APPWINDOW;
        Win32.SetWindowLong(_hWnd, Win32.GWL_EXSTYLE, exStyle);

        _appBarHelper = new AppBarHelper(this);
    }

    private void Window_Loaded(object sender, RoutedEventArgs e)
    {
        BuildDockContextMenu();
        ApplyConfiguration();
        RebuildDockItems();
        UpdateClock();
        PositionDockWindow();

        // 60fps rendering loop for smooth macOS magnification, bounce, and auto-hide slide
        CompositionTarget.Rendering += OnRenderingFrame;

        // Poll open windows every 650ms
        _windowPollTimer.Interval = TimeSpan.FromMilliseconds(650);
        _windowPollTimer.Tick += (_, _) => RefreshRunningWindows();
        _windowPollTimer.Start();

        // Update clock every second
        _clockTimer.Interval = TimeSpan.FromSeconds(1);
        _clockTimer.Tick += (_, _) => UpdateClock();
        _clockTimer.Start();

        SystemParameters.StaticPropertyChanged += (_, args) =>
        {
            if (args.PropertyName == nameof(SystemParameters.WorkArea) ||
                args.PropertyName == nameof(SystemParameters.PrimaryScreenWidth) ||
                args.PropertyName == nameof(SystemParameters.PrimaryScreenHeight))
            {
                PositionDockWindow();
            }
        };
    }

    private void Window_Closing(object? sender, System.ComponentModel.CancelEventArgs e)
    {
        CompositionTarget.Rendering -= OnRenderingFrame;
        _windowPollTimer.Stop();
        _clockTimer.Stop();
        _appBarHelper?.Dispose();
        TaskbarHelper.RestoreTaskbar();
    }

    private void ApplyConfiguration()
    {
        TaskbarHelper.SetTaskbarVisibility(!_config.HideWindowsTaskbar);

        if (_config.ReserveAppBarSpace && !_config.AutoHide)
        {
            double reservedHeight = _config.BaseIconSize + 30;
            _appBarHelper?.Register(reservedHeight);
        }
        else
        {
            _appBarHelper?.Unregister();
        }

        if (!_config.AutoHide)
        {
            _isAutoHidden = false;
            _targetSlideY = 0;
        }
    }

    private void PositionDockWindow()
    {
        double screenWidth = SystemParameters.PrimaryScreenWidth;
        double screenHeight = SystemParameters.PrimaryScreenHeight;

        Width = screenWidth;
        Height = Math.Max(160, _config.BaseIconSize * _config.MagnificationScale + 75);
        Left = 0;
        Top = screenHeight - Height;
    }

    private void BuildDockContextMenu()
    {
        var menu = new ContextMenu();

        var pinNewItem = new MenuItem { Header = "Pin Application (.exe)..." };
        pinNewItem.Click += (_, _) => PromptPinApplication();
        menu.Items.Add(pinNewItem);

        menu.Items.Add(new Separator());

        var autoHideItem = new MenuItem
        {
            Header = "Auto-Hide Dock",
            IsCheckable = true,
            IsChecked = _config.AutoHide
        };
        autoHideItem.Click += (_, _) =>
        {
            _config.AutoHide = autoHideItem.IsChecked;
            ConfigService.Save(_config);
            ApplyConfiguration();
        };
        menu.Items.Add(autoHideItem);

        var appBarItem = new MenuItem
        {
            Header = "Reserve Screen Space (AppBar Mode)",
            IsCheckable = true,
            IsChecked = _config.ReserveAppBarSpace
        };
        appBarItem.Click += (_, _) =>
        {
            _config.ReserveAppBarSpace = appBarItem.IsChecked;
            ConfigService.Save(_config);
            ApplyConfiguration();
        };
        menu.Items.Add(appBarItem);

        var hideTaskbarItem = new MenuItem
        {
            Header = "Hide Windows 10 Taskbar",
            IsCheckable = true,
            IsChecked = _config.HideWindowsTaskbar
        };
        hideTaskbarItem.Click += (_, _) =>
        {
            _config.HideWindowsTaskbar = hideTaskbarItem.IsChecked;
            ConfigService.Save(_config);
            ApplyConfiguration();
        };
        menu.Items.Add(hideTaskbarItem);

        menu.Items.Add(new Separator());

        var settingsItem = new MenuItem { Header = "Dock Preferences..." };
        settingsItem.Click += (_, _) => OpenSettingsDialog();
        menu.Items.Add(settingsItem);

        var taskMgrItem = new MenuItem { Header = "Open Task Manager" };
        taskMgrItem.Click += (_, _) =>
        {
            try
            {
                Process.Start(new ProcessStartInfo("taskmgr.exe") { UseShellExecute = true });
            }
            catch
            {
                // Ignore
            }
        };
        menu.Items.Add(taskMgrItem);

        menu.Items.Add(new Separator());

        var exitItem = new MenuItem { Header = "Exit WinDock" };
        exitItem.Click += (_, _) => Application.Current.Shutdown();
        menu.Items.Add(exitItem);

        menu.Opened += (_, _) =>
        {
            autoHideItem.IsChecked = _config.AutoHide;
            appBarItem.IsChecked = _config.ReserveAppBarSpace;
            hideTaskbarItem.IsChecked = _config.HideWindowsTaskbar;
        };

        DockGlassBorder.ContextMenu = menu;
    }

    private void RebuildDockItems()
    {
        DockIconsPanel.Children.Clear();
        _dockItems.Clear();
        _runningSeparator = null;

        // 1. Windows 10 Start Button
        var startEntry = CreateDockItemVisual(
            key: "__START__",
            displayName: "Start Menu",
            exePath: null,
            iconSource: CreateWindowsStartIcon(),
            isStartButton: true,
            isPinned: true,
            pinnedRef: null);
        _dockItems.Add(startEntry);
        DockIconsPanel.Children.Add(startEntry.Container);

        // 2. Pinned Applications
        foreach (var pinned in _config.PinnedApps)
        {
            var icon = IconExtractor.GetIconForFile(pinned.ExePath);
            var entry = CreateDockItemVisual(
                key: NormalizeAppKey(pinned.ExePath, pinned.Name),
                displayName: pinned.Name,
                exePath: pinned.ExePath,
                iconSource: icon,
                isStartButton: false,
                isPinned: true,
                pinnedRef: pinned);
            entry.Arguments = pinned.Arguments;

            _dockItems.Add(entry);
            DockIconsPanel.Children.Add(entry.Container);
        }

        _lastRunningSignature = string.Empty;
        RefreshRunningWindows(forceUpdate: true);
    }

    private void RefreshRunningWindows(bool forceUpdate = false)
    {
        var openWindows = _windowTracker.GetOpenApplicationWindows(_hWnd);

        // Build signature to avoid unnecessary visual rebuilds when nothing changed
        var sigBuilder = new System.Text.StringBuilder();
        foreach (var w in openWindows)
        {
            sigBuilder.Append(w.Handle).Append(':')
                      .Append(w.IsFocused ? '1' : '0')
                      .Append(w.IsMinimized ? '1' : '0')
                      .Append('|');
        }
        string signature = sigBuilder.ToString();
        if (!forceUpdate && signature == _lastRunningSignature)
            return;

        _lastRunningSignature = signature;

        // Group open windows by normalized executable path (or handle if path unavailable)
        var grouped = new Dictionary<string, List<RunningWindowInfo>>(StringComparer.OrdinalIgnoreCase);
        foreach (var win in openWindows)
        {
            string key = NormalizeAppKey(win.ExePath, $"HWND_{win.Handle}");
            if (!grouped.TryGetValue(key, out var list))
            {
                list = new List<RunningWindowInfo>();
                grouped[key] = list;
            }
            list.Add(win);
        }

        // First assign matching window groups to pinned items
        var matchedKeys = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var item in _dockItems.Where(i => i.IsPinned && !i.IsStartButton))
        {
            if (grouped.TryGetValue(item.Key, out var winList))
            {
                item.Windows = winList;
                matchedKeys.Add(item.Key);
            }
            else
            {
                item.Windows.Clear();
            }
            UpdateIndicatorVisual(item);
        }

        // Remove stale unpinned items that are no longer running
        var unpinnedItems = _dockItems.Where(i => !i.IsPinned).ToList();
        foreach (var stale in unpinnedItems)
        {
            if (!grouped.ContainsKey(stale.Key))
            {
                DockIconsPanel.Children.Remove(stale.Container);
                _dockItems.Remove(stale);
            }
        }

        // Add or update unpinned running apps
        foreach (var kvp in grouped)
        {
            if (matchedKeys.Contains(kvp.Key))
                continue;

            var existing = _dockItems.FirstOrDefault(i => !i.IsPinned && string.Equals(i.Key, kvp.Key, StringComparison.OrdinalIgnoreCase));
            if (existing != null)
            {
                existing.Windows = kvp.Value;
                existing.DisplayName = WindowTrackerService.GetFriendlyAppName(kvp.Value[0].ExePath, kvp.Value[0].Title);
                UpdateIndicatorVisual(existing);
            }
            else
            {
                EnsureRunningSeparatorPresent();
                var firstWin = kvp.Value[0];
                string friendlyName = WindowTrackerService.GetFriendlyAppName(firstWin.ExePath, firstWin.Title);
                var icon = IconExtractor.GetIconForFile(firstWin.ExePath, firstWin.Handle);

                var newEntry = CreateDockItemVisual(
                    key: kvp.Key,
                    displayName: friendlyName,
                    exePath: firstWin.ExePath,
                    iconSource: icon,
                    isStartButton: false,
                    isPinned: false,
                    pinnedRef: null);

                newEntry.Windows = kvp.Value;
                UpdateIndicatorVisual(newEntry);

                _dockItems.Add(newEntry);
                DockIconsPanel.Children.Add(newEntry.Container);
            }
        }

        // Remove separator if no unpinned running apps remain
        if (_dockItems.All(i => i.IsPinned) && _runningSeparator != null)
        {
            DockIconsPanel.Children.Remove(_runningSeparator);
            _runningSeparator = null;
        }
    }

    private void EnsureRunningSeparatorPresent()
    {
        if (_runningSeparator != null)
            return;

        _runningSeparator = new Border
        {
            Width = 1,
            Height = 36,
            Background = new SolidColorBrush(Color.FromArgb(60, 255, 255, 255)),
            Margin = new Thickness(8, 0, 8, 6),
            VerticalAlignment = VerticalAlignment.Bottom
        };
        DockIconsPanel.Children.Add(_runningSeparator);
    }

    private DockItemEntry CreateDockItemVisual(
        string key,
        string displayName,
        string? exePath,
        ImageSource iconSource,
        bool isStartButton,
        bool isPinned,
        PinnedApp? pinnedRef)
    {
        double baseSize = _config.BaseIconSize;

        var bounceTransform = new TranslateTransform(0, 0);

        var iconImage = new Image
        {
            Source = iconSource,
            Width = baseSize,
            Height = baseSize,
            Stretch = Stretch.Uniform,
            HorizontalAlignment = HorizontalAlignment.Center,
            VerticalAlignment = VerticalAlignment.Bottom,
            RenderTransform = bounceTransform
        };
        RenderOptions.SetBitmapScalingMode(iconImage, BitmapScalingMode.HighQuality);

        var indicatorDot = new Border
        {
            Width = 5,
            Height = 4,
            CornerRadius = new CornerRadius(2),
            Background = new SolidColorBrush(Color.FromArgb(210, 255, 255, 255)),
            HorizontalAlignment = HorizontalAlignment.Center,
            VerticalAlignment = VerticalAlignment.Bottom,
            Margin = new Thickness(0, 3, 0, 0),
            Visibility = Visibility.Hidden
        };

        var stack = new StackPanel
        {
            Orientation = Orientation.Vertical,
            VerticalAlignment = VerticalAlignment.Bottom,
            HorizontalAlignment = HorizontalAlignment.Center
        };
        stack.Children.Add(iconImage);
        stack.Children.Add(indicatorDot);

        var container = new Border
        {
            Background = Brushes.Transparent,
            Padding = new Thickness(6, 4, 6, 2),
            Cursor = Cursors.Hand,
            VerticalAlignment = VerticalAlignment.Bottom,
            Child = stack
        };

        var entry = new DockItemEntry
        {
            Key = key,
            DisplayName = displayName,
            ExePath = exePath,
            IsStartButton = isStartButton,
            IsPinned = isPinned,
            PinnedRef = pinnedRef,
            Container = container,
            IconImage = iconImage,
            IndicatorDot = indicatorDot,
            BounceTransform = bounceTransform
        };

        container.MouseEnter += (_, _) => ShowHoverLabel(entry);
        container.MouseLeave += (_, _) => HoverTooltipPill.Visibility = Visibility.Hidden;
        container.MouseLeftButtonUp += (_, e) =>
        {
            OnDockItemClicked(entry);
            e.Handled = true;
        };
        container.MouseRightButtonUp += (_, e) =>
        {
            ShowDockItemContextMenu(entry);
            e.Handled = true;
        };

        return entry;
    }

    private static void UpdateIndicatorVisual(DockItemEntry item)
    {
        if (item.Windows.Count == 0)
        {
            item.IndicatorDot.Visibility = Visibility.Hidden;
            return;
        }

        item.IndicatorDot.Visibility = Visibility.Visible;
        bool anyFocused = item.Windows.Any(w => w.IsFocused);

        if (anyFocused)
        {
            item.IndicatorDot.Width = 14;
            item.IndicatorDot.Height = 4;
            item.IndicatorDot.Background = new SolidColorBrush(Color.FromRgb(96, 165, 250)); // Glowing blue active pill
        }
        else
        {
            item.IndicatorDot.Width = 5;
            item.IndicatorDot.Height = 4;
            item.IndicatorDot.Background = new SolidColorBrush(Color.FromArgb(200, 229, 231, 235));
        }
    }

    private void ShowHoverLabel(DockItemEntry entry)
    {
        string text = entry.DisplayName;
        if (entry.Windows.Count == 1)
        {
            string winTitle = entry.Windows[0].Title;
            if (!string.IsNullOrWhiteSpace(winTitle) && !string.Equals(winTitle, entry.DisplayName, StringComparison.OrdinalIgnoreCase))
            {
                text = winTitle.Length > 48 ? winTitle[..48] + "…" : winTitle;
            }
        }
        else if (entry.Windows.Count > 1)
        {
            text = $"{entry.DisplayName} ({entry.Windows.Count} windows)";
        }

        HoverTooltipText.Text = text;
        HoverTooltipPill.Visibility = Visibility.Visible;
    }

    private void OnDockItemClicked(DockItemEntry entry)
    {
        if (entry.IsStartButton)
        {
            entry.BouncePhase = 0.0;
            TaskbarHelper.ToggleStartMenu();
            return;
        }

        if (entry.Windows.Count > 0)
        {
            _windowTracker.ActivateOrCycleWindows(entry.Key, entry.Windows);
            RefreshRunningWindows(forceUpdate: true);
            return;
        }

        LaunchApplication(entry);
    }

    private void LaunchApplication(DockItemEntry entry)
    {
        if (string.IsNullOrWhiteSpace(entry.ExePath))
            return;

        entry.BouncePhase = 0.0;

        try
        {
            var psi = new ProcessStartInfo
            {
                FileName = entry.ExePath,
                Arguments = entry.Arguments,
                UseShellExecute = true
            };
            Process.Start(psi);
        }
        catch (Exception ex)
        {
            MessageBox.Show(
                $"Could not launch '{entry.DisplayName}':\n{ex.Message}",
                "WinDock",
                MessageBoxButton.OK,
                MessageBoxImage.Warning);
        }
    }

    private void ShowDockItemContextMenu(DockItemEntry entry)
    {
        var menu = new ContextMenu();

        if (entry.IsStartButton)
        {
            var openStart = new MenuItem { Header = "Toggle Windows Start Menu" };
            openStart.Click += (_, _) => TaskbarHelper.ToggleStartMenu();
            menu.Items.Add(openStart);

            var prefs = new MenuItem { Header = "WinDock Preferences..." };
            prefs.Click += (_, _) => OpenSettingsDialog();
            menu.Items.Add(prefs);

            menu.IsOpen = true;
            return;
        }

        // List open windows for quick switching
        if (entry.Windows.Count > 0)
        {
            foreach (var win in entry.Windows)
            {
                string title = win.Title.Length > 45 ? win.Title[..45] + "…" : win.Title;
                var winItem = new MenuItem
                {
                    Header = (win.IsFocused ? "● " : "   ") + title,
                    FontWeight = win.IsFocused ? FontWeights.SemiBold : FontWeights.Normal
                };
                IntPtr targetHwnd = win.Handle;
                winItem.Click += (_, _) => WindowTrackerService.FocusWindow(targetHwnd);
                menu.Items.Add(winItem);
            }
            menu.Items.Add(new Separator());
        }

        if (!string.IsNullOrWhiteSpace(entry.ExePath) && File.Exists(entry.ExePath))
        {
            var launchItem = new MenuItem
            {
                Header = entry.Windows.Count > 0 ? "New Window" : $"Open {entry.DisplayName}"
            };
            launchItem.Click += (_, _) => LaunchApplication(entry);
            menu.Items.Add(launchItem);
        }

        if (entry.IsPinned && entry.PinnedRef != null)
        {
            int idx = _config.PinnedApps.IndexOf(entry.PinnedRef);
            if (idx > 0)
            {
                var moveLeft = new MenuItem { Header = "Move Left in Dock" };
                moveLeft.Click += (_, _) => MovePinnedApp(entry.PinnedRef, -1);
                menu.Items.Add(moveLeft);
            }

            if (idx >= 0 && idx < _config.PinnedApps.Count - 1)
            {
                var moveRight = new MenuItem { Header = "Move Right in Dock" };
                moveRight.Click += (_, _) => MovePinnedApp(entry.PinnedRef, +1);
                menu.Items.Add(moveRight);
            }

            var unpinItem = new MenuItem { Header = "Unpin from Dock" };
            unpinItem.Click += (_, _) =>
            {
                _config.PinnedApps.Remove(entry.PinnedRef);
                ConfigService.Save(_config);
                RebuildDockItems();
            };
            menu.Items.Add(unpinItem);
        }
        else if (!string.IsNullOrWhiteSpace(entry.ExePath) && File.Exists(entry.ExePath))
        {
            var pinItem = new MenuItem { Header = "Pin to Dock" };
            pinItem.Click += (_, _) =>
            {
                PinExecutable(entry.ExePath, entry.DisplayName);
            };
            menu.Items.Add(pinItem);
        }

        if (entry.Windows.Count > 0)
        {
            menu.Items.Add(new Separator());

            bool anyMinimized = entry.Windows.Any(w => w.IsMinimized);
            if (anyMinimized)
            {
                var restoreItem = new MenuItem { Header = "Restore Window(s)" };
                restoreItem.Click += (_, _) => WindowTrackerService.RestoreWindows(entry.Windows);
                menu.Items.Add(restoreItem);
            }

            var minimizeItem = new MenuItem { Header = "Minimize Window(s)" };
            minimizeItem.Click += (_, _) => WindowTrackerService.MinimizeWindows(entry.Windows);
            menu.Items.Add(minimizeItem);

            var closeItem = new MenuItem
            {
                Header = entry.Windows.Count > 1 ? $"Close All ({entry.Windows.Count}) Windows" : "Close Window"
            };
            closeItem.Click += (_, _) => WindowTrackerService.CloseWindows(entry.Windows);
            menu.Items.Add(closeItem);
        }

        menu.IsOpen = true;
    }

    private void MovePinnedApp(PinnedApp app, int direction)
    {
        int oldIndex = _config.PinnedApps.IndexOf(app);
        int newIndex = oldIndex + direction;
        if (oldIndex < 0 || newIndex < 0 || newIndex >= _config.PinnedApps.Count)
            return;

        _config.PinnedApps.RemoveAt(oldIndex);
        _config.PinnedApps.Insert(newIndex, app);
        ConfigService.Save(_config);
        RebuildDockItems();
    }

    private void PinExecutable(string exePath, string? customName = null)
    {
        if (string.IsNullOrWhiteSpace(exePath) || !File.Exists(exePath))
            return;

        if (_config.PinnedApps.Any(p => string.Equals(p.ExePath, exePath, StringComparison.OrdinalIgnoreCase)))
            return;

        string name = !string.IsNullOrWhiteSpace(customName)
            ? customName
            : WindowTrackerService.GetFriendlyAppName(exePath, Path.GetFileNameWithoutExtension(exePath));

        _config.PinnedApps.Add(new PinnedApp
        {
            Name = name,
            ExePath = exePath
        });

        ConfigService.Save(_config);
        RebuildDockItems();
    }

    private void PromptPinApplication()
    {
        var dialog = new OpenFileDialog
        {
            Title = "Select Application to Pin to WinDock",
            Filter = "Applications (*.exe)|*.exe|All Files (*.*)|*.*",
            CheckFileExists = true
        };

        if (dialog.ShowDialog(this) == true)
        {
            PinExecutable(dialog.FileName);
        }
    }

    private void Window_DragEnter(object sender, DragEventArgs e)
    {
        if (e.Data.GetDataPresent(DataFormats.FileDrop))
        {
            e.Effects = DragDropEffects.Copy;
        }
        else
        {
            e.Effects = DragDropEffects.None;
        }
        e.Handled = true;
    }

    private void Window_Drop(object sender, DragEventArgs e)
    {
        if (!e.Data.GetDataPresent(DataFormats.FileDrop))
            return;

        if (e.Data.GetData(DataFormats.FileDrop) is string[] files)
        {
            foreach (string file in files)
            {
                if (File.Exists(file))
                {
                    PinExecutable(file);
                }
            }
        }
    }

    private void DockGlassBorder_MouseMove(object sender, MouseEventArgs e)
    {
        _lastMousePosInDock = e.GetPosition(DockIconsPanel);
    }

    private void DockGlassBorder_MouseLeave(object sender, MouseEventArgs e)
    {
        _lastMousePosInDock = null;
        HoverTooltipPill.Visibility = Visibility.Hidden;
    }

    private void OnRenderingFrame(object? sender, EventArgs e)
    {
        double baseSize = _config.BaseIconSize;
        double maxScale = _config.EnableMagnification ? _config.MagnificationScale : 1.0;
        double effectRadius = baseSize * 2.55;

        // 1. Update each icon's target scale based on parabolic/cosine distance from cursor
        foreach (var item in _dockItems)
        {
            if (_lastMousePosInDock.HasValue && _config.EnableMagnification)
            {
                Point itemOrigin = item.Container.TranslatePoint(new Point(item.Container.ActualWidth / 2.0, 0), DockIconsPanel);
                double distance = Math.Abs(_lastMousePosInDock.Value.X - itemOrigin.X);

                if (distance < effectRadius)
                {
                    double normalized = distance / effectRadius; // 0..1
                    double curve = 0.5 * (1.0 + Math.Cos(normalized * Math.PI)); // Smooth bell curve
                    item.TargetScale = 1.0 + (maxScale - 1.0) * curve;
                }
                else
                {
                    item.TargetScale = 1.0;
                }
            }
            else
            {
                item.TargetScale = 1.0;
            }

                double prevScale = item.CurrentScale;
                item.CurrentScale += (item.TargetScale - item.CurrentScale) * 0.28;
                if (Math.Abs(item.CurrentScale - item.TargetScale) < 0.002)
                {
                    item.CurrentScale = item.TargetScale;
                }

                if (Math.Abs(item.CurrentScale - prevScale) > 0.0005)
                {
                    double scaledSize = baseSize * item.CurrentScale;
                    item.IconImage.Width = scaledSize;
                    item.IconImage.Height = scaledSize;
                }

                // Launch bounce animation
                if (item.BouncePhase >= 0.0)
                {
                    item.BouncePhase += 0.11;
                    if (item.BouncePhase >= Math.PI * 2.0)
                    {
                        item.BouncePhase = -1.0;
                        item.BounceTransform.Y = 0.0;
                    }
                    else
                    {
                        item.BounceTransform.Y = -Math.Abs(Math.Sin(item.BouncePhase)) * 18.0;
                    }
                }
            }

            // 2. Auto-hide cursor edge detection and smooth vertical slide
            UpdateAutoHideState();
        }

        private void UpdateAutoHideState()
        {
            if (!_config.AutoHide)
            {
                _targetSlideY = 0;
            }
            else if (Win32.GetCursorPos(out var pt))
            {
                var dpi = VisualTreeHelper.GetDpi(this);
                double cursorY = pt.Y / dpi.DpiScaleY;

                double screenHeight = SystemParameters.PrimaryScreenHeight;
                bool nearBottomEdge = cursorY >= screenHeight - 6;
                bool overDock = DockGlassBorder.IsMouseOver;

                if (nearBottomEdge || overDock)
                {
                    _isAutoHidden = false;
                }
                else if (cursorY < screenHeight - (DockGlassBorder.ActualHeight + 28))
                {
                    _isAutoHidden = true;
                }

                _targetSlideY = _isAutoHidden ? (DockGlassBorder.ActualHeight + 20) : 0;
            }

            double prevSlideY = _currentSlideY;
            _currentSlideY += (_targetSlideY - _currentSlideY) * 0.22;
            if (Math.Abs(_currentSlideY - _targetSlideY) < 0.2)
            {
                _currentSlideY = _targetSlideY;
            }

            if (Math.Abs(_currentSlideY - prevSlideY) > 0.05)
            {
                DockSlideTransform.Y = _currentSlideY;
            }
        }

    private void UpdateClock()
    {
        DateTime now = DateTime.Now;
        ClockTimeText.Text = now.ToString("HH:mm");
        ClockDateText.Text = now.ToString("ddd, MMM d");
    }

    private void ClockWidget_MouseLeftButtonUp(object sender, MouseButtonEventArgs e)
    {
        try
        {
            Process.Start(new ProcessStartInfo("ms-settings:dateandtime") { UseShellExecute = true });
        }
        catch
        {
            // Ignore
        }
    }

    private void SettingsDockButton_MouseLeftButtonUp(object sender, MouseButtonEventArgs e)
    {
        OpenSettingsDialog();
    }

    private void OpenSettingsDialog()
    {
        var dialog = new SettingsWindow(_config)
        {
            Owner = this
        };

        if (dialog.ShowDialog() == true)
        {
            if (dialog.ResetPinnedRequested)
            {
                var defaults = ConfigService.CreateDefaultConfig();
                _config.PinnedApps = defaults.PinnedApps;
            }

            ConfigService.Save(_config);
            ApplyConfiguration();
            PositionDockWindow();
            RebuildDockItems();
        }
    }

    private static string NormalizeAppKey(string? exePath, string fallback)
    {
        return !string.IsNullOrWhiteSpace(exePath)
            ? exePath.Trim().ToLowerInvariant()
            : fallback.Trim().ToLowerInvariant();
    }

    private static ImageSource CreateWindowsStartIcon()
    {
        var group = new DrawingGroup();
        using (var ctx = group.Open())
        {
            // Rounded dark-blue glass tile
            var bgBrush = new LinearGradientBrush(
                Color.FromRgb(37, 99, 235),
                Color.FromRgb(29, 78, 216),
                new Point(0, 0),
                new Point(1, 1));

            ctx.DrawRoundedRectangle(
                bgBrush,
                new Pen(new SolidColorBrush(Color.FromArgb(120, 255, 255, 255)), 1.5),
                new Rect(2, 2, 60, 60),
                14,
                14);

            // Crisp 4-pane Windows logo inside
            var paneBrush = Brushes.White;
            ctx.DrawRoundedRectangle(paneBrush, null, new Rect(15, 15, 14, 14), 2, 2);
            ctx.DrawRoundedRectangle(paneBrush, null, new Rect(33, 15, 14, 14), 2, 2);
            ctx.DrawRoundedRectangle(paneBrush, null, new Rect(15, 33, 14, 14), 2, 2);
            ctx.DrawRoundedRectangle(paneBrush, null, new Rect(33, 33, 14, 14), 2, 2);
        }

        var img = new DrawingImage(group);
        img.Freeze();
        return img;
    }
}
