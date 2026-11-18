#![windows_subsystem = "windows"]

mod config;
mod icon;
mod render;
mod win32;
mod window_tracker;

use std::mem::{size_of, zeroed};
use std::path::Path;
use std::ptr::{null, null_mut};

use config::{
    build_pinned_app_from_path, is_start_with_windows_enabled, set_start_with_windows, DockConfig,
};
use icon::{IconBitmap, IconCache};
use render::RenderSurface;
use win32::*;
use window_tracker::*;

const TIMER_ANIM: usize = 1;
const TIMER_POLL: usize = 2;

#[derive(Clone, PartialEq, Eq)]
enum DockItemKind {
    StartButton,
    App {
        pinned_index: Option<usize>,
        launch_path: String,
        match_exe: String,
    },
    SettingsButton,
}

struct DockItem {
    kind: DockItemKind,
    display_name: String,
    icon: IconBitmap,
    windows: Vec<RunningWindow>,
    current_scale: f32,
    target_scale: f32,
    bounce_phase: f32, // < 0.0 when inactive
    rest_cx: f32,      // Unmagnified rest center X for jitter-free macOS magnification
    // Computed layout bounds in window coordinates for hit-testing
    rect_x0: f32,
    rect_y0: f32,
    rect_x1: f32,
    rect_y1: f32,
    show_divider_before: bool,
}

struct DockState {
    hwnd: HWND,
    dpi_scale: f32,
    win_w: i32,
    win_h: i32,
    win_x: i32,
    win_y: i32,
    config: DockConfig,
    icons: IconCache,
    tracker: WindowTracker,
    surface: Option<RenderSurface>,
    items: Vec<DockItem>,
    // Battery bounds for click hit-testing
    battery_x0: f32,
    battery_y0: f32,
    battery_x1: f32,
    battery_y1: f32,
    // Clock bounds for click hit-testing
    clock_x0: f32,
    clock_y0: f32,
    clock_x1: f32,
    clock_y1: f32,
    // Dock pill bounds
    pill_x0: f32,
    pill_y0: f32,
    pill_x1: f32,
    pill_y1: f32,
    // Interaction & animation state
    hovered_index: Option<usize>,
    mouse_in_dock_x: Option<f32>,
    slide_y: f32,
    target_slide_y: f32,
    is_auto_hidden: bool,
    last_window_sig: String,
    last_minute: u16,
    last_battery_sig: u16,
    needs_redraw: bool,
}

static mut G_STATE: *mut DockState = null_mut();

impl DockState {
    fn new(hwnd: HWND) -> Self {
        let dpi = unsafe {
            let d = GetDpiForWindow(hwnd);
            if d == 0 { 96 } else { d }
        };
        let dpi_scale = (dpi as f32) / 96.0;
        let config = DockConfig::load();
        let icons = IconCache::new();
        let tracker = WindowTracker::new();

        Self {
            hwnd,
            dpi_scale,
            win_w: 1200,
            win_h: 170,
            win_x: 0,
            win_y: 0,
            config,
            icons,
            tracker,
            surface: None,
            items: Vec::new(),
            battery_x0: 0.0,
            battery_y0: 0.0,
            battery_x1: 0.0,
            battery_y1: 0.0,
            clock_x0: 0.0,
            clock_y0: 0.0,
            clock_x1: 0.0,
            clock_y1: 0.0,
            pill_x0: 0.0,
            pill_y0: 0.0,
            pill_x1: 0.0,
            pill_y1: 0.0,
            hovered_index: None,
            mouse_in_dock_x: None,
            slide_y: 0.0,
            target_slide_y: 0.0,
            is_auto_hidden: false,
            last_window_sig: String::new(),
            last_minute: 99,
            last_battery_sig: 0xFFFF,
            needs_redraw: true,
        }
    }

