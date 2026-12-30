use base64::{engine::general_purpose::STANDARD, Engine};
use std::{mem::size_of, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    Graphics::{
        Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS},
        Gdi::{
            CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetMonitorInfoW,
            MonitorFromWindow, SelectObject, BITMAPINFO, BI_RGB, DIB_RGB_COLORS, MONITORINFO,
            MONITOR_DEFAULTTONEAREST,
        },
    },
    UI::{
        Shell::ExtractIconExW,
        WindowsAndMessaging::{
            DestroyIcon, DrawIconEx, GetDesktopWindow, GetForegroundWindow, GetShellWindow,
            GetWindowLongW, GetWindowRect, IsWindowVisible, IsZoomed, DI_NORMAL, GWL_STYLE, HICON,
            WS_CAPTION, WS_THICKFRAME,
        },
    },
};

fn covers_monitor(window: RECT, monitor: RECT) -> bool {
    const TOLERANCE: i32 = 2;
    window.left <= monitor.left + TOLERANCE
        && window.top <= monitor.top + TOLERANCE
        && window.right >= monitor.right - TOLERANCE
        && window.bottom >= monitor.bottom - TOLERANCE
}

pub(crate) fn fullscreen(panel: HWND) -> bool {
    unsafe {
        let foreground = GetForegroundWindow();
        if foreground.is_null()
            || foreground == panel
            || foreground == GetShellWindow()
            || foreground == GetDesktopWindow()
            || IsWindowVisible(foreground) == 0
        {
            return false;
        }
        let monitor = MonitorFromWindow(panel, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return false;
        }
        let style = GetWindowLongW(foreground, GWL_STYLE) as u32;
        if IsZoomed(foreground) != 0 && style & (WS_CAPTION | WS_THICKFRAME) != 0 {
            return false;
        }
        let mut bounds = RECT::default();
        let result = DwmGetWindowAttribute(
            foreground,
            DWMWA_EXTENDED_FRAME_BOUNDS as u32,
            (&mut bounds as *mut RECT).cast(),
            size_of::<RECT>() as u32,
        );
        if result < 0 && GetWindowRect(foreground, &mut bounds) == 0 {
            return false;
        }
        covers_monitor(bounds, info.rcMonitor)
    }
}

#[tauri::command]
pub fn fullscreen_on_panel_monitor(window: tauri::Window) -> Result<bool, String> {
    let panel = window.hwnd().map_err(|e| e.to_string())?;
    Ok(fullscreen(panel.0))
}

const SIDE: usize = 32;

fn draw_icon(icon: HICON) -> Option<Vec<u8>> {
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() {
            return None;
        }
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = size_of_val(&info.bmiHeader) as u32;
        info.bmiHeader.biWidth = SIDE as i32;
        info.bmiHeader.biHeight = -(SIDE as i32);
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = BI_RGB;
        let mut data = null_mut();
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut data, null_mut(), 0);
        let result = if bitmap.is_null() {
            None
        } else {
            let previous = SelectObject(dc, bitmap);
            let result = if previous.is_null() {
                None
            } else {
                let pixels = std::slice::from_raw_parts_mut(data.cast::<u8>(), SIDE * SIDE * 4);
                let draw = |pixels: &mut [u8], background| {
                    pixels.fill(background);
                    DrawIconEx(
                        dc,
                        0,
                        0,
                        icon,
                        SIDE as i32,
                        SIDE as i32,
                        0,
                        null_mut(),
                        DI_NORMAL,
                    ) != 0
                };
                // Compositing against two backgrounds also preserves transparency
                // for older executables whose icons only have an AND mask.
                let result = if draw(pixels, 0) {
                    windows_sys::Win32::Graphics::Gdi::GdiFlush();
                    let black = pixels.to_vec();
                    draw(pixels, 255).then(|| {
                        windows_sys::Win32::Graphics::Gdi::GdiFlush();
                        icon_rgba(&black, pixels)
                    })
                } else {
                    None
                };
                SelectObject(dc, previous);
                result
            };
            DeleteObject(bitmap);
            result
        };
        DeleteDC(dc);
        result
    }
}

fn icon_rgba(black: &[u8], white: &[u8]) -> Vec<u8> {
    let mut rgba = Vec::with_capacity(black.len());
    for (dark, light) in black.chunks_exact(4).zip(white.chunks_exact(4)) {
        let delta = light[1].saturating_sub(dark[1]);
        let alpha = 255 - delta;
        for channel in [2, 1, 0] {
            let value = dark[channel];
            rgba.push(if alpha == 0 {
                0
            } else {
                (u32::from(value) * 255 / u32::from(alpha)).min(255) as u8
            });
        }
        rgba.push(alpha);
    }
    rgba
}

fn extract_icon(path: &str) -> Option<String> {
    let path: Vec<_> = path.encode_utf16().chain([0]).collect();
    let mut icon = null_mut();
    unsafe { ExtractIconExW(path.as_ptr(), 0, &mut icon, null_mut(), 1) };
    if icon.is_null() {
        return None;
    }
    let pixels = draw_icon(icon);
    unsafe { DestroyIcon(icon) };
    let pixels = pixels?;
    let mut output = Vec::new();
    let mut encoder = png::Encoder::new(&mut output, SIDE as u32, SIDE as u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().ok()?;
    writer.write_image_data(&pixels).ok()?;
    writer.finish().ok()?;
    Some(format!("data:image/png;base64,{}", STANDARD.encode(output)))
}

#[tauri::command]
pub async fn get_app_icon(path: String) -> Result<Option<String>, String> {
    if path.contains('\0') {
        return Ok(None);
    }
    tauri::async_runtime::spawn_blocking(move || extract_icon(&path))
        .await
        .map_err(|e| format!("读取应用图标失败: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fullscreen_geometry_uses_the_badges_monitor() {
        let primary = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let secondary = RECT {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1080,
        };
        let maximized = RECT {
            bottom: 1040,
            ..primary
        };
        assert!(covers_monitor(primary, primary));
        assert!(!covers_monitor(primary, secondary));
        assert!(!covers_monitor(maximized, primary));
    }

    #[test]
    fn renders_a_png_from_a_windows_executable_resource() {
        let executable =
            std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("explorer.exe");
        let icon = extract_icon(executable.to_str().unwrap()).unwrap();
        let image = STANDARD
            .decode(icon.strip_prefix("data:image/png;base64,").unwrap())
            .unwrap();
        let decoder = png::Decoder::new(std::io::Cursor::new(image));
        let mut reader = decoder.read_info().unwrap();
        let mut pixels = vec![0; reader.output_buffer_size()];
        let info = reader.next_frame(&mut pixels).unwrap();
        assert_eq!((info.width, info.height), (SIDE as u32, SIDE as u32));
        assert!(pixels.chunks_exact(4).any(|pixel| pixel[3] != 0));
    }
}
