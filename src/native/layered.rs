use eframe::egui::Rect;
use std::{mem::size_of, slice};
use windows::Win32::{
    Foundation::{HWND, POINT, RECT, SIZE},
    Graphics::Gdi::*,
    UI::WindowsAndMessaging::{UpdateLayeredWindow, ULW_ALPHA},
};

pub fn present_layered(
    hwnd: HWND,
    bounds: Rect,
    region: HRGN,
    paint: impl FnOnce(HDC),
    overlay: impl FnOnce(&mut [u32], SIZE),
) {
    let size = SIZE {
        cx: bounds.width() as i32,
        cy: bounds.height() as i32,
    };
    if size.cx <= 0 || size.cy <= 0 {
        return;
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size.cx,
            biHeight: -size.cy,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    unsafe {
        let mut bits = std::ptr::null_mut();
        let Ok(bitmap) = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0) else {
            return;
        };
        let dc = CreateCompatibleDC(None);
        if !dc.is_invalid() {
            let previous = SelectObject(dc, bitmap.into());
            if !previous.is_invalid() && !bits.is_null() {
                let pixel_count = size.cx as usize * size.cy as usize;
                slice::from_raw_parts_mut(bits.cast::<u32>(), pixel_count).fill(0);
                if SelectClipRgn(dc, Some(region)).0 != ERROR {
                    paint(dc);
                    let _ = GdiFlush();
                    let pixels = slice::from_raw_parts_mut(bits.cast::<u32>(), pixel_count);
                    if make_region_opaque(pixels, size, region) {
                        overlay(pixels, size);
                        let target = POINT {
                            x: bounds.left() as i32,
                            y: bounds.top() as i32,
                        };
                        let blend = BLENDFUNCTION {
                            BlendOp: AC_SRC_OVER as u8,
                            BlendFlags: 0,
                            SourceConstantAlpha: 255,
                            AlphaFormat: AC_SRC_ALPHA as u8,
                        };
                        let _ = UpdateLayeredWindow(
                            hwnd,
                            None,
                            Some(&target),
                            Some(&size),
                            Some(dc),
                            Some(&POINT::default()),
                            Default::default(),
                            Some(&blend),
                            ULW_ALPHA,
                        );
                    }
                }
                SelectObject(dc, previous);
            }
            let _ = DeleteDC(dc);
        }
        let _ = DeleteObject(bitmap.into());
    }
}

fn make_region_opaque(pixels: &mut [u32], size: SIZE, region: HRGN) -> bool {
    let bytes = unsafe { GetRegionData(region, 0, None) } as usize;
    let header_size = size_of::<RGNDATAHEADER>();
    if bytes < header_size {
        return false;
    }
    // The Win32 region consists of an aligned header followed by nCount RECTs.
    let mut words = vec![0_u32; bytes.div_ceil(size_of::<u32>())];
    let data = words.as_mut_ptr().cast::<RGNDATA>();
    if unsafe { GetRegionData(region, bytes as u32, Some(data)) } as usize != bytes {
        return false;
    }
    let header = unsafe { (*data).rdh };
    let count = header.nCount as usize;
    if header.dwSize as usize != header_size || count > (bytes - header_size) / size_of::<RECT>() {
        return false;
    }
    let rects =
        unsafe { slice::from_raw_parts(data.cast::<u8>().add(header_size).cast::<RECT>(), count) };
    let stride = size.cx as usize;
    for rect in rects {
        let left = rect.left.clamp(0, size.cx) as usize;
        let right = rect.right.clamp(0, size.cx) as usize;
        for y in rect.top.clamp(0, size.cy)..rect.bottom.clamp(0, size.cy) {
            let row = y as usize * stride;
            for pixel in &mut pixels[row + left..row + right] {
                *pixel |= 0xff00_0000;
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_pixels_within_the_win32_region_become_opaque() {
        let region = unsafe { CreateRectRgn(1, 1, 3, 3) };
        assert!(!region.is_invalid());
        let mut pixels = [0; 16];
        pixels[5] = 0x0012_3456;
        let result = make_region_opaque(&mut pixels, SIZE { cx: 4, cy: 4 }, region);
        let _ = unsafe { DeleteObject(region.into()) };
        assert!(result);
        assert_eq!(
            pixels,
            [
                0,
                0,
                0,
                0,
                0,
                0xff12_3456,
                0xff00_0000,
                0,
                0,
                0xff00_0000,
                0xff00_0000,
                0,
                0,
                0,
                0,
                0
            ]
        );
    }
}