    fn update_window_geometry(&mut self) {
        unsafe {
            let screen_w = GetSystemMetrics(SM_CXSCREEN).max(320);
            let screen_h = GetSystemMetrics(SM_CYSCREEN).max(240);

            let max_scale = if self.config.enable_magnification {
                self.config.magnification_scale
            } else {
                1.0
            };
            let max_icon_px = self.config.base_icon_size * self.dpi_scale * max_scale;
            let desired_h = ((max_icon_px + 78.0 * self.dpi_scale).round() as i32).max(150);
            let desired_w = screen_w;

            self.win_w = desired_w;
            self.win_h = desired_h;
            self.win_x = 0;
            self.win_y = screen_h - desired_h;

            SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                self.win_x,
                self.win_y,
                self.win_w,
                self.win_h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );

            self.surface = Some(RenderSurface::new(self.win_w, self.win_h, self.dpi_scale));
            self.needs_redraw = true;
            if !self.items.is_empty() {
                self.render_and_present();
                self.needs_redraw = false;
            }
        }
    }

    fn apply_system_integration(&mut self) {
        set_taskbar_visibility(!self.config.hide_windows_taskbar);

        let screen_h = unsafe { GetSystemMetrics(SM_CYSCREEN) };
        let dock_total_h = ((self.config.base_icon_size + 22.0) * self.dpi_scale).round() as i32;

        if self.config.reserve_appbar_space && !self.config.auto_hide {
            // Set desktop work area flush with the exact top edge of the dock (0px gap, no AppBar feedback loop)
            set_desktop_work_area(screen_h - dock_total_h);
        } else if self.config.hide_windows_taskbar {
            // Expand desktop work area to 100% full screen
            set_desktop_work_area(screen_h);
        } else {
            set_desktop_work_area(screen_h - 40);
        }

        if !self.config.auto_hide {
            self.is_auto_hidden = false;
            self.target_slide_y = 0.0;
        }
        self.needs_redraw = true;
    }

    fn rebuild_items(&mut self) {
        self.items.clear();

        // 1. Start Button
        self.items.push(DockItem {
            kind: DockItemKind::StartButton,
            display_name: "Start".to_string(),
            icon: self.icons.start_icon.clone(),
            windows: Vec::new(),
            current_scale: 1.0,
            target_scale: 1.0,
            bounce_phase: -1.0,
            rest_cx: 0.0,
            rect_x0: 0.0,
            rect_y0: 0.0,
            rect_x1: 0.0,
            rect_y1: 0.0,
            show_divider_before: false,
        });

        // 2. Pinned Apps
        for (idx, pin) in self.config.pinned_apps.iter().enumerate() {
            let icon = self.icons.get_icon_for_item(Some(&pin.launch_path), 0);
            self.items.push(DockItem {
                kind: DockItemKind::App {
                    pinned_index: Some(idx),
                    launch_path: pin.launch_path.clone(),
                    match_exe: pin.match_exe.clone(),
                },
                display_name: pin.name.clone(),
                icon,
                windows: Vec::new(),
                current_scale: 1.0,
                target_scale: 1.0,
                bounce_phase: -1.0,
                rest_cx: 0.0,
                rect_x0: 0.0,
                rect_y0: 0.0,
                rect_x1: 0.0,
                rect_y1: 0.0,
                show_divider_before: idx == 0,
            });
        }

        // 3. Settings Button (always at the end of the icon list)
        self.items.push(DockItem {
            kind: DockItemKind::SettingsButton,
            display_name: "Dock Settings".to_string(),
            icon: self.icons.settings_icon.clone(),
            windows: Vec::new(),
            current_scale: 1.0,
            target_scale: 1.0,
            bounce_phase: -1.0,
            rest_cx: 0.0,
            rect_x0: 0.0,
            rect_y0: 0.0,
            rect_x1: 0.0,
            rect_y1: 0.0,
            show_divider_before: false,
        });

        self.last_window_sig.clear();
        self.poll_running_windows(true);
        self.needs_redraw = true;
    }

    fn poll_running_windows(&mut self, force: bool) {
        let open_wins = self.tracker.poll_windows(self.hwnd);

        let mut sig = String::with_capacity(open_wins.len() * 24);
        for w in &open_wins {
            sig.push_str(&format!(
                "{}:{}:{}:{};",
                w.hwnd,
                w.is_focused as u8,
                w.is_minimized as u8,
                w.title
            ));
        }
        if !force && sig == self.last_window_sig {
            return;
        }
        self.last_window_sig = sig;
        self.needs_redraw = true;

        // Re-assert HWND_TOPMOST so system overlays (like Windows Magnifier) never push WinDock behind other windows
        unsafe {
            SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }

        // Clear window lists on existing items
        for item in &mut self.items {
            item.windows.clear();
        }

        // Group running windows by exe_name
        let mut unpinned_groups: Vec<(String, String, Vec<RunningWindow>)> = Vec::new();

        for win in open_wins {
            // Try matching against a pinned item first
            let mut matched_pinned = false;
            for item in &mut self.items {
                if let DockItemKind::App {
                    pinned_index: Some(_),
                    launch_path,
                    match_exe,
                } = &item.kind
                {
                    if (!match_exe.is_empty() && win.exe_name.eq_ignore_ascii_case(match_exe))
                        || (!win.exe_path.is_empty() && win.exe_path.eq_ignore_ascii_case(launch_path))
                    {
                        item.windows.push(win.clone());
                        matched_pinned = true;
                        break;
                    }
                }
            }

            if !matched_pinned {
                let key = if !win.exe_name.is_empty() {
                    win.exe_name.clone()
                } else {
                    format!("hwnd_{}", win.hwnd)
                };
                if let Some(group) = unpinned_groups.iter_mut().find(|g| g.0 == key) {
                    group.2.push(win);
                } else {
                    unpinned_groups.push((key, win.exe_path.clone(), vec![win]));
                }
            }
        }

        // Remove old unpinned items that are no longer running
        let active_unpinned_keys: std::collections::HashSet<String> =
            unpinned_groups.iter().map(|g| g.0.clone()).collect();

        self.items.retain(|item| match &item.kind {
            DockItemKind::App {
                pinned_index: None,
                match_exe,
                ..
            } => active_unpinned_keys.contains(match_exe),
            _ => true,
        });

        // Update or insert unpinned running app items right before the SettingsButton
        for (idx, (key, exe_path, wins)) in unpinned_groups.into_iter().enumerate() {
            if let Some(existing) = self.items.iter_mut().find(|i| {
                matches!(
                    &i.kind,
                    DockItemKind::App {
                        pinned_index: None,
                        match_exe,
                        ..
                    } if match_exe == &key
                )
            }) {
                existing.windows = wins;
            } else {
                let first = &wins[0];
                let friendly = friendly_app_name(&exe_path, &first.title);
                let icon = self
                    .icons
                    .get_icon_for_running_window(first.hwnd, first.child_hwnd, &exe_path);

                let insert_pos = self.items.len().saturating_sub(1); // Before SettingsButton
                self.items.insert(
                    insert_pos,
                    DockItem {
                        kind: DockItemKind::App {
                            pinned_index: None,
                            launch_path: exe_path,
                            match_exe: key,
                        },
                        display_name: friendly,
                        icon,
                        windows: wins,
                        current_scale: 1.0,
                        target_scale: 1.0,
                        bounce_phase: -1.0,
                        rest_cx: 0.0,
                        rect_x0: 0.0,
                        rect_y0: 0.0,
                        rect_x1: 0.0,
                        rect_y1: 0.0,
                        show_divider_before: idx == 0,
                    },
                );
            }
        }

        // Ensure first unpinned item has show_divider_before = true
        let mut seen_unpinned = false;
        for item in &mut self.items {
            if let DockItemKind::App {
                pinned_index: None, ..
            } = item.kind
            {
                item.show_divider_before = !seen_unpinned;
                seen_unpinned = true;
            }
        }
    }

    fn tick_animation(&mut self) {
        unsafe {
            let mut pt = POINT::default();
            GetCursorPos(&mut pt);

            let local_x = (pt.x - self.win_x) as f32;
            let local_y = (pt.y - self.win_y) as f32;

            // Check if cursor is within the interactive dock region
            let margin = 18.0 * self.dpi_scale;
            let in_pill = !self.is_auto_hidden
                && local_x >= self.pill_x0 - margin
                && local_x <= self.pill_x1 + margin
                && local_y >= self.pill_y0 - 36.0 * self.dpi_scale
                && local_y <= self.pill_y1 + margin;

            if in_pill {
                if self.mouse_in_dock_x != Some(local_x) {
                    self.mouse_in_dock_x = Some(local_x);
                    self.needs_redraw = true;
                }
            } else if self.mouse_in_dock_x.is_some() {
                self.mouse_in_dock_x = None;
                self.hovered_index = None;
                self.needs_redraw = true;
            }

            // Update hovered item index
            let prev_hover = self.hovered_index;
            self.hovered_index = None;
            if in_pill {
                for (i, item) in self.items.iter().enumerate() {
                    if local_x >= item.rect_x0
                        && local_x <= item.rect_x1
                        && local_y >= item.rect_y0 - 10.0
                        && local_y <= self.pill_y1
                    {
                        self.hovered_index = Some(i);
                        break;
                    }
                }
            }
            if self.hovered_index != prev_hover {
                self.needs_redraw = true;
            }

            // Update target scale for each icon using unmagnified rest_cx (zero jitter)
            let base_px = self.config.base_icon_size * self.dpi_scale;
            let max_scale = if self.config.enable_magnification {
                self.config.magnification_scale
            } else {
                1.0
            };
            let effect_radius = base_px * 2.65;

            for item in &mut self.items {
                if let Some(mx) = self.mouse_in_dock_x {
                    if self.config.enable_magnification {
                        let center_x = if item.rest_cx > 0.0 {
                            item.rest_cx
                        } else {
                            (item.rect_x0 + item.rect_x1) * 0.5
                        };
                        let dist = (mx - center_x).abs();
                        if dist < effect_radius {
                            let norm = dist / effect_radius;
                            let curve = 0.5 * (1.0 + (norm * std::f32::consts::PI).cos());
                            item.target_scale = 1.0 + (max_scale - 1.0) * curve;
                        } else {
                            item.target_scale = 1.0;
                        }
                    } else {
                        item.target_scale = 1.0;
                    }
                } else {
                    item.target_scale = 1.0;
                }

                let diff = item.target_scale - item.current_scale;
                if diff.abs() > 0.0015 {
                    item.current_scale += diff * 0.42;
                    self.needs_redraw = true;
                } else if item.current_scale != item.target_scale {
                    item.current_scale = item.target_scale;
                    self.needs_redraw = true;
                }

                if item.bounce_phase >= 0.0 {
                    item.bounce_phase += 0.14;
                    if item.bounce_phase >= std::f32::consts::PI * 2.0 {
                        item.bounce_phase = -1.0;
                    }
                    self.needs_redraw = true;
                }
            }

            // Auto-hide slide animation
            if self.config.auto_hide {
                let screen_h = GetSystemMetrics(SM_CYSCREEN);
                if pt.y >= screen_h - 6 || in_pill {
                    self.is_auto_hidden = false;
                } else if pt.y < screen_h - ((self.pill_y1 - self.pill_y0) as i32 + 32) {
                    self.is_auto_hidden = true;
                }
                self.target_slide_y = if self.is_auto_hidden {
                    (self.win_h as f32) - self.pill_y0 + 12.0
                } else {
                    0.0
                };
            } else {
                self.target_slide_y = 0.0;
            }

            let slide_diff = self.target_slide_y - self.slide_y;
            if slide_diff.abs() > 0.15 {
                self.slide_y += slide_diff * 0.28;
                self.needs_redraw = true;
            } else if self.slide_y != self.target_slide_y {
                self.slide_y = self.target_slide_y;
                self.needs_redraw = true;
            }

            // Check clock minute rollover and battery status changes
            let mut st = SYSTEMTIME::default();
            GetLocalTime(&mut st);
            if st.wMinute != self.last_minute {
                self.last_minute = st.wMinute;
                self.needs_redraw = true;
            }

            let (bat_pct, bat_chg) = current_battery_info();
            let bat_sig = ((bat_pct as u16) << 1) | (bat_chg as u16);
            if bat_sig != self.last_battery_sig {
                self.last_battery_sig = bat_sig;
                self.needs_redraw = true;
            }

            if self.needs_redraw {
                self.render_and_present();
                self.needs_redraw = false;
            }
        }
    }

    fn render_and_present(&mut self) {
        if self.surface.is_none() {
            return;
        }
        let s = self.dpi_scale;
        let base_px = self.config.base_icon_size * s;
        let icon_gap = 10.0 * s;
        let divider_space = 16.0 * s;
        let battery_w = 58.0 * s;
        let clock_w = 88.0 * s;
        let status_block_w = divider_space + battery_w + 8.0 * s + clock_w + 10.0 * s;
        let pill_pad_x = 16.0 * s;
        let pill_h = base_px + 20.0 * s;
        let bottom_margin = 2.0 * s;

        // Calculate total dock width (both rest and magnified)
        let mut total_icons_w = 0.0f32;
        let mut total_rest_w = 0.0f32;
        let item_count = self.items.len();
        for (i, item) in self.items.iter().enumerate() {
            if item.show_divider_before {
                total_icons_w += divider_space;
                total_rest_w += divider_space;
            }
            // Settings button has divider + Battery + Clock right before it
            if i == item_count.saturating_sub(1) {
                total_icons_w += status_block_w;
                total_rest_w += status_block_w;
            }
            total_icons_w += base_px * item.current_scale;
            total_rest_w += base_px;
            if i + 1 < item_count {
                total_icons_w += icon_gap;
                total_rest_w += icon_gap;
            }
        }

        let rest_pill_w = total_rest_w + pill_pad_x * 2.0;
        let mut rest_x = ((self.win_w as f32) - rest_pill_w) * 0.5 + pill_pad_x;
        for i in 0..item_count {
            if self.items[i].show_divider_before {
                rest_x += divider_space;
            }
            if i == item_count.saturating_sub(1) {
                rest_x += status_block_w;
            }
            self.items[i].rest_cx = rest_x + base_px * 0.5;
            rest_x += base_px + icon_gap;
        }

        let pill_w = total_icons_w + pill_pad_x * 2.0;
        let pill_x0 = ((self.win_w as f32) - pill_w) * 0.5;
        let pill_x1 = pill_x0 + pill_w;
        let pill_y1 = (self.win_h as f32) - bottom_margin + self.slide_y;
        let pill_y0 = pill_y1 - pill_h;

        self.pill_x0 = pill_x0;
        self.pill_x1 = pill_x1;
        self.pill_y0 = pill_y0;
        self.pill_y1 = pill_y1;

        let surface = self.surface.as_mut().unwrap();
        surface.clear();

        // 1. Draw main frosted dark glass dock shelf
        surface.draw_glass_pill(
            pill_x0,
            pill_y0,
            pill_x1,
            pill_y1,
            22.0 * s,
            (32, 38, 54, 224),   // Top frosted dark slate
            (16, 19, 28, 240),   // Bottom deep obsidian
            (255, 255, 255, 105), // Specular top highlight border
            (255, 255, 255, 36),  // Subtle bottom border
            10.0 * s,
            0.52,
        );

        // 2. Layout and draw each icon, dividers, indicators, battery widget, and clock widget
        let baseline_y = pill_y1 - 10.0 * s;
        let mut cur_x = pill_x0 + pill_pad_x;

        for i in 0..item_count {
            if self.items[i].show_divider_before {
                let div_x = cur_x + divider_space * 0.5 - icon_gap * 0.5;
                let div_h = base_px * 0.72;
                let div_y0 = baseline_y - div_h - 2.0 * s;
                surface.draw_glass_pill(
                    div_x,
                    div_y0,
                    div_x + (1.2 * s).max(1.0),
                    baseline_y - 2.0 * s,
                    0.5,
                    (255, 255, 255, 68),
                    (255, 255, 255, 38),
                    (0, 0, 0, 0),
                    (0, 0, 0, 0),
                    0.0,
                    0.0,
                );
                cur_x += divider_space;
            }

            // Before the Settings button, render the right divider + Live Battery widget + Live Clock widget
            if i == item_count.saturating_sub(1) {
                let div_x = cur_x + divider_space * 0.5 - icon_gap * 0.5;
                let div_h = base_px * 0.72;
                let div_y0 = baseline_y - div_h - 2.0 * s;
                surface.draw_glass_pill(
                    div_x,
                    div_y0,
                    div_x + (1.2 * s).max(1.0),
                    baseline_y - 2.0 * s,
                    0.5,
                    (255, 255, 255, 68),
                    (255, 255, 255, 38),
                    (0, 0, 0, 0),
                    (0, 0, 0, 0),
                    0.0,
                    0.0,
                );
                cur_x += divider_space;

                let clk_h = base_px * 0.86;
                let clk_y1 = baseline_y;
                let clk_y0 = clk_y1 - clk_h;

                // Battery Pill
                let bat_x0 = cur_x;
                let bat_x1 = bat_x0 + battery_w;
                self.battery_x0 = bat_x0;
                self.battery_x1 = bat_x1;
                self.battery_y0 = clk_y0;
                self.battery_y1 = clk_y1;

                surface.draw_glass_pill(
                    bat_x0,
                    clk_y0,
                    bat_x1,
                    clk_y1,
                    12.0 * s,
                    (255, 255, 255, 24),
                    (255, 255, 255, 14),
                    (255, 255, 255, 42),
                    (255, 255, 255, 20),
                    0.0,
                    0.0,
                );

                let (bat_pct, is_charging) = current_battery_info();
                let bat_cx = (bat_x0 + bat_x1) * 0.5;

                // Draw crisp Battery Icon in top half of Battery Pill
                let ico_w = 24.0 * s;
                let ico_h = 11.0 * s;
                let ico_x0 = bat_cx - ico_w * 0.5 - 1.0 * s;
                let ico_x1 = ico_x0 + ico_w;
                let ico_y0 = clk_y0 + 6.0 * s;
                let ico_y1 = ico_y0 + ico_h;

                // Battery outer casing
                surface.draw_glass_pill(
                    ico_x0,
                    ico_y0,
                    ico_x1,
                    ico_y1,
                    3.0 * s,
                    (15, 18, 26, 210),
                    (15, 18, 26, 210),
                    (220, 228, 240, 200),
                    (180, 190, 205, 180),
                    0.0,
                    0.0,
                );
                // Positive terminal nub on right of battery
                surface.draw_glass_pill(
                    ico_x1 + 0.8 * s,
                    ico_y0 + 3.0 * s,
                    ico_x1 + 2.8 * s,
                    ico_y1 - 3.0 * s,
                    1.0 * s,
                    (210, 220, 235, 200),
                    (180, 190, 205, 180),
                    (0, 0, 0, 0),
                    (0, 0, 0, 0),
                    0.0,
                    0.0,
                );
                // Dynamic colored charge fill inside battery
                let fill_pad = 2.0 * s;
                let max_fill_w = (ico_w - fill_pad * 2.0).max(2.0);
                let fill_w = (max_fill_w * (bat_pct.clamp(6, 100) as f32 / 100.0)).max(2.0 * s);
                let fill_color = if is_charging || bat_pct >= 50 {
                    (52, 211, 153, 250) // Emerald green
                } else if bat_pct >= 20 {
                    (251, 191, 36, 250) // Warm amber
                } else {
                    (248, 113, 113, 255) // Coral red
                };
                surface.draw_glass_pill(
                    ico_x0 + fill_pad,
                    ico_y0 + fill_pad,
                    ico_x0 + fill_pad + fill_w,
                    ico_y1 - fill_pad,
                    1.5 * s,
                    fill_color,
                    fill_color,
                    (0, 0, 0, 0),
                    (0, 0, 0, 0),
                    0.0,
                    0.0,
                );

                // Battery Percentage Text in bottom half of Battery Pill
                let bat_text = if is_charging {
                    format!("⚡{}%", bat_pct)
                } else {
                    format!("{}%", bat_pct)
                };
                surface.draw_text_centered(
                    &bat_text,
                    bat_cx,
                    clk_y0 + clk_h * 0.50,
                    (243, 244, 246),
                    255,
                    true,
                );

                cur_x += battery_w + 8.0 * s;

                // Clock Pill
                let clk_x0 = cur_x;
                let clk_x1 = clk_x0 + clock_w;
                self.clock_x0 = clk_x0;
                self.clock_x1 = clk_x1;
                self.clock_y0 = clk_y0;
                self.clock_y1 = clk_y1;

                surface.draw_glass_pill(
                    clk_x0,
                    clk_y0,
                    clk_x1,
                    clk_y1,
                    12.0 * s,
                    (255, 255, 255, 24),
                    (255, 255, 255, 14),
                    (255, 255, 255, 42),
                    (255, 255, 255, 20),
                    0.0,
                    0.0,
                );

                let (time_str, date_str) = current_time_strings();
                let clk_cx = (clk_x0 + clk_x1) * 0.5;
                surface.draw_text_centered(
                    &time_str,
                    clk_cx,
                    clk_y0 + 4.0 * s,
                    (249, 250, 251),
                    255,
                    false,
                );
                surface.draw_text_centered(
                    &date_str,
                    clk_cx,
                    clk_y0 + clk_h * 0.52,
                    (165, 175, 190),
                    245,
                    true,
                );

                cur_x += clock_w + 10.0 * s;
            }

            let scale = self.items[i].current_scale;
            let icon_w = base_px * scale;
            let icon_h = base_px * scale;
            let bounce_y = if self.items[i].bounce_phase >= 0.0 {
                -(self.items[i].bounce_phase.sin().abs()) * 18.0 * s
            } else {
                0.0
            };

            let ix0 = cur_x;
            let ix1 = ix0 + icon_w;
            let iy1 = baseline_y + bounce_y;
            let iy0 = iy1 - icon_h;

            self.items[i].rect_x0 = ix0 - icon_gap * 0.4;
            self.items[i].rect_x1 = ix1 + icon_gap * 0.4;
            self.items[i].rect_y0 = iy0;
            self.items[i].rect_y1 = pill_y1;

            surface.draw_icon(&self.items[i].icon, ix0, iy0, icon_w, icon_h);

            // Running / Focused indicator pill below icon
            if !self.items[i].windows.is_empty() {
                let any_focused = self.items[i].windows.iter().any(|w| w.is_focused);
                let dot_w = if any_focused { 14.0 * s } else { 5.0 * s };
                let dot_h = (4.0 * s).max(3.0);
                let dot_cx = (ix0 + ix1) * 0.5;
                let dot_y0 = pill_y1 - 6.5 * s;
                let color = if any_focused {
                    (96, 165, 250, 255) // Glowing azure pill for focused app
                } else {
                    (220, 226, 236, 215) // Crisp silver dot for running background app
                };
                surface.draw_glass_pill(
                    dot_cx - dot_w * 0.5,
                    dot_y0,
                    dot_cx + dot_w * 0.5,
                    dot_y0 + dot_h,
                    dot_h * 0.5,
                    color,
                    color,
                    (0, 0, 0, 0),
                    (0, 0, 0, 0),
                    0.0,
                    0.0,
                );
            }

            cur_x += icon_w + icon_gap;
        }

        // 3. Draw floating macOS-style Hover Label Pill above hovered item
        if let Some(h_idx) = self.hovered_index {
            if h_idx < self.items.len() {
                let item = &self.items[h_idx];
                let label = if item.windows.len() == 1 {
                    let wt = &item.windows[0].title;
                    if !wt.is_empty() {
                        truncate_str(wt, 42)
                    } else {
                        item.display_name.clone()
                    }
                } else if item.windows.len() > 1 {
                    format!("{} ({} windows)", item.display_name, item.windows.len())
                } else {
                    item.display_name.clone()
                };

                let (tw, th) = surface.measure_text(&label, false);
                let pad_x = 13.0 * s;
                let pad_y = 6.0 * s;
                let badge_w = tw as f32 + pad_x * 2.0;
                let badge_h = th as f32 + pad_y * 2.0;
                let item_cx = (item.rect_x0 + item.rect_x1) * 0.5;
                let max_bx = ((self.win_w as f32) - badge_w - 8.0).max(8.0);
                let bx0 = (item_cx - badge_w * 0.5).clamp(8.0, max_bx);
                let bx1 = bx0 + badge_w;
                let by1 = (item.rect_y0 - 10.0 * s).max(badge_h + 4.0);
                let by0 = by1 - badge_h;

                surface.draw_glass_pill(
                    bx0,
                    by0,
                    bx1,
                    by1,
                    8.0 * s,
                    (24, 28, 40, 238),
                    (16, 19, 28, 245),
                    (255, 255, 255, 80),
                    (255, 255, 255, 35),
                    5.0 * s,
                    0.4,
                );
                surface.draw_text_centered(
                    &label,
                    (bx0 + bx1) * 0.5,
                    by0 + pad_y - 1.0,
                    (249, 250, 251),
                    255,
                    false,
                );
            }
        }

        // 4. Present via UpdateLayeredWindow
        unsafe {
            let hdc_screen = GetDC(0);
            let pt_dst = POINT {
                x: self.win_x,
                y: self.win_y,
            };
            let size = SIZE {
                cx: self.win_w,
                cy: self.win_h,
            };
            let pt_src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA,
            };

            UpdateLayeredWindow(
                self.hwnd,
                hdc_screen,
                &pt_dst,
                &size,
                surface.hdc_mem,
                &pt_src,
                0,
                &blend,
                ULW_ALPHA,
            );
            ReleaseDC(0, hdc_screen);
        }
    }

    fn on_left_click(&mut self, local_x: f32, local_y: f32) {
        // 1. Check Battery click
        if local_x >= self.battery_x0
            && local_x <= self.battery_x1
            && local_y >= self.battery_y0
            && local_y <= self.battery_y1
        {
            shell_open("ms-settings:batterysaver");
            return;
        }

        // 2. Check Clock click
        if local_x >= self.clock_x0
            && local_x <= self.clock_x1
            && local_y >= self.clock_y0
            && local_y <= self.clock_y1
        {
            shell_open("ms-settings:dateandtime");
            return;
        }

        // 2. Check Dock Items
        let mut clicked_idx = None;
        for (i, item) in self.items.iter().enumerate() {
            if local_x >= item.rect_x0
                && local_x <= item.rect_x1
                && local_y >= item.rect_y0
                && local_y <= item.rect_y1
            {
                clicked_idx = Some(i);
                break;
            }
        }

        let Some(idx) = clicked_idx else {
            return;
        };

        let kind = self.items[idx].kind.clone();
        match kind {
            DockItemKind::StartButton => {
                self.items[idx].bounce_phase = 0.0;
                self.needs_redraw = true;
                toggle_start_menu();
            }
            DockItemKind::SettingsButton => {
                unsafe {
                    let mut pt = POINT::default();
                    GetCursorPos(&mut pt);
                    self.show_context_menu(Some(idx), pt.x, pt.y);
                }
            }
            DockItemKind::App {
                launch_path,
                match_exe,
                ..
            } => {
                if !self.items[idx].windows.is_empty() {
                    let wins = self.items[idx].windows.clone();
                    self.tracker.activate_or_cycle(&match_exe, &wins);
                    self.poll_running_windows(true);
                } else if !launch_path.is_empty() {
                    self.items[idx].bounce_phase = 0.0;
                    self.needs_redraw = true;
                    shell_open(&launch_path);
                }
            }
        }
    }

    fn on_right_click(&mut self, local_x: f32, local_y: f32) {
        let mut clicked_idx = None;
        for (i, item) in self.items.iter().enumerate() {
            if local_x >= item.rect_x0
                && local_x <= item.rect_x1
                && local_y >= item.rect_y0
                && local_y <= item.rect_y1
            {
                clicked_idx = Some(i);
                break;
            }
        }
        unsafe {
            let mut pt = POINT::default();
            GetCursorPos(&mut pt);
            self.show_context_menu(clicked_idx, pt.x, pt.y);
        }
    }

    fn show_context_menu(&mut self, item_idx: Option<usize>, screen_x: i32, screen_y: i32) {
        unsafe {
            let menu = CreatePopupMenu();
            if menu == 0 {
                return;
            }

            // Command ID ranges:
            // 100..199 => Focus specific window index (0..99)
            // 1 => Launch / New Window
            // 2 => Pin to Dock
            // 3 => Unpin from Dock
            // 4 => Move Left
            // 5 => Move Right
            // 6 => Minimize Window(s)
            // 7 => Restore Window(s)
            // 8 => Close Window(s)
            // 10 => Toggle Start Menu
            // 20 => Toggle Auto-Hide
            // 21 => Toggle Reserve Screen Space (AppBar)
            // 22 => Toggle Hide Windows 10 Taskbar
            // 23 => Pin Application (.exe / .lnk)...
            // 24 => Sync with Windows 10 Taskbar Pins
            // 25 => Open Task Manager
            // 30..33 => Magnification (Off, 1.35x, 1.60x, 1.95x)
            // 40..43 => Icon Size (40px, 48px, 56px, 64px)
            // 99 => Exit WinDock

            if let Some(idx) = item_idx {
                if idx < self.items.len() {
                    let item = &self.items[idx];
                    match &item.kind {
                        DockItemKind::StartButton => {
                            AppendMenuW(menu, MF_STRING, 10, to_wide("Open Windows Start Menu").as_ptr());
                            AppendMenuW(menu, MF_SEPARATOR, 0, null());
                        }
                        DockItemKind::App {
                            pinned_index,
                            launch_path,
                            ..
                        } => {
                            if !item.windows.is_empty() {
                                for (w_i, win) in item.windows.iter().take(20).enumerate() {
                                    let prefix = if win.is_focused { "● " } else { "   " };
                                    let label = format!("{}{}", prefix, truncate_str(&win.title, 44));
                                    AppendMenuW(menu, MF_STRING, 100 + w_i, to_wide(&label).as_ptr());
                                }
                                AppendMenuW(menu, MF_SEPARATOR, 0, null());
                            }

                            if !launch_path.is_empty() {
                                let label = if item.windows.is_empty() {
                                    format!("Open {}", item.display_name)
                                } else {
                                    "New Window".to_string()
                                };
                                AppendMenuW(menu, MF_STRING, 1, to_wide(&label).as_ptr());
                            }

                            if let Some(p_idx) = *pinned_index {
                                if p_idx > 0 {
                                    AppendMenuW(menu, MF_STRING, 4, to_wide("Move Left in Dock").as_ptr());
                                }
                                if p_idx + 1 < self.config.pinned_apps.len() {
                                    AppendMenuW(menu, MF_STRING, 5, to_wide("Move Right in Dock").as_ptr());
                                }
                                AppendMenuW(menu, MF_STRING, 3, to_wide("Unpin from Dock").as_ptr());
                            } else if !launch_path.is_empty() {
                                AppendMenuW(menu, MF_STRING, 2, to_wide("Pin to Dock").as_ptr());
                            }

                            if !item.windows.is_empty() {
                                AppendMenuW(menu, MF_SEPARATOR, 0, null());
                                if item.windows.iter().any(|w| w.is_minimized) {
                                    AppendMenuW(menu, MF_STRING, 7, to_wide("Restore Window(s)").as_ptr());
                                }
                                AppendMenuW(menu, MF_STRING, 6, to_wide("Minimize Window(s)").as_ptr());
                                let close_label = if item.windows.len() > 1 {
                                    format!("Close All ({}) Windows", item.windows.len())
                                } else {
                                    "Close Window".to_string()
                                };
                                AppendMenuW(menu, MF_STRING, 8, to_wide(&close_label).as_ptr());
                            }
                            AppendMenuW(menu, MF_SEPARATOR, 0, null());
                        }
                        DockItemKind::SettingsButton => {}
                    }
                }
            }

            // Dock Preferences Section
            AppendMenuW(
                menu,
                MF_STRING,
                23,
                to_wide("Pin Application (.exe / .lnk)...").as_ptr(),
            );
            AppendMenuW(
                menu,
                MF_STRING,
                24,
                to_wide("Sync with Windows 10 Taskbar Pins").as_ptr(),
            );
            AppendMenuW(menu, MF_SEPARATOR, 0, null());

            let ah_flags = if self.config.auto_hide {
                MF_STRING | MF_CHECKED
            } else {
                MF_STRING
            };
            AppendMenuW(menu, ah_flags, 20, to_wide("Auto-Hide Dock").as_ptr());

            let ab_flags = if self.config.reserve_appbar_space {
                MF_STRING | MF_CHECKED
            } else {
                MF_STRING
            };
            AppendMenuW(
                menu,
                ab_flags,
                21,
                to_wide("Reserve Screen Space (AppBar Mode)").as_ptr(),
            );

            let ht_flags = if self.config.hide_windows_taskbar {
                MF_STRING | MF_CHECKED
            } else {
                MF_STRING
            };
            AppendMenuW(
                menu,
                ht_flags,
                22,
                to_wide("Hide Native Windows 10 Taskbar").as_ptr(),
            );

            let startup_flags = if is_start_with_windows_enabled() {
                MF_STRING | MF_CHECKED
            } else {
                MF_STRING
            };
            AppendMenuW(
                menu,
                startup_flags,
                26,
                to_wide("Start with Windows").as_ptr(),
            );

            // Magnification Submenu
            let mag_menu = CreatePopupMenu();
            let m0 = if !self.config.enable_magnification { MF_CHECKED } else { 0 };
            let m1 = if self.config.enable_magnification && (self.config.magnification_scale - 1.35).abs() < 0.1 {
                MF_CHECKED
            } else {
                0
            };
            let m2 = if self.config.enable_magnification && (self.config.magnification_scale - 1.60).abs() < 0.1 {
                MF_CHECKED
            } else {
                0
            };
            let m3 = if self.config.enable_magnification && (self.config.magnification_scale - 1.90).abs() < 0.1 {
                MF_CHECKED
            } else {
                0
            };
            AppendMenuW(mag_menu, MF_STRING | m0, 30, to_wide("Off (1.0x)").as_ptr());
            AppendMenuW(mag_menu, MF_STRING | m1, 31, to_wide("Subtle (1.35x)").as_ptr());
            AppendMenuW(mag_menu, MF_STRING | m2, 32, to_wide("macOS Default (1.60x)").as_ptr());
            AppendMenuW(mag_menu, MF_STRING | m3, 33, to_wide("Large (1.90x)").as_ptr());
            AppendMenuW(
                menu,
                MF_POPUP,
                mag_menu as usize,
                to_wide("Hover Magnification").as_ptr(),
            );

            // Icon Size Submenu
            let size_menu = CreatePopupMenu();
            let s0 = if (self.config.base_icon_size - 40.0).abs() < 2.0 { MF_CHECKED } else { 0 };
            let s1 = if (self.config.base_icon_size - 48.0).abs() < 2.0 { MF_CHECKED } else { 0 };
            let s2 = if (self.config.base_icon_size - 56.0).abs() < 2.0 { MF_CHECKED } else { 0 };
            let s3 = if (self.config.base_icon_size - 64.0).abs() < 2.0 { MF_CHECKED } else { 0 };
            AppendMenuW(size_menu, MF_STRING | s0, 40, to_wide("Compact (40 px)").as_ptr());
            AppendMenuW(size_menu, MF_STRING | s1, 41, to_wide("Medium (48 px)").as_ptr());
            AppendMenuW(size_menu, MF_STRING | s2, 42, to_wide("Large (56 px)").as_ptr());
            AppendMenuW(size_menu, MF_STRING | s3, 43, to_wide("Extra Large (64 px)").as_ptr());
            AppendMenuW(menu, MF_POPUP, size_menu as usize, to_wide("Icon Size").as_ptr());

            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            AppendMenuW(menu, MF_STRING, 25, to_wide("Open Task Manager").as_ptr());
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            AppendMenuW(menu, MF_STRING, 99, to_wide("Exit WinDock").as_ptr());

            SetForegroundWindow(self.hwnd);
            let cmd = TrackPopupMenu(
                menu,
                TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
                screen_x,
                screen_y,
                0,
                self.hwnd,
                null(),
            ) as usize;
            DestroyMenu(menu);

            self.execute_menu_command(item_idx, cmd);
        }
    }

    fn execute_menu_command(&mut self, item_idx: Option<usize>, cmd: usize) {
        if cmd == 0 {
            return;
        }
        match cmd {
            10 => toggle_start_menu(),
            20 => {
                self.config.auto_hide = !self.config.auto_hide;
                self.config.save();
                self.apply_system_integration();
            }
            21 => {
                self.config.reserve_appbar_space = !self.config.reserve_appbar_space;
                self.config.save();
                self.apply_system_integration();
            }
            22 => {
                self.config.hide_windows_taskbar = !self.config.hide_windows_taskbar;
                self.config.save();
                self.apply_system_integration();
            }
            23 => self.prompt_pin_file(),
            24 => {
                self.config.populate_actual_system_pins();
                self.config.save();
                self.rebuild_items();
            }
            25 => shell_open("taskmgr.exe"),
            26 => {
                let currently_enabled = is_start_with_windows_enabled();
                set_start_with_windows(!currently_enabled);
            }
            30 => {
                self.config.enable_magnification = false;
                self.config.save();
                self.update_window_geometry();
            }
            31 | 32 | 33 => {
                self.config.enable_magnification = true;
                self.config.magnification_scale = match cmd {
                    31 => 1.35,
                    32 => 1.60,
                    _ => 1.90,
                };
                self.config.save();
                self.update_window_geometry();
            }
            40 | 41 | 42 | 43 => {
                self.config.base_icon_size = match cmd {
                    40 => 40.0,
                    41 => 48.0,
                    42 => 56.0,
                    _ => 64.0,
                };
                self.config.save();
                self.update_window_geometry();
                self.apply_system_integration();
            }
            99 => unsafe {
                DestroyWindow(self.hwnd);
            },
            _ => {
                if let Some(idx) = item_idx {
                    if idx < self.items.len() {
                        if (100..120).contains(&cmd) {
                            let w_i = cmd - 100;
                            if w_i < self.items[idx].windows.len() {
                                focus_window(self.items[idx].windows[w_i].hwnd);
                            }
                            return;
                        }

                        let kind = self.items[idx].kind.clone();
                        if let DockItemKind::App {
                            pinned_index,
                            launch_path,
                            ..
                        } = kind
                        {
                            match cmd {
                                1 => {
                                    self.items[idx].bounce_phase = 0.0;
                                    self.needs_redraw = true;
                                    shell_open(&launch_path);
                                }
                                2 => {
                                    self.pin_path(Path::new(&launch_path));
                                }
                                3 => {
                                    if let Some(p_i) = pinned_index {
                                        if p_i < self.config.pinned_apps.len() {
                                            self.config.pinned_apps.remove(p_i);
                                            self.config.save();
                                            self.rebuild_items();
                                        }
                                    }
                                }
                                4 => {
                                    if let Some(p_i) = pinned_index {
                                        if p_i > 0 && p_i < self.config.pinned_apps.len() {
                                            self.config.pinned_apps.swap(p_i, p_i - 1);
                                            self.config.save();
                                            self.rebuild_items();
                                        }
                                    }
                                }
                                5 => {
                                    if let Some(p_i) = pinned_index {
                                        if p_i + 1 < self.config.pinned_apps.len() {
                                            self.config.pinned_apps.swap(p_i, p_i + 1);
                                            self.config.save();
                                            self.rebuild_items();
                                        }
                                    }
                                }
                                6 => minimize_windows(&self.items[idx].windows),
                                7 => restore_windows(&self.items[idx].windows),
                                8 => close_windows(&self.items[idx].windows),
                                _ => {}
                            }
                        }
                    }
                }
            }
        }
    }

    fn pin_path(&mut self, path: &Path) {
        if let Some(pin) = build_pinned_app_from_path(path) {
            let already = self.config.pinned_apps.iter().any(|p| {
                p.launch_path.eq_ignore_ascii_case(&pin.launch_path)
                    || (!p.match_exe.is_empty() && p.match_exe.eq_ignore_ascii_case(&pin.match_exe))
            });
            if !already {
                self.config.pinned_apps.push(pin);
                self.config.save();
                self.rebuild_items();
            }
        }
    }

    fn prompt_pin_file(&mut self) {
        unsafe {
            let mut file_buf = [0u16; 1024];
            let filter: Vec<u16> = "Applications & Shortcuts (*.exe;*.lnk)\0*.exe;*.lnk\0All Files (*.*)\0*.*\0\0"
                .encode_utf16()
                .collect();
            let title = to_wide("Select Application to Pin to WinDock");

            let mut ofn: OPENFILENAMEW = zeroed();
            ofn.lStructSize = size_of::<OPENFILENAMEW>() as u32;
            ofn.hwndOwner = self.hwnd;
            ofn.lpstrFilter = filter.as_ptr();
            ofn.lpstrFile = file_buf.as_mut_ptr();
            ofn.nMaxFile = file_buf.len() as u32;
            ofn.lpstrTitle = title.as_ptr();
            ofn.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | OFN_NODEREFERENCELINKS;

            if GetOpenFileNameW(&mut ofn) != 0 {
                let path_str = from_wide(&file_buf);
                if !path_str.is_empty() {
                    self.pin_path(Path::new(&path_str));
                }
            }
        }
    }

    fn on_drop_files(&mut self, hdrop: HDROP) {
        unsafe {
            let count = DragQueryFileW(hdrop, 0xFFFF_FFFF, null_mut(), 0);
            let mut buf = [0u16; 1024];
            for i in 0..count {
                let len = DragQueryFileW(hdrop, i, buf.as_mut_ptr(), buf.len() as u32);
                if len > 0 {
                    let s = String::from_utf16_lossy(&buf[..len as usize]);
                    self.pin_path(Path::new(&s));
                }
            }
            DragFinish(hdrop);
        }
    }
}

