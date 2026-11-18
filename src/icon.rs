use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::null_mut;

use crate::win32::*;

pub const ICON_BITMAP_SIZE: usize = 64;

#[derive(Clone)]
pub struct IconBitmap {
    pub width: usize,
    pub height: usize,
    /// Premultiplied ARGB pixels (0xAA_RR_GG_BB)
    pub pixels: Vec<u32>,
}

pub struct IconCache {
    by_path: HashMap<String, IconBitmap>,
    by_hwnd: HashMap<HWND, IconBitmap>,
    pub start_icon: IconBitmap,
    pub settings_icon: IconBitmap,
    pub fallback_icon: IconBitmap,
}

impl IconCache {
    pub fn new() -> Self {
        Self {
            by_path: HashMap::new(),
            by_hwnd: HashMap::new(),
            start_icon: create_start_icon(),
            settings_icon: create_settings_icon(),
            fallback_icon: create_fallback_icon(),
        }
    }

    pub fn get_icon_for_item(&mut self, path: Option<&str>, hwnd: HWND) -> IconBitmap {
        if let Some(p) = path {
            if !p.is_empty() {
                let key = p.to_lowercase();
                if let Some(cached) = self.by_path.get(&key) {
                    return cached.clone();
                }
                if let Some(bmp) = extract_icon_from_path(p) {
                    self.by_path.insert(key, bmp.clone());
                    return bmp;
                }
            }
        }

        if hwnd != 0 {
            if let Some(cached) = self.by_hwnd.get(&hwnd) {
                return cached.clone();
            }
            if let Some(bmp) = extract_icon_from_hwnd(hwnd) {
                self.by_hwnd.insert(hwnd, bmp.clone());
                if let Some(p) = path {
                    if !p.is_empty() {
                        self.by_path.insert(p.to_lowercase(), bmp.clone());
                    }
                }
                return bmp;
            }
        }

        self.fallback_icon.clone()
    }

    pub fn get_icon_for_running_window(&mut self, hwnd: HWND, child_hwnd: HWND, exe_path: &str) -> IconBitmap {
        if hwnd != 0 {
            if let Some(cached) = self.by_hwnd.get(&hwnd) {
                return cached.clone();
            }
        }

        // 1. Try direct window icon first (handles custom app icons, Chrome profiles, UWP windows)
        if let Some(bmp) = extract_icon_from_hwnd(hwnd) {
            if hwnd != 0 {
                self.by_hwnd.insert(hwnd, bmp.clone());
            }
            return bmp;
        }

        // 2. If UWP frame host, try the inner CoreWindow handle
        if child_hwnd != 0 && child_hwnd != hwnd {
            if let Some(bmp) = extract_icon_from_hwnd(child_hwnd) {
                if hwnd != 0 {
                    self.by_hwnd.insert(hwnd, bmp.clone());
                }
                return bmp;
            }
        }

        // 3. Try executable path via Shell ImageList
        self.get_icon_for_item(Some(exe_path), hwnd)
    }
}

fn extract_icon_from_path(path: &str) -> Option<IconBitmap> {
    if path.is_empty() {
        return None;
    }
    unsafe {
        let wide = to_wide(path);

        // Method 1: PrivateExtractIconsW (64x64 crisp high-DPI icon directly from .exe / .dll / .ico without COM/ImageList)
        let mut hicon64: HICON = 0;
        let mut icon_id: UINT = 0;
        let extracted = PrivateExtractIconsW(
            wide.as_ptr(),
            0,
            ICON_BITMAP_SIZE as i32,
            ICON_BITMAP_SIZE as i32,
            &mut hicon64,
            &mut icon_id,
            1,
            0,
        );
        if extracted > 0 && hicon64 != 0 && hicon64 != -1 {
            let bmp = hicon_to_bitmap(hicon64);
            DestroyIcon(hicon64);
            if bmp.is_some() {
                return bmp;
            }
        }

        // Method 2: SHGetFileInfoW with SHGFI_ICON | SHGFI_LARGEICON (handles .lnk shortcuts and shell items)
        let mut sfi2 = SHFILEINFOW::default();
        let res2 = SHGetFileInfoW(
            wide.as_ptr(),
            0,
            &mut sfi2,
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        );
        if res2 != 0 && sfi2.hIcon != 0 {
            let bmp = hicon_to_bitmap(sfi2.hIcon);
            DestroyIcon(sfi2.hIcon);
            if bmp.is_some() {
                return bmp;
            }
        }

        // Method 3: ExtractIconExW fallback
        let mut large_icon: HICON = 0;
        let mut small_icon: HICON = 0;
        let count = ExtractIconExW(wide.as_ptr(), 0, &mut large_icon, &mut small_icon, 1);
        if count > 0 {
            let target = if large_icon != 0 { large_icon } else { small_icon };
            let bmp = if target != 0 { hicon_to_bitmap(target) } else { None };
            if large_icon != 0 {
                DestroyIcon(large_icon);
            }
            if small_icon != 0 {
                DestroyIcon(small_icon);
            }
            if bmp.is_some() {
                return bmp;
            }
        }
    }
    None
}

