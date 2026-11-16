use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::null_mut;

use crate::icon::IconBitmap;
use crate::win32::*;

pub struct RenderSurface {
    pub width: i32,
    pub height: i32,
    pub hdc_mem: HDC,
    pub hbm: HBITMAP,
    pub old_bm: HGDIOBJ,
    pub pixels: *mut u32,
    // Small scratch surface for crisp GDI text alpha rendering
    text_hdc: HDC,
    text_hbm: HBITMAP,
    text_old_bm: HGDIOBJ,
    text_pixels: *mut u32,
    text_w: i32,
    text_h: i32,
    font_main: HFONT,
    font_sub: HFONT,
}

impl RenderSurface {
    pub fn new(width: i32, height: i32, dpi_scale: f32) -> Self {
        unsafe {
            let hdc_screen = GetDC(0);
            let hdc_mem = CreateCompatibleDC(hdc_screen);

            let mut bmi = BITMAPINFO::default();
            bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            bmi.bmiHeader.biWidth = width;
            bmi.bmiHeader.biHeight = -height; // Top-down DIB
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            bmi.bmiHeader.biCompression = BI_RGB;

            let mut pixels_ptr: *mut c_void = null_mut();
            let hbm = CreateDIBSection(hdc_mem, &bmi, DIB_RGB_COLORS, &mut pixels_ptr, 0, 0);
            let old_bm = SelectObject(hdc_mem, hbm);

            // Text scratch surface (420 x 48)
            let text_w = 420;
            let text_h = 48;
            let text_hdc = CreateCompatibleDC(hdc_screen);
            let mut text_bmi = BITMAPINFO::default();
            text_bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            text_bmi.bmiHeader.biWidth = text_w;
            text_bmi.bmiHeader.biHeight = -text_h;
            text_bmi.bmiHeader.biPlanes = 1;
            text_bmi.bmiHeader.biBitCount = 32;
            text_bmi.bmiHeader.biCompression = BI_RGB;

            let mut text_ptr: *mut c_void = null_mut();
            let text_hbm = CreateDIBSection(text_hdc, &text_bmi, DIB_RGB_COLORS, &mut text_ptr, 0, 0);
            let text_old_bm = SelectObject(text_hdc, text_hbm);
            SetBkMode(text_hdc, TRANSPARENT);
            SetTextColor(text_hdc, 0x00FF_FFFF);

            let face = to_wide("Segoe UI");
            let main_h = -((13.5 * dpi_scale).round() as i32);
            let sub_h = -((10.5 * dpi_scale).round() as i32);

            let font_main = CreateFontW(
                main_h,
                0,
                0,
                0,
                FW_SEMIBOLD,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                0,
                0,
                ANTIALIASED_QUALITY,
                0,
                face.as_ptr(),
            );
            let font_sub = CreateFontW(
                sub_h,
                0,
                0,
                0,
                FW_NORMAL,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                0,
                0,
                ANTIALIASED_QUALITY,
                0,
                face.as_ptr(),
            );

            ReleaseDC(0, hdc_screen);

            Self {
                width,
                height,
                hdc_mem,
                hbm,
                old_bm,
                pixels: pixels_ptr as *mut u32,
                text_hdc,
                text_hbm,
                text_old_bm,
                text_pixels: text_ptr as *mut u32,
                text_w,
                text_h,
                font_main,
                font_sub,
            }
        }
    }

    #[inline]
    pub fn buf_mut(&mut self) -> &mut [u32] {
        unsafe { std::slice::from_raw_parts_mut(self.pixels, (self.width * self.height) as usize) }
    }

    pub fn clear(&mut self) {
        self.buf_mut().fill(0);
    }