fn shell_open(target: &str) {
    unsafe {
        let op = to_wide("open");
        let file = to_wide(target);
        ShellExecuteW(0, op.as_ptr(), file.as_ptr(), null(), null(), SW_SHOWNORMAL);
    }
}

fn current_time_strings() -> (String, String) {
    unsafe {
        let mut st = SYSTEMTIME::default();
        GetLocalTime(&mut st);
        let time_str = format!("{:02}:{:02}", st.wHour, st.wMinute);
        let day_name = match st.wDayOfWeek {
            0 => "Sun",
            1 => "Mon",
            2 => "Tue",
            3 => "Wed",
            4 => "Thu",
            5 => "Fri",
            _ => "Sat",
        };
        let month_name = match st.wMonth {
            1 => "Jan",
            2 => "Feb",
            3 => "Mar",
            4 => "Apr",
            5 => "May",
            6 => "Jun",
            7 => "Jul",
            8 => "Aug",
            9 => "Sep",
            10 => "Oct",
            11 => "Nov",
            _ => "Dec",
        };
        let date_str = format!("{}, {} {}", day_name, month_name, st.wDay);
        (time_str, date_str)
    }
}

fn current_battery_info() -> (u8, bool) {
    unsafe {
        let mut sps = SYSTEM_POWER_STATUS::default();
        if GetSystemPowerStatus(&mut sps) != 0 {
            let pct = if sps.BatteryLifePercent <= 100 {
                sps.BatteryLifePercent
            } else {
                100
            };
            let charging = sps.ACLineStatus == 1 || (sps.BatteryFlag & 8) != 0;
            (pct, charging)
        } else {
            (100, false)
        }
    }
}