fn extract_icon_from_hwnd(hwnd: HWND) -> Option<IconBitmap> {
    if hwnd == 0 {
        return None;
    }
    unsafe {
        let mut hicon: usize = 0;

        if SendMessageTimeoutW(
            hwnd,
            WM_GETICON,
            ICON_BIG,
            0,
            SMTO_ABORTIFHUNG,
            60,
            &mut hicon,
        ) == 0
        {
            hicon = 0;
        }
        if hicon == 0 {
            hicon = GetClassLongPtrW(hwnd, GCLP_HICON);
        }
        if hicon == 0 {
            if SendMessageTimeoutW(
                hwnd,
                WM_GETICON,
                ICON_SMALL2,
                0,
                SMTO_ABORTIFHUNG,
                60,
                &mut hicon,
            ) == 0
            {
                hicon = 0;
            }
        }
        if hicon == 0 {
            hicon = GetClassLongPtrW(hwnd, GCLP_HICONSM);
        }

        if hicon != 0 {
            return hicon_to_bitmap(hicon as HICON);
        }
    }
    None
}

/// Renders an HICON into a 64x64 premultiplied ARGB bitmap, handling both 32-bit alpha icons
/// and legacy masked icons cleanly.
fn hicon_to_bitmap(hicon: HICON) -> Option<IconBitmap> {
    if hicon == 0 {
        return None;
    }
    let size = ICON_BITMAP_SIZE;
    unsafe {
        let hdc_screen = GetDC(0);
        let hdc = CreateCompatibleDC(hdc_screen);

        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = size as i32;
        bmi.bmiHeader.biHeight = -(size as i32); // Top-down DIB
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;

        let mut bits_ptr: *mut c_void = null_mut();
        let hbm = CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits_ptr, 0, 0);
        if hbm == 0 || bits_ptr.is_null() {
            DeleteDC(hdc);
            ReleaseDC(0, hdc_screen);
            return None;
        }

        let old_bm = SelectObject(hdc, hbm);
        let slice = std::slice::from_raw_parts_mut(bits_ptr as *mut u32, size * size);

        // Clear to transparent black
        slice.fill(0);
        DrawIconEx(
            hdc,
            0,
            0,
            hicon,
            size as i32,
            size as i32,
            0,
            0,
            DI_NORMAL,
        );

        let mut out_pixels = vec![0u32; size * size];
        let mut has_alpha = false;
        let mut has_visible_rgb = false;

        for &px in slice.iter() {
            let a = (px >> 24) & 0xFF;
            let rgb = px & 0x00FF_FFFF;
            if a > 0 {
                has_alpha = true;
            }
            if rgb > 0 {
                has_visible_rgb = true;
            }
        }

        if has_alpha {
            for (i, &px) in slice.iter().enumerate() {
                let a = (px >> 24) & 0xFF;
                let r = (px >> 16) & 0xFF;
                let g = (px >> 8) & 0xFF;
                let b = px & 0xFF;
                let pr = (r * a + 127) / 255;
                let pg = (g * a + 127) / 255;
                let pb = (b * a + 127) / 255;
                out_pixels[i] = (a << 24) | (pr << 16) | (pg << 8) | pb;
            }
        } else if has_visible_rgb {
            // Legacy GDI icon without alpha channel: recover alpha by comparing black vs white background
            let black_copy = slice.to_vec();
            slice.fill(0x00FF_FFFF); // Opaque white RGB
            DrawIconEx(
                hdc,
                0,
                0,
                hicon,
                size as i32,
                size as i32,
                0,
                0,
                DI_NORMAL,
            );
            for i in 0..(size * size) {
                let pb_px = black_copy[i];
                let pw_px = slice[i];
                let rb = ((pb_px >> 16) & 0xFF) as i32;
                let gb = ((pb_px >> 8) & 0xFF) as i32;
                let bb = (pb_px & 0xFF) as i32;

                let rw = ((pw_px >> 16) & 0xFF) as i32;
                let gw = ((pw_px >> 8) & 0xFF) as i32;
                let bw = (pw_px & 0xFF) as i32;

                let diff = ((rw - rb) + (gw - gb) + (bw - bb)) / 3;
                let a = (255 - diff).clamp(0, 255) as u32;
                if a > 0 {
                    out_pixels[i] = (a << 24) | ((rb as u32) << 16) | ((gb as u32) << 8) | (bb as u32);
                }
            }
        }

        SelectObject(hdc, old_bm);
        DeleteObject(hbm);
        DeleteDC(hdc);
        ReleaseDC(0, hdc_screen);

        if !has_alpha && !has_visible_rgb {
            return None;
        }

        Some(IconBitmap {
            width: size,
            height: size,
            pixels: out_pixels,
        })
    }
}