    /// Draws an anti-aliased rounded rectangle with vertical gradient, optional 1px border, and optional drop shadow
    #[allow(clippy::too_many_arguments)]
    pub fn draw_glass_pill(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        radius: f32,
        top_rgba: (u8, u8, u8, u8),
        bot_rgba: (u8, u8, u8, u8),
        border_top_rgba: (u8, u8, u8, u8),
        border_bot_rgba: (u8, u8, u8, u8),
        shadow_radius: f32,
        shadow_alpha: f32,
    ) {
        let w = self.width;
        let h = self.height;
        let pad = (shadow_radius + 2.0).ceil() as i32;
        let min_x = ((x0 as i32) - pad).max(0);
        let max_x = ((x1 as i32) + pad).min(w - 1);
        let min_y = ((y0 as i32) - pad).max(0);
        let max_y = ((y1 as i32) + pad + 4).min(h - 1);

        let cx = (x0 + x1) * 0.5;
        let cy = (y0 + y1) * 0.5;
        let hx = (x1 - x0) * 0.5 - radius;
        let hy = (y1 - y0) * 0.5 - radius;
        let pill_h = (y1 - y0).max(1.0);

        let buf = unsafe { std::slice::from_raw_parts_mut(self.pixels, (w * h) as usize) };

        for py in min_y..=max_y {
            let fy = py as f32 + 0.5;
            let ty = ((fy - y0) / pill_h).clamp(0.0, 1.0);
            let row_offset = (py * w) as usize;

            for px in min_x..=max_x {
                let fx = px as f32 + 0.5;

                // 1. Soft drop shadow (offset 3px downward)
                if shadow_radius > 0.5 {
                    let sdx = (fx - cx).abs() - hx;
                    let sdy = (fy - 3.0 - cy).abs() - hy;
                    let s_out = (sdx.max(0.0).powi(2) + sdy.max(0.0).powi(2)).sqrt();
                    let s_in = sdx.max(sdy).min(0.0);
                    let s_dist = s_out + s_in - radius;
                    if s_dist > -1.0 && s_dist < shadow_radius {
                        let norm = (s_dist.max(0.0) / shadow_radius).clamp(0.0, 1.0);
                        let falloff = (1.0 - norm) * (1.0 - norm);
                        let sa = (falloff * shadow_alpha * 255.0) as u32;
                        if sa > 0 {
                            let idx = row_offset + px as usize;
                            buf[idx] = blend_premul(buf[idx], sa << 24);
                        }
                    }
                }

                // 2. Pill body + specular border
                let dx = (fx - cx).abs() - hx;
                let dy = (fy - cy).abs() - hy;
                let outside = (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt();
                let inside = dx.max(dy).min(0.0);
                let dist = outside + inside - radius;

                if dist < 0.75 {
                    let cov = (0.5 - dist).clamp(0.0, 1.0);

                    let mut r = lerp_u8(top_rgba.0, bot_rgba.0, ty);
                    let mut g = lerp_u8(top_rgba.1, bot_rgba.1, ty);
                    let mut b = lerp_u8(top_rgba.2, bot_rgba.2, ty);
                    let mut a = lerp_u8(top_rgba.3, bot_rgba.3, ty);

                    // 1.2px anti-aliased inner glass border
                    if border_top_rgba.3 > 0 && dist > -1.4 {
                        let bt = ((dist + 1.4) / 1.4).clamp(0.0, 1.0);
                        let br = lerp_u8(border_top_rgba.0, border_bot_rgba.0, ty);
                        let bg = lerp_u8(border_top_rgba.1, border_bot_rgba.1, ty);
                        let bb = lerp_u8(border_top_rgba.2, border_bot_rgba.2, ty);
                        let ba = (lerp_u8(border_top_rgba.3, border_bot_rgba.3, ty) * bt) / 255.0;
                        r = r * (1.0 - ba) + br * ba;
                        g = g * (1.0 - ba) + bg * ba;
                        b = b * (1.0 - ba) + bb * ba;
                        a = (a + (255.0 - a) * ba).min(255.0);
                    }

                    let final_a = (a * cov).round() as u32;
                    if final_a > 0 {
                        let pr = ((r as u32) * final_a + 127) / 255;
                        let pg = ((g as u32) * final_a + 127) / 255;
                        let pb = ((b as u32) * final_a + 127) / 255;
                        let src = (final_a << 24) | (pr << 16) | (pg << 8) | pb;
                        let idx = row_offset + px as usize;
                        buf[idx] = blend_premul(buf[idx], src);
                    }
                }
            }
        }
    }

    /// Bilinearly samples and composites a 64x64 premultiplied ARGB icon at floating-point bounds
    pub fn draw_icon(&mut self, icon: &IconBitmap, dst_x: f32, dst_y: f32, dst_w: f32, dst_h: f32) {
        if dst_w <= 1.0 || dst_h <= 1.0 {
            return;
        }
        let w = self.width;
        let h = self.height;
        let min_x = (dst_x.floor() as i32).max(0);
        let max_x = ((dst_x + dst_w).ceil() as i32).min(w - 1);
        let min_y = (dst_y.floor() as i32).max(0);
        let max_y = ((dst_y + dst_h).ceil() as i32).min(h - 1);

        let src_w = icon.width as f32;
        let src_h = icon.height as f32;
        let inv_w = src_w / dst_w;
        let inv_h = src_h / dst_h;
        let max_sx = (icon.width - 1) as i32;
        let max_sy = (icon.height - 1) as i32;
        let stride = icon.width;

        let buf = unsafe { std::slice::from_raw_parts_mut(self.pixels, (w * h) as usize) };

        for py in min_y..=max_y {
            let sy = ((py as f32 + 0.5 - dst_y) * inv_h - 0.5).clamp(0.0, (icon.height - 1) as f32);
            let y0 = sy.floor() as i32;
            let y1 = (y0 + 1).min(max_sy);
            let fy = ((sy - y0 as f32) * 256.0) as u32;
            let ify = 256 - fy;

            let row0 = (y0 as usize) * stride;
            let row1 = (y1 as usize) * stride;
            let dst_row = (py * w) as usize;

            for px in min_x..=max_x {
                let sx = ((px as f32 + 0.5 - dst_x) * inv_w - 0.5).clamp(0.0, (icon.width - 1) as f32);
                let x0 = sx.floor() as i32;
                let x1 = (x0 + 1).min(max_sx);
                let fx = ((sx - x0 as f32) * 256.0) as u32;
                let ifx = 256 - fx;

                let p00 = icon.pixels[row0 + x0 as usize];
                let p10 = icon.pixels[row0 + x1 as usize];
                let p01 = icon.pixels[row1 + x0 as usize];
                let p11 = icon.pixels[row1 + x1 as usize];

                if (p00 | p10 | p01 | p11) == 0 {
                    continue;
                }

                let w00 = ifx * ify;
                let w10 = fx * ify;
                let w01 = ifx * fy;
                let w11 = fx * fy;

                let a = (((p00 >> 24) & 0xFF) * w00
                    + ((p10 >> 24) & 0xFF) * w10
                    + ((p01 >> 24) & 0xFF) * w01
                    + ((p11 >> 24) & 0xFF) * w11)
                    >> 16;
                if a == 0 {
                    continue;
                }
                let r = (((p00 >> 16) & 0xFF) * w00
                    + ((p10 >> 16) & 0xFF) * w10
                    + ((p01 >> 16) & 0xFF) * w01
                    + ((p11 >> 16) & 0xFF) * w11)
                    >> 16;
                let g = (((p00 >> 8) & 0xFF) * w00
                    + ((p10 >> 8) & 0xFF) * w10
                    + ((p01 >> 8) & 0xFF) * w01
                    + ((p11 >> 8) & 0xFF) * w11)
                    >> 16;
                let b = ((p00 & 0xFF) * w00
                    + (p10 & 0xFF) * w10
                    + (p01 & 0xFF) * w01
                    + (p11 & 0xFF) * w11)
                    >> 16;

                let src = (a << 24) | (r << 16) | (g << 8) | b;
                let idx = dst_row + px as usize;
                buf[idx] = blend_premul(buf[idx], src);
            }
        }
    }

    pub fn measure_text(&self, text: &str, use_sub_font: bool) -> (i32, i32) {
        unsafe {
            let font = if use_sub_font { self.font_sub } else { self.font_main };
            SelectObject(self.text_hdc, font);
            let wide = to_wide(text);
            let mut rc = RECT {
                left: 0,
                top: 0,
                right: self.text_w,
                bottom: self.text_h,
            };
            DrawTextW(
                self.text_hdc,
                wide.as_ptr(),
                (wide.len().saturating_sub(1)) as i32,
                &mut rc,
                DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX,
            );
            (
                (rc.right - rc.left).clamp(1, self.text_w),
                (rc.bottom - rc.top).clamp(1, self.text_h),
            )
        }
    }

    /// Renders crisp Segoe UI text centered at `(center_x, top_y)` with full per-pixel alpha
    pub fn draw_text_centered(
        &mut self,
        text: &str,
        center_x: f32,
        top_y: f32,
        color_rgb: (u8, u8, u8),
        alpha: u8,
        use_sub_font: bool,
    ) {
        let (tw, th) = self.measure_text(text, use_sub_font);
        let tw = tw.min(self.text_w);
        let th = th.min(self.text_h);

        unsafe {
            let font = if use_sub_font { self.font_sub } else { self.font_main };
            SelectObject(self.text_hdc, font);

            let text_slice =
                std::slice::from_raw_parts_mut(self.text_pixels, (self.text_w * self.text_h) as usize);
            for y in 0..th {
                let row = (y * self.text_w) as usize;
                text_slice[row..row + tw as usize].fill(0);
            }

            let wide = to_wide(text);
            let mut rc = RECT {
                left: 0,
                top: 0,
                right: tw,
                bottom: th,
            };
            DrawTextW(
                self.text_hdc,
                wide.as_ptr(),
                (wide.len().saturating_sub(1)) as i32,
                &mut rc,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );

            let dst_x0 = (center_x - tw as f32 * 0.5).round() as i32;
            let dst_y0 = top_y.round() as i32;
            let w = self.width;
            let h = self.height;
            let buf = std::slice::from_raw_parts_mut(self.pixels, (w * h) as usize);

            let cr = color_rgb.0 as u32;
            let cg = color_rgb.1 as u32;
            let cb = color_rgb.2 as u32;
            let ca = alpha as u32;

            for sy in 0..th {
                let dy = dst_y0 + sy;
                if dy < 0 || dy >= h {
                    continue;
                }
                let src_row = (sy * self.text_w) as usize;
                let dst_row = (dy * w) as usize;

                for sx in 0..tw {
                    let dx = dst_x0 + sx;
                    if dx < 0 || dx >= w {
                        continue;
                    }
                    let px = text_slice[src_row + sx as usize];
                    let lum = (((px >> 16) & 0xFF) + ((px >> 8) & 0xFF) + (px & 0xFF)) / 3;
                    if lum == 0 {
                        continue;
                    }
                    let a = (lum * ca + 127) / 255;
                    if a == 0 {
                        continue;
                    }
                    let pr = (cr * a + 127) / 255;
                    let pg = (cg * a + 127) / 255;
                    let pb = (cb * a + 127) / 255;
                    let src = (a << 24) | (pr << 16) | (pg << 8) | pb;
                    let idx = dst_row + dx as usize;
                    buf[idx] = blend_premul(buf[idx], src);
                }
            }
        }
    }
}

impl Drop for RenderSurface {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.font_main);
            DeleteObject(self.font_sub);
            SelectObject(self.text_hdc, self.text_old_bm);
            DeleteObject(self.text_hbm);
            DeleteDC(self.text_hdc);

