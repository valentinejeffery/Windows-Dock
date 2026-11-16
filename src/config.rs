use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use crate::win32::{self, SHFILEINFOW, SHGFI_DISPLAYNAME};

#[derive(Clone, Debug)]
pub struct PinnedApp {
    pub name: String,
    pub launch_path: String,
    pub match_exe: String, // lowercase exe filename or path used to match running windows
}

#[derive(Clone, Debug)]
pub struct DockConfig {
    pub pinned_apps: Vec<PinnedApp>,
    pub auto_hide: bool,
    pub reserve_appbar_space: bool,
    pub hide_windows_taskbar: bool,
    pub enable_magnification: bool,
    pub magnification_scale: f32,
    pub base_icon_size: f32,
}

impl DockConfig {
    pub fn config_file_path() -> PathBuf {
        let appdata = env::var("APPDATA").unwrap_or_else(|_| ".".to_string());
        Path::new(&appdata).join("WinDock").join("windock_v3.cfg")
    }

    pub fn load() -> Self {
        let path = Self::config_file_path();
        if let Ok(content) = fs::read_to_string(&path) {
            if let Some(cfg) = Self::parse(&content) {
                return cfg;
            }
        }
        let default_cfg = Self::create_default();
        default_cfg.save();
        default_cfg
    }

    pub fn save(&self) {
        let path = Self::config_file_path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let mut out = String::new();
        out.push_str(&format!("auto_hide={}\n", self.auto_hide));
        out.push_str(&format!("reserve_appbar_space={}\n", self.reserve_appbar_space));
        out.push_str(&format!("hide_windows_taskbar={}\n", self.hide_windows_taskbar));
        out.push_str(&format!("enable_magnification={}\n", self.enable_magnification));
        out.push_str(&format!("magnification_scale={:.2}\n", self.magnification_scale));
        out.push_str(&format!("base_icon_size={:.0}\n", self.base_icon_size));
        for app in &self.pinned_apps {
            out.push_str(&format!(
                "pin={}|{}|{}\n",
                app.name.replace('|', " "),
                app.launch_path.replace('|', ""),
                app.match_exe.replace('|', "")
            ));
        }
        let _ = fs::write(path, out);
    }

    fn parse(content: &str) -> Option<Self> {
        let mut cfg = Self {
            pinned_apps: Vec::new(),
            auto_hide: false,
            reserve_appbar_space: false,
            hide_windows_taskbar: true,
            enable_magnification: true,
            magnification_scale: 1.60,
            base_icon_size: 48.0,
        };

        for line in content.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(val) = line.strip_prefix("auto_hide=") {
                cfg.auto_hide = val == "true";
            } else if let Some(val) = line.strip_prefix("reserve_appbar_space=") {
                cfg.reserve_appbar_space = val == "true";
            } else if let Some(val) = line.strip_prefix("hide_windows_taskbar=") {
                cfg.hide_windows_taskbar = val == "true";
            } else if let Some(val) = line.strip_prefix("enable_magnification=") {
                cfg.enable_magnification = val == "true";
            } else if let Some(val) = line.strip_prefix("magnification_scale=") {
                if let Ok(v) = val.parse::<f32>() {
                    cfg.magnification_scale = v.clamp(1.0, 2.3);
                }
            } else if let Some(val) = line.strip_prefix("base_icon_size=") {
                if let Ok(v) = val.parse::<f32>() {
                    cfg.base_icon_size = v.clamp(36.0, 68.0);
                }
            } else if let Some(val) = line.strip_prefix("pin=") {
                let parts: Vec<&str> = val.splitn(3, '|').collect();
                if parts.len() >= 2 {
                    let name = parts[0].trim().to_string();
                    let launch_path = parts[1].trim().to_string();
                    let match_exe = if parts.len() == 3 && !parts[2].trim().is_empty() {
                        parts[2].trim().to_lowercase()
                    } else {
                        infer_match_exe(&launch_path, &name)
                    };
                    if Path::new(&launch_path).exists() {
                        cfg.pinned_apps.push(PinnedApp {
                            name,
                            launch_path,
                            match_exe,
                        });
                    }
                }
            }
        }