fn truncate_str(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars).collect();
        out.push('…');
        out
    }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: UINT, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let state_ptr = G_STATE;
    if state_ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let state = &mut *state_ptr;

    match msg {
        WM_MOUSEACTIVATE => {
            // Prevent the dock from stealing focus when clicked so the Windows 10 Start Menu
            // and active desktop windows behave seamlessly!
            MA_NOACTIVATE
        }
        WM_TIMER => {
            if wparam == TIMER_ANIM {
                state.tick_animation();
            } else if wparam == TIMER_POLL {
                state.poll_running_windows(false);
            }
            0
        }
        WM_MOUSEMOVE => {
            SetCursor(LoadCursorW(0, IDC_HAND));
            0
        }
        WM_LBUTTONUP => {
            let x = (lparam & 0xFFFF) as i16 as f32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as f32;
            state.on_left_click(x, y);
            0
        }
        WM_RBUTTONUP => {
            let x = (lparam & 0xFFFF) as i16 as f32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as f32;
            state.on_right_click(x, y);
            0
        }
        WM_DROPFILES => {
            state.on_drop_files(wparam as HDROP);
            0
        }
        WM_DISPLAYCHANGE | WM_DPICHANGED => {
            let dpi = GetDpiForWindow(hwnd);
            if dpi > 0 {
                state.dpi_scale = (dpi as f32) / 96.0;
            }
            state.update_window_geometry();
            state.apply_system_integration();
            0
        }
        WM_DESTROY => {
            KillTimer(hwnd, TIMER_ANIM);
            KillTimer(hwnd, TIMER_POLL);
            restore_taskbar();
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe extern "system" fn unhandled_exception_filter(_info: *const std::ffi::c_void) -> LONG {
    restore_taskbar();
    1 // EXCEPTION_EXECUTE_HANDLER
}

fn run_watchdog(target_pid: u32) {
    unsafe {
        let hproc = OpenProcess(SYNCHRONIZE, 0, target_pid);
        if hproc != 0 {
            WaitForSingleObject(hproc, INFINITE);
            CloseHandle(hproc);
        }
        Sleep(200);
        let class_name = to_wide("WinDock_NativeRustWindowClass");
        if FindWindowW(class_name.as_ptr(), null()) == 0 {
            restore_taskbar();
        }
    }
}

fn spawn_taskbar_watchdog(my_pid: u32) {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe)
            .arg("--watchdog")
            .arg(my_pid.to_string())
            .spawn();
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() >= 2 {
        if args[1] == "--restore-taskbar" {
            restore_taskbar();
            return;
        }
        if args[1] == "--watchdog" {
            if let Some(pid_str) = args.get(2) {
                if let Ok(target_pid) = pid_str.parse::<u32>() {
                    run_watchdog(target_pid);
                }
            }
            return;
        }
    }

    // Always restore the native Windows 10 taskbar on Rust panic or Win32 SEH crash
    std::panic::set_hook(Box::new(|_| {
        restore_taskbar();
    }));

    unsafe {
        SetUnhandledExceptionFilter(Some(unhandled_exception_filter));
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(null_mut(), COINIT_APARTMENTTHREADED);

        let class_name = to_wide("WinDock_NativeRustWindowClass");

        // Automatically replace/terminate any older or hung WinDock instance so the user never gets stuck
        let my_pid = GetCurrentProcessId();
        let mut existing = FindWindowW(class_name.as_ptr(), null());
        while existing != 0 {
            let mut pid: DWORD = 0;
            GetWindowThreadProcessId(existing, &mut pid);
            if pid != 0 && pid != my_pid {
                let hproc = OpenProcess(PROCESS_TERMINATE, 0, pid);
                if hproc != 0 {
                    TerminateProcess(hproc, 0);
                    CloseHandle(hproc);
                    Sleep(60);
                }
            }
            existing = FindWindowExW(0, existing, class_name.as_ptr(), null());
        }

        let mutex_name = to_wide("WinDock_Rust_SingleInstance_Mutex_v3");
        let mutex = CreateMutexW(null(), 1, mutex_name.as_ptr());
        if mutex != 0 && GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }

        // Spawn lightweight 0%-CPU watchdog that restores the native Windows 10 taskbar
        // automatically if WinDock ever crashes or is force-killed
        spawn_taskbar_watchdog(my_pid);

        // If "Start with Windows" was enabled previously, update the registry path to this executable
        if is_start_with_windows_enabled() {
            set_start_with_windows(true);
        }

        let hinstance = GetModuleHandleW(null());

        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: 0,
            hCursor: LoadCursorW(0, IDC_ARROW),
            hbrBackground: 0,
            lpszMenuName: null(),
            lpszClassName: class_name.as_ptr(),
            hIconSm: 0,
        };
        RegisterClassExW(&wc);

        let screen_w = GetSystemMetrics(SM_CXSCREEN).max(320);
        let screen_h = GetSystemMetrics(SM_CYSCREEN).max(240);
        let init_h = 170;

        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_ACCEPTFILES,
            class_name.as_ptr(),
            to_wide("WinDock").as_ptr(),
            WS_POPUP | WS_VISIBLE | WS_CLIPSIBLINGS,
            0,
            screen_h - init_h,
            screen_w,
            init_h,
            0,
            0,
            hinstance,
            null_mut(),
        );
        if hwnd == 0 {
            restore_taskbar();
            return;
        }

        DragAcceptFiles(hwnd, 1);

        let mut boxed_state = Box::new(DockState::new(hwnd));
        G_STATE = &mut *boxed_state as *mut DockState;

        boxed_state.update_window_geometry();
        boxed_state.apply_system_integration();
        boxed_state.rebuild_items();
        boxed_state.render_and_present();

        // 60fps animation timer (only redraws when state changes; 0% CPU when idle)
        SetTimer(hwnd, TIMER_ANIM, 15, null());
        // Window tracker poll timer (every 500ms)
        SetTimer(hwnd, TIMER_POLL, 500, null());

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, 0, 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        restore_taskbar();
        G_STATE = null_mut();
        if mutex != 0 {
            CloseHandle(mutex);
        }
    }
}