fn premultiply(a: u8, r: u8, g: u8, b: u8) -> u32 {
    let a32 = a as u32;
    let pr = (r as u32 * a32 + 127) / 255;
    let pg = (g as u32 * a32 + 127) / 255;
    let pb = (b as u32 * a32 + 127) / 255;
    (a32 << 24) | (pr << 16) | (pg << 8) | pb
}

fn rounded_rect_sdf(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32, radius: f32) -> f32 {
    let cx = (x0 + x1) * 0.5;
    let cy = (y0 + y1) * 0.5;
    let hx = (x1 - x0) * 0.5 - radius;
    let hy = (y1 - y0) * 0.5 - radius;
    let dx = (px - cx).abs() - hx;
    let dy = (py - cy).abs() - hy;
    let outside = (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt();
    let inside = dx.max(dy).min(0.0);
    outside + inside - radius
}

/// Crisp vector-rendered Windows Start Icon (64x64)
pub fn create_start_icon() -> IconBitmap {
    let size = ICON_BITMAP_SIZE;
    let mut pixels = vec![0u32; size * size];

    for y in 0..size {
        for x in 0..size {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;

            // Outer rounded squircle tile
            let d_tile = rounded_rect_sdf(fx, fy, 4.0, 4.0, 60.0, 60.0, 14.0);
            if d_tile < 1.0 {
                let cov = (0.5 - d_tile).clamp(0.0, 1.0);
                let t = (fx + fy) / 128.0;
                // Deep Azure gradient
                let mut r = 37.0 * (1.0 - t) + 24.0 * t;
                let mut g = 115.0 * (1.0 - t) + 75.0 * t;
                let mut b = 245.0 * (1.0 - t) + 210.0 * t;

                // Subtle white inner border highlight
                if d_tile > -1.6 {
                    let border_t = ((d_tile + 1.6) / 1.6).clamp(0.0, 1.0) * 0.35;
                    r = r * (1.0 - border_t) + 255.0 * border_t;
                    g = g * (1.0 - border_t) + 255.0 * border_t;
                    b = b * (1.0 - border_t) + 255.0 * border_t;
                }

                // 4 crisp white Windows panes inside
                let panes = [
                    (16.0, 16.0, 30.5, 30.5),
                    (33.5, 16.0, 48.0, 30.5),
                    (16.0, 33.5, 30.5, 48.0),
                    (33.5, 33.5, 48.0, 48.0),
                ];
                let mut pane_cov: f32 = 0.0;
                for &(x0, y0, x1, y1) in &panes {
                    let dp = rounded_rect_sdf(fx, fy, x0, y0, x1, y1, 2.5);
                    if dp < 0.8 {
                        pane_cov = pane_cov.max((0.5 - dp).clamp(0.0, 1.0));
                    }
                }

                r = r * (1.0 - pane_cov) + 255.0 * pane_cov;
                g = g * (1.0 - pane_cov) + 255.0 * pane_cov;
                b = b * (1.0 - pane_cov) + 255.0 * pane_cov;

                let alpha = (cov * 255.0).round() as u8;
                pixels[y * size + x] = premultiply(alpha, r as u8, g as u8, b as u8);
            }
        }
    }

    IconBitmap {
        width: size,
        height: size,
        pixels,
    }
}

/// Crisp vector-rendered Settings Gear Icon (64x64)
pub fn create_settings_icon() -> IconBitmap {
    let size = ICON_BITMAP_SIZE;
    let mut pixels = vec![0u32; size * size];

    for y in 0..size {
        for x in 0..size {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;

            let d_tile = rounded_rect_sdf(fx, fy, 4.0, 4.0, 60.0, 60.0, 14.0);
            if d_tile < 1.0 {
                let cov = (0.5 - d_tile).clamp(0.0, 1.0);
                let t = fy / 64.0;
                let mut r = 68.0 * (1.0 - t) + 45.0 * t;
                let mut g = 75.0 * (1.0 - t) + 50.0 * t;
                let mut b = 92.0 * (1.0 - t) + 64.0 * t;

                // Gear geometry centered at (32, 32)
                let dx = fx - 32.0;
                let dy = fy - 32.0;
                let dist = (dx * dx + dy * dy).sqrt();
                let angle = dy.atan2(dx);
                let teeth = (angle * 8.0).cos();
                let outer_r = 16.5 + teeth.max(0.0) * 3.2;
                let inner_r = 7.5;

                let d_gear = (dist - outer_r).max(inner_r - dist);
                if d_gear < 0.8 {
                    let g_cov = (0.5 - d_gear).clamp(0.0, 1.0);
                    r = r * (1.0 - g_cov) + 235.0 * g_cov;
                    g = g * (1.0 - g_cov) + 240.0 * g_cov;
                    b = b * (1.0 - g_cov) + 248.0 * g_cov;
                }

                let alpha = (cov * 255.0).round() as u8;
                pixels[y * size + x] = premultiply(alpha, r as u8, g as u8, b as u8);
            }
        }
    }

    IconBitmap {
        width: size,
        height: size,
        pixels,
    }
}

pub fn create_fallback_icon() -> IconBitmap {
    let size = ICON_BITMAP_SIZE;
    let mut pixels = vec![0u32; size * size];

    for y in 0..size {
        for x in 0..size {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            let d_tile = rounded_rect_sdf(fx, fy, 4.0, 4.0, 60.0, 60.0, 14.0);
            if d_tile < 1.0 {
                let cov = (0.5 - d_tile).clamp(0.0, 1.0);
                let t = (fx + fy) / 128.0;
                let mut r = 79.0 * (1.0 - t) + 49.0 * t;
                let mut g = 140.0 * (1.0 - t) + 95.0 * t;
                let mut b = 255.0 * (1.0 - t) + 210.0 * t;

                // Inner application window frame
                let d_win = rounded_rect_sdf(fx, fy, 14.0, 16.0, 50.0, 48.0, 5.0);
                if d_win.abs() < 1.3 || (d_win < 0.0 && (fy - 23.0).abs() < 1.1) {
                    r = 250.0;
                    g = 252.0;
                    b = 255.0;
                }

                let alpha = (cov * 255.0).round() as u8;
                pixels[y * size + x] = premultiply(alpha, r as u8, g as u8, b as u8);
            }
        }
    }

    IconBitmap {
        width: size,
        height: size,
        pixels,
    }
}
