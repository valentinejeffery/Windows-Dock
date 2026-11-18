use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::path::Path;

use crate::win32::*;

#[derive(Clone, Debug)]
pub struct RunningWindow {
    pub hwnd: HWND,
    pub child_hwnd: HWND,
    pub title: String,
    pub exe_path: String,
    pub exe_name: String, // lowercase filename e.g. "chrome.exe"
    pub is_focused: bool,
    pub is_minimized: bool,
}

pub struct WindowTracker {
    current_pid: DWORD,
    pid_to_exe: HashMap<DWORD, String>,
    cycle_index: HashMap<String, usize>,
}

struct EnumWindowsContext {
    dock_hwnd: HWND,
    current_pid: DWORD,
    foreground_hwnd: HWND,
    raw_windows: Vec<(HWND, DWORD, String, bool, bool)>,
}

struct ChildEnumContext {
    host_pid: DWORD,
    found_pid: DWORD,
    found_hwnd: HWND,
}

unsafe extern "system" fn enum_child_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam as *mut ChildEnumContext);
    let mut pid: DWORD = 0;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if pid != 0 && pid != ctx.host_pid {
        ctx.found_pid = pid;
        ctx.found_hwnd = hwnd;
        return 0; // Stop enumeration
    }
    1
}

unsafe extern "system" fn enum_windows_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam as *mut EnumWindowsContext);
    if hwnd == ctx.dock_hwnd {
        return 1;
    }

    if !is_taskbar_window(hwnd) {
        return 1;
    }

    let len = GetWindowTextLengthW(hwnd);
    if len <= 0 {
        return 1;
    }

    let mut buf = vec![0u16; (len as usize) + 2];
    let read = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    if read <= 0 {
        return 1;
    }
    let title = String::from_utf16_lossy(&buf[..read as usize]).trim().to_string();
    if title.is_empty()
        || title.eq_ignore_ascii_case("Program Manager")
        || title.eq_ignore_ascii_case("Windows Input Experience")
        || title.eq_ignore_ascii_case("Microsoft Text Input Application")
        || title.eq_ignore_ascii_case("Screen Magnifier Window")
        || title.eq_ignore_ascii_case("Magnifier Touch Window")
    {
        return 1;
    }

    let mut pid: DWORD = 0;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if pid == 0 || pid == ctx.current_pid {
        return 1;
    }

    let is_focused = hwnd == ctx.foreground_hwnd;
    let is_minimized = IsIconic(hwnd) != 0;
    ctx.raw_windows.push((hwnd, pid, title, is_focused, is_minimized));
    1
}

unsafe fn is_taskbar_window(hwnd: HWND) -> bool {
    if IsWindowVisible(hwnd) == 0 {
        return false;
    }

    let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
    let is_app = (ex_style & WS_EX_APPWINDOW) != 0;
    let is_tool = (ex_style & WS_EX_TOOLWINDOW) != 0;
    let is_noactivate = (ex_style & WS_EX_NOACTIVATE) != 0;
    let is_transparent = (ex_style & WS_EX_TRANSPARENT) != 0;
    if (is_tool || is_noactivate || is_transparent) && !is_app {
        return false;
    }

    let owner = GetWindow(hwnd, GW_OWNER);
    if owner != 0 && !is_app {
        return false;
    }

    let mut cloaked: i32 = 0;
    let hr = DwmGetWindowAttribute(
        hwnd,
        DWMWA_CLOAKED,
        &mut cloaked as *mut i32 as *mut c_void,
        size_of::<i32>() as u32,
    );
    if hr == 0 && cloaked != 0 {
        return false;
    }

    true
}

impl WindowTracker {
    pub fn new() -> Self {
        Self {
            current_pid: unsafe { GetCurrentProcessId() },
            pid_to_exe: HashMap::new(),
            cycle_index: HashMap::new(),
        }
    }