            SelectObject(self.hdc_mem, self.old_bm);
            DeleteObject(self.hbm);
            DeleteDC(self.hdc_mem);
        }
    }
}

#[inline]
fn lerp_u8(a: u8, b: u8, t: f32) -> f32 {
    a as f32 * (1.0 - t) + b as f32 * t
}

#[inline]
fn blend_premul(dst: u32, src: u32) -> u32 {
    let sa = (src >> 24) & 0xFF;
    if sa == 0 {
        return dst;
    }
    if sa == 255 {
        return src;
    }
    let inv_sa = 255 - sa;
    let da = (dst >> 24) & 0xFF;
    let dr = (dst >> 16) & 0xFF;
    let dg = (dst >> 8) & 0xFF;
    let db = dst & 0xFF;

    let sr = (src >> 16) & 0xFF;
    let sg = (src >> 8) & 0xFF;
    let sb = src & 0xFF;

    let oa = (sa + ((da * inv_sa + 127) / 255)).min(255);
    let or = (sr + ((dr * inv_sa + 127) / 255)).min(255);
    let og = (sg + ((dg * inv_sa + 127) / 255)).min(255);
    let ob = (sb + ((db * inv_sa + 127) / 255)).min(255);

    (oa << 24) | (or << 16) | (og << 8) | ob
}