        if cfg.pinned_apps.is_empty() {
            return None;
        }
        Some(cfg)
    }

    pub fn create_default() -> Self {
        let mut cfg = Self {
            pinned_apps: Vec::new(),
            auto_hide: false,
            reserve_appbar_space: false,
            hide_windows_taskbar: true,
            enable_magnification: true,
            magnification_scale: 1.60,
            base_icon_size: 48.0,
        };
        cfg.populate_actual_system_pins();
        cfg
    }

    pub fn populate_actual_system_pins(&mut self) {
        self.pinned_apps.clear();
        let mut seen_matches = std::collections::HashSet::new();

        // 1. Always include File Explorer first (using the user's taskbar File Explorer.lnk if available, else explorer.exe)
        let appdata = env::var("APPDATA").unwrap_or_default();
        let taskbar_pins_dir = Path::new(&appdata)
            .join("Microsoft")
            .join("Internet Explorer")
            .join("Quick Launch")
            .join("User Pinned")
            .join("TaskBar");

        // Scan actual Windows 10 Taskbar Pinned shortcuts (*.lnk)
        if taskbar_pins_dir.is_dir() {
            if let Ok(entries) = fs::read_dir(&taskbar_pins_dir) {
                let mut paths: Vec<PathBuf> = entries
                    .filter_map(|e| e.ok().map(|d| d.path()))
                    .filter(|p| {
                        p.extension()
                            .and_then(|s| s.to_str())
                            .map(|ext| ext.eq_ignore_ascii_case("lnk") || ext.eq_ignore_ascii_case("exe"))
                            .unwrap_or(false)
                    })
                    .collect();
                paths.sort();

                for p in paths {
                    if let Some(pin) = build_pinned_app_from_path(&p) {
                        if seen_matches.insert(pin.match_exe.clone()) {
                            self.pinned_apps.push(pin);
                        }
                    }
                }
            }
        }

        // 2. Ensure core installed apps are present if not already imported from taskbar pins
        let windir = env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".to_string());
        let localappdata = env::var("LOCALAPPDATA").unwrap_or_default();
        let progfiles = env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".to_string());
        let progfiles_x86 = env::var("ProgramFiles(x86)").unwrap_or_else(|_| r"C:\Program Files (x86)".to_string());

        let fallbacks = [
            (
                "File Explorer",
                format!(r"{}\explorer.exe", windir),
                "explorer.exe",
            ),
            (
                "Google Chrome",
                format!(r"{}\Google\Chrome\Application\chrome.exe", progfiles),
                "chrome.exe",
            ),
            (
                "Google Chrome",
                format!(r"{}\Google\Chrome\Application\chrome.exe", progfiles_x86),
                "chrome.exe",
            ),
            (
                "Microsoft Edge",
                format!(r"{}\Microsoft\Edge\Application\msedge.exe", progfiles_x86),
                "msedge.exe",
            ),
            (
                "Microsoft Edge",
                format!(r"{}\Microsoft\Edge\Application\msedge.exe", progfiles),
                "msedge.exe",
            ),
            (
                "Visual Studio Code",
                format!(r"{}\Programs\Microsoft VS Code\Code.exe", localappdata),
                "code.exe",
            ),
            (
                "Windows PowerShell",
                format!(r"{}\System32\WindowsPowerShell\v1.0\powershell.exe", windir),
                "powershell.exe",
            ),
            (
                "Notepad",
                format!(r"{}\System32\notepad.exe", windir),
                "notepad.exe",
            ),
            (
                "Task Manager",
                format!(r"{}\System32\Taskmgr.exe", windir),
                "taskmgr.exe",
            ),
        ];

        for (name, path_str, match_exe) in fallbacks {
            if self.pinned_apps.len() >= 9 {
                break;
            }
            if seen_matches.contains(match_exe) {
                continue;
            }
            let p = Path::new(&path_str);
            if p.exists() {
                seen_matches.insert(match_exe.to_string());
                self.pinned_apps.push(PinnedApp {
                    name: name.to_string(),
                    launch_path: path_str,
                    match_exe: match_exe.to_string(),
                });
            }
        }
    }
}

pub fn build_pinned_app_from_path(path: &Path) -> Option<PinnedApp> {
    if !path.exists() {
        return None;
    }
    let path_str = path.to_string_lossy().to_string();
    let name = get_shell_display_name(&path_str).unwrap_or_else(|| {
        path.file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Application")
            .to_string()
    });
    let match_exe = infer_match_exe(&path_str, &name);
    Some(PinnedApp {
        name,
        launch_path: path_str,
        match_exe,
    })
}