    pub fn poll_windows(&mut self, dock_hwnd: HWND) -> Vec<RunningWindow> {
        unsafe {
            let mut ctx = EnumWindowsContext {
                dock_hwnd,
                current_pid: self.current_pid,
                foreground_hwnd: GetForegroundWindow(),
                raw_windows: Vec::with_capacity(24),
            };

            EnumWindows(enum_windows_proc, &mut ctx as *mut EnumWindowsContext as LPARAM);

            if self.pid_to_exe.len() > 256 {
                self.pid_to_exe.clear();
            }

            let mut result = Vec::with_capacity(ctx.raw_windows.len());
            for (hwnd, mut pid, title, is_focused, is_minimized) in ctx.raw_windows {
                let mut exe_path = self.resolve_pid_path(pid);
                let mut child_hwnd = hwnd;

                // Resolve UWP ApplicationFrameHost.exe to the real inner UWP process
                if exe_path.to_lowercase().ends_with("applicationframehost.exe") {
                    let mut child_ctx = ChildEnumContext {
                        host_pid: pid,
                        found_pid: 0,
                        found_hwnd: 0,
                    };
                    EnumChildWindows(
                        hwnd,
                        enum_child_proc,
                        &mut child_ctx as *mut ChildEnumContext as LPARAM,
                    );
                    if child_ctx.found_pid != 0 {
                        pid = child_ctx.found_pid;
                        child_hwnd = child_ctx.found_hwnd;
                        let inner_path = self.resolve_pid_path(pid);
                        if !inner_path.is_empty() {
                            exe_path = inner_path;
                        }
                    } else {
                        // Empty ApplicationFrameHost shell with no active child UWP process
                        continue;
                    }
                }

                let exe_name = Path::new(&exe_path)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .map(|s| s.to_lowercase())
                    .unwrap_or_else(|| format!("hwnd_{}", hwnd));

                result.push(RunningWindow {
                    hwnd,
                    child_hwnd,
                    title,
                    exe_path,
                    exe_name,
                    is_focused,
                    is_minimized,
                });
            }

            result
        }
    }

    fn resolve_pid_path(&mut self, pid: DWORD) -> String {
        if let Some(cached) = self.pid_to_exe.get(&pid) {
            return cached.clone();
        }
        let path = get_process_exe_path(pid).unwrap_or_default();
        self.pid_to_exe.insert(pid, path.clone());
        path
    }

    pub fn activate_or_cycle(&mut self, key: &str, windows: &[RunningWindow]) {
        if windows.is_empty() {
            return;
        }
        unsafe {
            if windows.len() == 1 {
                let w = &windows[0];
                if w.is_minimized {
                    ShowWindowAsync(w.hwnd, SW_RESTORE);
                    SetForegroundWindow(w.hwnd);
                    BringWindowToTop(w.hwnd);
                } else if w.is_focused {
                    ShowWindowAsync(w.hwnd, SW_MINIMIZE);
                } else {
                    SetForegroundWindow(w.hwnd);
                    BringWindowToTop(w.hwnd);
                }
                return;
            }

            let idx = self
                .cycle_index
                .entry(key.to_lowercase())
                .and_modify(|i| *i = (*i + 1) % windows.len())
                .or_insert(0);
            let target = &windows[*idx % windows.len()];
            if target.is_minimized {
                ShowWindowAsync(target.hwnd, SW_RESTORE);
            }
            SetForegroundWindow(target.hwnd);
            BringWindowToTop(target.hwnd);
        }
    }
}

pub fn focus_window(hwnd: HWND) {
    unsafe {
        if IsIconic(hwnd) != 0 {
            ShowWindowAsync(hwnd, SW_RESTORE);
        }
        SetForegroundWindow(hwnd);
        BringWindowToTop(hwnd);
    }
}

pub fn minimize_windows(windows: &[RunningWindow]) {
    unsafe {
        for w in windows {
            ShowWindowAsync(w.hwnd, SW_MINIMIZE);
        }
    }
}

pub fn restore_windows(windows: &[RunningWindow]) {
    unsafe {
        for w in windows {
            if IsIconic(w.hwnd) != 0 {
                ShowWindowAsync(w.hwnd, SW_RESTORE);
            }
        }
    }
}

pub fn close_windows(windows: &[RunningWindow]) {
    unsafe {
        for w in windows {
            PostMessageW(w.hwnd, WM_CLOSE, 0, 0);
        }
    }
}

