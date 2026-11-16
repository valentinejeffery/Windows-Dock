using System.Collections.Concurrent;
using System.IO;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Imaging;

namespace WinDock;

public static class IconExtractor
{
    private static readonly ConcurrentDictionary<string, ImageSource> IconCache = new(StringComparer.OrdinalIgnoreCase);

    public static ImageSource GetIconForFile(string? filePath, IntPtr fallbackHwnd = default)
    {
        if (!string.IsNullOrWhiteSpace(filePath) && IconCache.TryGetValue(filePath, out var cached))
        {
            return cached;
        }

        ImageSource? icon = null;

        if (!string.IsNullOrWhiteSpace(filePath) && File.Exists(filePath))
        {
            icon = TryExtractLargeIcon(filePath) ?? TryShGetFileIcon(filePath);
        }

        if (icon == null && fallbackHwnd != IntPtr.Zero)
        {
            icon = GetIconForWindow(fallbackHwnd);
        }

        icon ??= CreateFallbackIcon();

        if (!string.IsNullOrWhiteSpace(filePath))
        {
            IconCache[filePath] = icon;
        }

        return icon;
    }

    public static ImageSource? GetIconForWindow(IntPtr hWnd)
    {
        if (hWnd == IntPtr.Zero)
            return null;

        IntPtr hIcon = IntPtr.Zero;

        Win32.SendMessageTimeout(
            hWnd,
            Win32.WM_GETICON,
            new IntPtr(Win32.ICON_BIG),
            IntPtr.Zero,
            Win32.SMTO_ABORTIFHUNG,
            100,
            out hIcon);

        if (hIcon == IntPtr.Zero)
        {
            hIcon = Win32.GetClassLongPtr(hWnd, Win32.GCL_HICON);
        }

        if (hIcon == IntPtr.Zero)
        {
            Win32.SendMessageTimeout(
                hWnd,
                Win32.WM_GETICON,
                new IntPtr(Win32.ICON_SMALL2),
                IntPtr.Zero,
                Win32.SMTO_ABORTIFHUNG,
                100,
                out hIcon);
        }

        if (hIcon == IntPtr.Zero)
        {
            hIcon = Win32.GetClassLongPtr(hWnd, Win32.GCL_HICONSM);
        }

        if (hIcon != IntPtr.Zero)
        {
            try
            {
                var bmp = Imaging.CreateBitmapSourceFromHIcon(
                    hIcon,
                    Int32Rect.Empty,
                    BitmapSizeOptions.FromEmptyOptions());
                bmp.Freeze();
                return bmp;
            }
            catch
            {
                // Ignore icon conversion error
            }
        }

        return null;
    }

    private static ImageSource? TryExtractLargeIcon(string filePath)
    {
        IntPtr[] largeIcons = new IntPtr[1];
        IntPtr[] smallIcons = new IntPtr[1];

        try
        {
            uint count = Win32.ExtractIconEx(filePath, 0, largeIcons, smallIcons, 1);
            if (count > 0)
            {
                IntPtr hIcon = largeIcons[0] != IntPtr.Zero ? largeIcons[0] : smallIcons[0];
                if (hIcon != IntPtr.Zero)
                {
                    var bmp = Imaging.CreateBitmapSourceFromHIcon(
                        hIcon,
                        Int32Rect.Empty,
                        BitmapSizeOptions.FromEmptyOptions());
                    bmp.Freeze();
                    return bmp;
                }
            }
        }
        catch
        {
            // Ignore extraction error
        }
        finally
        {
            if (largeIcons[0] != IntPtr.Zero)
                Win32.DestroyIcon(largeIcons[0]);
            if (smallIcons[0] != IntPtr.Zero)
                Win32.DestroyIcon(smallIcons[0]);
        }

        return null;
    }

    private static ImageSource? TryShGetFileIcon(string filePath)
    {
        var shinfo = new Win32.SHFILEINFO();
        IntPtr res = Win32.SHGetFileInfo(
            filePath,
            Win32.FILE_ATTRIBUTE_NORMAL,
            ref shinfo,
            (uint)Marshal.SizeOf(shinfo),
            Win32.SHGFI_ICON | Win32.SHGFI_LARGEICON);

        if (res != IntPtr.Zero && shinfo.hIcon != IntPtr.Zero)
        {
            try
            {
                var bmp = Imaging.CreateBitmapSourceFromHIcon(
                    shinfo.hIcon,
                    Int32Rect.Empty,
                    BitmapSizeOptions.FromEmptyOptions());
                bmp.Freeze();
                return bmp;
            }
            catch
            {
                // Ignore
            }
            finally
            {
                Win32.DestroyIcon(shinfo.hIcon);
            }
        }

        return null;
    }

    private static ImageSource CreateFallbackIcon()
    {
        var group = new DrawingGroup();
        using (var ctx = group.Open())
        {
            var gradient = new LinearGradientBrush(
                Color.FromRgb(58, 134, 255),
                Color.FromRgb(30, 64, 175),
                new Point(0, 0),
                new Point(1, 1));

            ctx.DrawRoundedRectangle(
                gradient,
                new Pen(new SolidColorBrush(Color.FromArgb(140, 255, 255, 255)), 1.5),
                new Rect(2, 2, 60, 60),
                14,
                14);

            var innerPen = new Pen(Brushes.White, 2.5);
            ctx.DrawRoundedRectangle(
                null,
                innerPen,
                new Rect(14, 16, 36, 32),
                4,
                4);
            ctx.DrawLine(innerPen, new Point(14, 24), new Point(50, 24));
        }

        var image = new DrawingImage(group);
        image.Freeze();
        return image;
    }
}
