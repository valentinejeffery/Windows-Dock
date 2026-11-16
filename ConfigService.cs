using System.IO;
using System.Text.Json;

namespace WinDock;

public class PinnedApp
{
    public string Name { get; set; } = string.Empty;
    public string ExePath { get; set; } = string.Empty;
    public string Arguments { get; set; } = string.Empty;
}

public class DockConfig
{
    public List<PinnedApp> PinnedApps { get; set; } = new();
    public bool AutoHide { get; set; } = false;
    public bool ReserveAppBarSpace { get; set; } = true;
    public bool HideWindowsTaskbar { get; set; } = false;
    public bool EnableMagnification { get; set; } = true;
    public double MagnificationScale { get; set; } = 1.65;
    public double BaseIconSize { get; set; } = 48.0;
}

public static class ConfigService
{
    private static readonly string ConfigDirectory = Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData),
        "WinDock");

    private static readonly string ConfigFilePath = Path.Combine(ConfigDirectory, "config.json");

    private static readonly JsonSerializerOptions JsonOptions = new()
    {
        WriteIndented = true
    };

    public static DockConfig Load()
    {
        try
        {
            if (File.Exists(ConfigFilePath))
            {
                string json = File.ReadAllText(ConfigFilePath);
                var config = JsonSerializer.Deserialize<DockConfig>(json, JsonOptions);
                if (config != null)
                {
                    config.BaseIconSize = Math.Clamp(config.BaseIconSize, 32.0, 72.0);
                    config.MagnificationScale = Math.Clamp(config.MagnificationScale, 1.0, 2.4);
                    return config;
                }
            }
        }
        catch
        {
            // Fall back to defaults on corrupted config
        }

        var defaultConfig = CreateDefaultConfig();
        Save(defaultConfig);
        return defaultConfig;
    }

    public static void Save(DockConfig config)
    {
        try
        {
            Directory.CreateDirectory(ConfigDirectory);
            string json = JsonSerializer.Serialize(config, JsonOptions);
            File.WriteAllText(ConfigFilePath, json);
        }
        catch
        {
            // Ignore write errors on read-only environments
        }
    }

    public static DockConfig CreateDefaultConfig()
    {
        var config = new DockConfig();

        string winDir = Environment.GetFolderPath(Environment.SpecialFolder.Windows);
        string sys32 = Environment.GetFolderPath(Environment.SpecialFolder.System);
        string progFilesX86 = Environment.GetFolderPath(Environment.SpecialFolder.ProgramFilesX86);
        string progFiles = Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles);

        var candidates = new List<(string Name, string Path)>
        {
            ("File Explorer", Path.Combine(winDir, "explorer.exe")),
            ("Microsoft Edge", Path.Combine(progFilesX86, @"Microsoft\Edge\Application\msedge.exe")),
            ("Microsoft Edge", Path.Combine(progFiles, @"Microsoft\Edge\Application\msedge.exe")),
            ("Windows PowerShell", Path.Combine(sys32, @"WindowsPowerShell\v1.0\powershell.exe")),
            ("Command Prompt", Path.Combine(sys32, "cmd.exe")),
            ("Notepad", Path.Combine(sys32, "notepad.exe")),
            ("Calculator", Path.Combine(sys32, "calc.exe")),
            ("Task Manager", Path.Combine(sys32, "Taskmgr.exe"))
        };

        var addedNames = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var candidate in candidates)
        {
            if (addedNames.Contains(candidate.Name))
                continue;

            if (File.Exists(candidate.Path))
            {
                config.PinnedApps.Add(new PinnedApp
                {
                    Name = candidate.Name,
                    ExePath = candidate.Path
                });
                addedNames.Add(candidate.Name);
            }
        }

        return config;
    }
}