pub fn friendly_app_name(exe_path: &str, fallback_title: &str) -> String {
    if !exe_path.is_empty() {
        let stem = Path::new(exe_path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        match stem.to_lowercase().as_str() {
            "explorer" => return "File Explorer".to_string(),
            "msedge" => return "Microsoft Edge".to_string(),
            "chrome" => return "Google Chrome".to_string(),
            "firefox" => return "Mozilla Firefox".to_string(),
            "code" => return "Visual Studio Code".to_string(),
            "calculatorapp" | "calc" => return "Calculator".to_string(),
            "systemsettings" => return "Settings".to_string(),
            "taskmgr" => return "Task Manager".to_string(),
            "powershell" => return "Windows PowerShell".to_string(),
            "cmd" => return "Command Prompt".to_string(),
            "notepad" => return "Notepad".to_string(),
            "magnify" => return "Magnifier".to_string(),
            _ => {
                if !stem.is_empty() {
                    let mut chars = stem.chars();
                    if let Some(first) = chars.next() {
                        return first.to_uppercase().collect::<String>() + chars.as_str();
                    }
                }
            }
        }
    }
    if !fallback_title.is_empty() {
        fallback_title.to_string()
    } else {
        "Application".to_string()
    }
}

pub fn set_taskbar_visibility(visible: bool) {
    unsafe {
        let cmd = if visible { SW_SHOW } else { SW_HIDE };
        let primary_cls = to_wide("Shell_TrayWnd");
        let primary = FindWindowW(primary_cls.as_ptr(), std::ptr::null());
        if primary != 0 {
            // Always heal any disabled state from older builds
            EnableWindow(primary, 1);
            // Keep Shell_TrayWnd in normal ABS_ALWAYSONTOP state so Explorer never gets stuck in auto-hide
            let mut abd = APPBARDATA {
                cbSize: size_of::<APPBARDATA>() as u32,
                hWnd: primary,
                lParam: ABS_ALWAYSONTOP,
                ..Default::default()
            };
            SHAppBarMessage(ABM_SETSTATE, &mut abd);
            let currently_visible = IsWindowVisible(primary) != 0;
            if currently_visible != visible {
                ShowWindow(primary, cmd);
            }
        }

        let secondary_cls = to_wide("Shell_SecondaryTrayWnd");
        let mut sec = 0;
        loop {
            sec = FindWindowExW(0, sec, secondary_cls.as_ptr(), std::ptr::null());
            if sec == 0 {
                break;
            }
            EnableWindow(sec, 1);
            let currently_visible = IsWindowVisible(sec) != 0;
            if currently_visible != visible {
                ShowWindow(sec, cmd);
            }
        }
    }
}

pub fn set_desktop_work_area(bottom_y: i32) {
    unsafe {
        let screen_w = GetSystemMetrics(SM_CXSCREEN);
        let screen_h = GetSystemMetrics(SM_CYSCREEN);
        if screen_w <= 0 || screen_h <= 100 {
            return;
        }
        let min_b = (screen_h / 2).max(100);
        let max_b = screen_h.max(min_b);
        let target_bottom = bottom_y.clamp(min_b, max_b);

        let mut cur = RECT::default();
        if SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            &mut cur as *mut RECT as *mut c_void,
            0,
        ) != 0
        {
            if cur.left == 0
                && cur.top == 0
                && cur.right == screen_w
                && (cur.bottom - target_bottom).abs() <= 1
            {
                return;
            }
        }

        let mut rc = RECT {
            left: 0,
            top: 0,
            right: screen_w,
            bottom: target_bottom,
        };
        // Use fWinIni = 0 (no SPIF_SENDCHANGE) so Windows updates the kernel work-area rectangle
        // cleanly without broadcasting WM_SETTINGCHANGE to Explorer.exe or forcing open windows to jump/flicker.
        SystemParametersInfoW(
            SPI_SETWORKAREA,
            0,
            &mut rc as *mut RECT as *mut c_void,
            0,
        );
    }
}

pub fn restore_taskbar() {
    set_taskbar_visibility(true);
    unsafe {
        let screen_h = GetSystemMetrics(SM_CYSCREEN);
        let primary_cls = to_wide("Shell_TrayWnd");
        let primary = FindWindowW(primary_cls.as_ptr(), std::ptr::null());
        let mut tray_h = 40;
        if primary != 0 {
            let mut rc = RECT::default();
            if GetWindowRect(primary, &mut rc) != 0 && (rc.bottom - rc.top) > 0 && (rc.bottom - rc.top) < 120 {
                tray_h = rc.bottom - rc.top;
            }
        }
        set_desktop_work_area(screen_h - tray_h);
    }
}

/// Opens the native Windows 10 Start Menu reliably.
/// Because the dock window uses `WS_EX_NOACTIVATE` and returns `MA_NOACTIVATE`,
/// clicking the Start icon on the dock does not steal focus from the Shell, so
/// sending `VK_LWIN` via `SendInput` opens/toggles the Windows 10 Start Menu every time.
pub fn toggle_start_menu() {
    unsafe {
        let inputs = [
            INPUT {
                r#type: INPUT_KEYBOARD,
                u: INPUT_UNION {
                    ki: KEYBDINPUT {
                        wVk: VK_LWIN,
                        wScan: 0,
                        dwFlags: 0,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            },
            INPUT {
                r#type: INPUT_KEYBOARD,
                u: INPUT_UNION {
                    ki: KEYBDINPUT {
                        wVk: VK_LWIN,
                        wScan: 0,
                        dwFlags: KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            },
        ];
        SendInput(2, inputs.as_ptr(), size_of::<INPUT>() as i32);
    }
}