fn get_shell_display_name(path: &str) -> Option<String> {
    unsafe {
        let wide = win32::to_wide(path);
        let mut sfi = SHFILEINFOW::default();
        let res = win32::SHGetFileInfoW(
            wide.as_ptr(),
            0,
            &mut sfi,
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_DISPLAYNAME,
        );
        if res != 0 {
            let s = win32::from_wide(&sfi.szDisplayName);
            let trimmed = s.trim().trim_end_matches(".lnk").trim_end_matches(".exe");
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

pub fn infer_match_exe(launch_path: &str, display_name: &str) -> String {
    let lower_path = launch_path.to_lowercase();
    if lower_path.ends_with(".exe") {
        if let Some(fname) = Path::new(&lower_path).file_name().and_then(|s| s.to_str()) {
            return fname.to_string();
        }
    }

    // If it's a .lnk file, scan the binary .lnk file for any embedded target .exe filename
    if lower_path.ends_with(".lnk") {
        if let Some(target_exe) = extract_exe_from_lnk_bytes(Path::new(launch_path)) {
            return target_exe;
        }
    }

    // Well-known Windows 10 shortcut names
    let lower_name = display_name.to_lowercase();
    if lower_name.contains("file explorer") || lower_name == "explorer" || lower_name.contains("windows explorer") {
        return "explorer.exe".to_string();
    }
    if lower_name.contains("chrome") {
        return "chrome.exe".to_string();
    }
    if lower_name.contains("edge") {
        return "msedge.exe".to_string();
    }
    if lower_name.contains("firefox") {
        return "firefox.exe".to_string();
    }
    if lower_name.contains("brave") {
        return "brave.exe".to_string();
    }
    if lower_name.contains("visual studio code") || lower_name == "vs code" {
        return "code.exe".to_string();
    }
    if lower_name.contains("powershell") {
        return "powershell.exe".to_string();
    }
    if lower_name.contains("command prompt") {
        return "cmd.exe".to_string();
    }

    Path::new(&lower_path)
        .file_stem()
        .and_then(|s| s.to_str())
        .map(|s| format!("{}.exe", s))
        .unwrap_or(lower_name)
}

/// Fast binary scanner for Windows Shell Link (.lnk) files that finds the target `.exe` filename
fn extract_exe_from_lnk_bytes(lnk_path: &Path) -> Option<String> {
    let bytes = fs::read(lnk_path).ok()?;
    if bytes.len() < 76 {
        return None;
    }

    // 1. Scan ASCII strings inside the .lnk for `\<name>.exe`
    let mut best_exe: Option<String> = None;
    let ascii: Vec<u8> = bytes.iter().map(|&b| b.to_ascii_lowercase()).collect();
    for i in 0..ascii.len().saturating_sub(4) {
        if &ascii[i..i + 4] == b".exe" {
            let mut start = i;
            while start > 0 {
                let c = ascii[start - 1];
                if c == b'\\' || c == b'/' || c < 32 || c > 122 {
                    break;
                }
                start -= 1;
            }
            if start < i {
                if let Ok(stem) = std::str::from_utf8(&ascii[start..i + 4]) {
                    if !stem.contains("installer") && !stem.contains("update") {
                        best_exe = Some(stem.to_string());
                    }
                }
            }
        }
    }
    if best_exe.is_some() {
        return best_exe;
    }

    // 2. Scan UTF-16LE strings inside the .lnk for `.exe`
    let u16s: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|ch| u16::from_le_bytes([ch[0], ch[1]]))
        .collect();
    let lower_u16: Vec<u16> = u16s
        .iter()
        .map(|&c| {
            if (b'A' as u16..=b'Z' as u16).contains(&c) {
                c + 32
            } else {
                c
            }
        })
        .collect();

    let pat = [b'.' as u16, b'e' as u16, b'x' as u16, b'e' as u16];
    for i in 0..lower_u16.len().saturating_sub(4) {
        if lower_u16[i..i + 4] == pat {
            let mut start = i;
            while start > 0 {
                let c = lower_u16[start - 1];
                if c == b'\\' as u16 || c == b'/' as u16 || c < 32 || c > 122 {
                    break;
                }
                start -= 1;
            }
            if start < i {
                let candidate = String::from_utf16_lossy(&lower_u16[start..i + 4]);
                if !candidate.contains("installer") && !candidate.contains("update") {
                    best_exe = Some(candidate);
                }
            }
        }
    }

    best_exe
}

const RUN_REG_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE_NAME: &str = "WinDock";

pub fn is_start_with_windows_enabled() -> bool {
    unsafe {
        let subkey = win32::to_wide(RUN_REG_SUBKEY);
        let val_name = win32::to_wide(RUN_VALUE_NAME);
        let mut hkey: win32::HKEY = 0;
        if win32::RegOpenKeyExW(
            win32::HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            win32::KEY_READ,
            &mut hkey,
        ) != 0
        {
            return false;
        }
        let mut data_len: u32 = 0;
        let status = win32::RegQueryValueExW(
            hkey,
            val_name.as_ptr(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut data_len,
        );
        win32::RegCloseKey(hkey);
        status == 0 && data_len > 2
    }
}

pub fn set_start_with_windows(enabled: bool) {
    unsafe {
        let subkey = win32::to_wide(RUN_REG_SUBKEY);
        let val_name = win32::to_wide(RUN_VALUE_NAME);
        let mut hkey: win32::HKEY = 0;
        if win32::RegOpenKeyExW(
            win32::HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            win32::KEY_SET_VALUE,
            &mut hkey,
        ) != 0
        {
            return;
        }

        if enabled {
            if let Ok(exe_path) = env::current_exe() {
                let quoted = format!("\"{}\"", exe_path.to_string_lossy());
                let wide = win32::to_wide(&quoted);
                let byte_len = (wide.len() * 2) as u32;
                let _ = win32::RegSetValueExW(
                    hkey,
                    val_name.as_ptr(),
                    0,
                    win32::REG_SZ,
                    wide.as_ptr() as *const u8,
                    byte_len,
                );
            }
        } else {
            let _ = win32::RegDeleteValueW(hkey, val_name.as_ptr());
        }

        win32::RegCloseKey(hkey);
    }
}

