use eframe::egui::{pos2, Pos2, Rect};
use std::{ffi::c_void, os::windows::ffi::OsStrExt, path::Path};
use windows::{
    core::{w, BOOL, PCWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, POINT, RECT},
        Graphics::{
            Dwm::{DwmEnableBlurBehindWindow, DWM_BB_BLURREGION, DWM_BB_ENABLE, DWM_BLURBEHIND},
            Gdi::{
                DeleteObject, EnumDisplayMonitors, GetMonitorInfoW, MonitorFromPoint, HDC,
                HMONITOR, HRGN, MONITORINFOEXW, MONITOR_DEFAULTTOPRIMARY, WINDING,
            },
        },
        System::Registry::{
            RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ,
            RRF_RT_REG_SZ,
        },
        UI::{
            HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
            Shell::ShellExecuteW,
            WindowsAndMessaging::{
                EnumWindows, GetClassNameW, GetCursorPos, GetWindowLongPtrW, GetWindowRect,
                GetWindowTextW, GetWindowThreadProcessId, IsWindow, IsWindowVisible,
                SetForegroundWindow, SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos,
                ShowWindow, GWL_EXSTYLE, HTTRANSPARENT, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
                SWP_NOZORDER, SW_RESTORE, SW_SHOWNORMAL, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
                WM_NCHITTEST, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
            },
        },
    },
};

mod layered;
pub use layered::present_layered;

pub fn preview_page(hwnd: HWND, rendered: bool) -> Option<usize> {
    use windows::Win32::UI::WindowsAndMessaging::GetPropW;
    let key = if rendered {
        w!("NieoLand.RenderedPage")
    } else {
        w!("NieoLand.PreviewPage")
    };
    (unsafe { GetPropW(hwnd, key) }.0 as usize).checked_sub(1)
}

pub fn set_preview_page(hwnd: HWND, rendered: bool, page: Option<usize>) -> bool {
    use windows::Win32::{
        Foundation::HANDLE,
        UI::WindowsAndMessaging::{RemovePropW, SetPropW},
    };
    let key = if rendered {
        w!("NieoLand.RenderedPage")
    } else {
        w!("NieoLand.PreviewPage")
    };
    unsafe {
        if let Some(page) = page {
            SetPropW(hwnd, key, Some(HANDLE((page + 1) as *mut _))).is_ok()
        } else {
            let _ = RemovePropW(hwnd, key);
            true
        }
    }
}

pub fn cloak(hwnd: HWND, enabled: bool) -> bool {
    use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_CLOAK};
    let enabled = BOOL::from(enabled);
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_CLOAK,
            std::ptr::from_ref(&enabled).cast(),
            size_of::<BOOL>() as u32,
        )
        .is_ok()
    }
}

pub fn renderer_is_white(hwnd: HWND) -> bool {
    use windows::Win32::{
        Graphics::Gdi::{
            CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, GetDC, GetPixel, ReleaseDC,
            SelectObject,
        },
        Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS},
        UI::WindowsAndMessaging::GetWindowRect,
    };
    unsafe {
        let mut rect = RECT::default();
        if GetWindowRect(hwnd, &mut rect).is_err() {
            return false;
        }
        let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
        if width < 30 || height < 30 {
            return false;
        }
        let screen = GetDC(None);
        if screen.is_invalid() {
            return false;
        }
        let memory = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, width, height);
        let _ = ReleaseDC(None, screen);
        let mut white = false;
        if !memory.is_invalid() && !bitmap.is_invalid() {
            let previous = SelectObject(memory, bitmap.into());
            if !previous.is_invalid() {
                // PW_RENDERFULLCONTENT reads the renderer independently of the capsule above it.
                white = PrintWindow(hwnd, memory, PRINT_WINDOW_FLAGS(2)).as_bool()
                    && [(1, 1), (2, 1), (1, 2), (2, 2)].into_iter().all(|(x, y)| {
                        GetPixel(memory, x * width / 3, y * height / 3).0 == 0x00ff_ffff
                    });
                SelectObject(memory, previous);
            }
        }
        if !memory.is_invalid() {
            let _ = DeleteDC(memory);
        }
        if !bitmap.is_invalid() {
            let _ = DeleteObject(bitmap.into());
        }
        white
    }
}

#[derive(Clone)]
pub struct Monitor {
    pub name: String,
    pub work: Rect,
    pub scale: f32,
    area: Rect,
}

impl Monitor {
    pub fn follow_drag(&mut self, cursor: Pos2) -> bool {
        if self.area.contains(cursor)
            && cursor.x < self.area.right()
            && cursor.y < self.area.bottom()
        {
            return false;
        }
        let next = monitor_at(cursor);
        let crossed = next.name != self.name;
        if crossed {
            *self = next;
        }
        crossed
    }
}

fn read_monitor(handle: HMONITOR) -> Monitor {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    let (mut x, mut y) = (96, 96);
    unsafe {
        let _ = GetMonitorInfoW(handle, &mut info.monitorInfo);
        let _ = GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &mut x, &mut y);
    }
    let rect = |r: RECT| {
        Rect::from_min_max(
            pos2(r.left as f32, r.top as f32),
            pos2(r.right as f32, r.bottom as f32),
        )
    };
    let name = String::from_utf16_lossy(info.szDevice.split(|c| *c == 0).next().unwrap_or(&[]));
    Monitor {
        name,
        work: rect(info.monitorInfo.rcWork),
        area: rect(info.monitorInfo.rcMonitor),
        scale: (x as f32 / 96.0).max(1.0),
    }
}

pub fn monitor_at(point: Pos2) -> Monitor {
    let point = POINT {
        x: point.x as i32,
        y: point.y as i32,
    };
    read_monitor(unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTOPRIMARY) })
}

pub fn monitor_named(name: &str) -> Monitor {
    unsafe extern "system" fn collect(
        handle: HMONITOR,
        _: HDC,
        _: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        let monitors = unsafe { &mut *(data.0 as *mut Vec<Monitor>) };
        monitors.push(read_monitor(handle));
        true.into()
    }

    if !name.is_empty() {
        let mut monitors = Vec::<Monitor>::new();
        unsafe {
            let _ = EnumDisplayMonitors(
                None,
                None,
                Some(collect),
                LPARAM((&mut monitors as *mut Vec<Monitor>) as isize),
            );
        }
        if let Some(monitor) = monitors.into_iter().find(|monitor| monitor.name == name) {
            return monitor;
        }
    }
    monitor_at(Pos2::ZERO)
}

pub fn cursor() -> Pos2 {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    pos2(p.x as f32, p.y as f32)
}

pub fn desktop_color(point: Pos2) -> eframe::egui::Color32 {
    use windows::Win32::Graphics::Gdi::{GetDC, GetPixel, ReleaseDC};
    let mut sums = [0u32; 3];
    let mut count = 0;
    unsafe {
        let dc = GetDC(None);
        for dx in [-20, 0, 20] {
            for dy in [-5, 0, 5] {
                let color = GetPixel(dc, point.x as i32 + dx, point.y as i32 + dy).0;
                if color == u32::MAX {
                    continue;
                }
                for (index, channel) in sums.iter_mut().enumerate() {
                    *channel += (color >> (index * 8)) & 255;
                }
                count += 1;
            }
        }
        let _ = ReleaseDC(None, dc);
    }
    if count == 0 {
        return eframe::egui::Color32::from_gray(64);
    }
    let [r, g, b] = sums.map(|sum| (sum / count) as u8);
    eframe::egui::Color32::from_rgb(r, g, b)
}

pub fn place(hwnd: HWND, bounds: Rect) {
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            None,
            bounds.min.x as i32,
            bounds.min.y as i32,
            bounds.width() as i32,
            bounds.height() as i32,
            SWP_NOACTIVATE | SWP_NOZORDER,
        );
    }
}

/// Re-assert the island above other top-level windows. The reference does this
/// on every expand (`SetWindowPos(HWND_TOPMOST)`), which is why a topmost window
/// that appeared later cannot swallow the island.
pub fn raise(hwnd: HWND) {
    use windows::Win32::UI::WindowsAndMessaging::{HWND_TOPMOST, SWP_NOMOVE, SWP_NOSIZE};
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

pub fn keep_below(hwnd: HWND, above: HWND) {
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            Some(above),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

pub fn shape_region(outlines: &[&[Pos2]], scale: f32) -> HRGN {
    use windows::Win32::Graphics::Gdi::CreatePolyPolygonRgn;
    let mut points = Vec::new();
    let mut counts = Vec::new();
    for outline in outlines.iter().filter(|outline| outline.len() >= 3) {
        counts.push(outline.len() as i32);
        points.extend(outline.iter().map(|p| POINT {
            x: (p.x * scale).round() as i32,
            y: (p.y * scale).round() as i32,
        }));
    }
    unsafe { CreatePolyPolygonRgn(points.as_ptr(), &counts, WINDING) }
}

static HIT_OUTLINE: std::sync::OnceLock<std::sync::Mutex<Vec<[f32; 2]>>> =
    std::sync::OnceLock::new();

fn hit_store() -> &'static std::sync::Mutex<Vec<[f32; 2]>> {
    HIT_OUTLINE.get_or_init(|| std::sync::Mutex::new(Vec::new()))
}

/// Publish the capsule outline (physical pixels, window-local) for hit-testing.
///
/// The previous build shaped the window with an integer region, which hard-cut
/// the antialiased contour at the shoulders and corners. The window keeps its
/// full feathered canvas now and passes clicks through by polygon instead.
pub fn hit_outline(outline: &[Pos2], scale: f32) {
    let mut store = hit_store()
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    store.clear();
    store.extend(outline.iter().map(|p| [p.x * scale, p.y * scale]));
}

fn hit_test(point: [f32; 2]) -> bool {
    let store = hit_store()
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let count = store.len();
    if count < 3 {
        return true;
    }
    let (x, y) = (point[0], point[1]);
    let mut inside = false;
    let mut previous = count - 1;
    for index in 0..count {
        let (xi, yi) = (store[index][0], store[index][1]);
        let (xj, yj) = (store[previous][0], store[previous][1]);
        if (yi > y) != (yj > y) && x < (xj - xi) * (y - yi) / (yj - yi) + xi {
            inside = !inside;
        }
        previous = index;
    }
    inside
}

/// Capture exclusion has to cover every window that draws the island: the
/// owner canvas, Daozai's layered display and the blur backdrop. Leaving the
/// auxiliary ones out made the capsule reappear in screen recordings and OBS.
pub fn capture_layers(owner: HWND, exclude: bool) {
    capture(owner, exclude);
    unsafe extern "system" fn collect(hwnd: HWND, data: LPARAM) -> BOOL {
        let (owner, exclude) = *(data.0 as *const (HWND, bool));
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let mut owner_pid = 0u32;
        GetWindowThreadProcessId(owner, Some(&mut owner_pid));
        if pid != owner_pid {
            return true.into();
        }
        let mut name = [0u16; 64];
        let length = GetClassNameW(hwnd, &mut name) as usize;
        let class = String::from_utf16_lossy(&name[..length.min(name.len())]);
        if class == "DaozaiLayeredDisplay" || class == "DaozaiGlassBackdrop" {
            capture(hwnd, exclude);
        }
        true.into()
    }
    unsafe {
        let mut data = (owner, exclude);
        let _ = EnumWindows(Some(collect), LPARAM(&mut data as *mut _ as isize));
    }
}

pub fn capture(hwnd: HWND, exclude: bool) {
    unsafe {
        let _ = SetWindowDisplayAffinity(
            hwnd,
            if exclude {
                WDA_EXCLUDEFROMCAPTURE
            } else {
                WDA_NONE
            },
        );
    }
}

pub fn remove_frame(hwnd: HWND) {
    use windows::Win32::{
        Foundation::{LPARAM, LRESULT, WPARAM},
        Graphics::Dwm::{
            DwmSetWindowAttribute, DWMNCRP_DISABLED, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE,
            DWMWA_NCRENDERING_POLICY,
        },
        UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        UI::WindowsAndMessaging::{
            GWL_STYLE, STYLESTRUCT, SWP_FRAMECHANGED, SWP_NOMOVE, SWP_NOSIZE, WM_NCACTIVATE,
            WM_NCCALCSIZE, WM_NCDESTROY, WM_NCPAINT, WM_STYLECHANGING, WS_CAPTION, WS_MAXIMIZEBOX,
            WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU, WS_THICKFRAME,
        },
    };
    const FRAME_STYLE: u32 =
        WS_CAPTION.0 | WS_SYSMENU.0 | WS_THICKFRAME.0 | WS_MAXIMIZEBOX.0 | WS_MINIMIZEBOX.0;
    unsafe extern "system" fn frameless(
        hwnd: HWND,
        event: u32,
        wp: WPARAM,
        lp: LPARAM,
        id: usize,
        _: usize,
    ) -> LRESULT {
        unsafe {
            match event {
                WM_STYLECHANGING if wp.0 as i32 == GWL_STYLE.0 && lp.0 != 0 => {
                    let style = &mut *(lp.0 as *mut STYLESTRUCT);
                    style.styleNew = (style.styleNew & !FRAME_STYLE) | WS_POPUP.0;
                }
                WM_NCCALCSIZE | WM_NCPAINT => return LRESULT(0),
                WM_NCHITTEST => {
                    // lParam carries screen coordinates as two signed 16-bit words.
                    let x = (lp.0 & 0xffff) as i16 as i32;
                    let y = ((lp.0 >> 16) & 0xffff) as i16 as i32;
                    let mut rect = RECT::default();
                    if GetWindowRect(hwnd, &mut rect).is_ok()
                        && !hit_test([(x - rect.left) as f32, (y - rect.top) as f32])
                    {
                        return LRESULT(HTTRANSPARENT as isize);
                    }
                }
                WM_NCACTIVATE => return DefSubclassProc(hwnd, event, wp, LPARAM(-1)),
                WM_NCDESTROY => {
                    let _ = RemoveWindowSubclass(hwnd, Some(frameless), id);
                }
                _ => {}
            }
            DefSubclassProc(hwnd, event, wp, lp)
        }
    }
    unsafe {
        // Winit can reapply its window styles when the viewport is activated.
        let _ = SetWindowSubclass(hwnd, Some(frameless), 1, 0);
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let frameless = (style & !(FRAME_STYLE as isize)) | WS_POPUP.0 as isize;
        if style != frameless {
            SetWindowLongPtrW(hwnd, GWL_STYLE, frameless);
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_FRAMECHANGED | SWP_NOSIZE | SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        let policy = DWMNCRP_DISABLED;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_NCRENDERING_POLICY,
            std::ptr::from_ref(&policy).cast(),
            size_of_val(&policy) as u32,
        );
        let border = DWMWA_COLOR_NONE;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            std::ptr::from_ref(&border).cast(),
            size_of_val(&border) as u32,
        );
    }
}

pub fn pass_through(hwnd: HWND, enabled: bool) {
    unsafe {
        let flags = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let bit = WS_EX_TRANSPARENT.0 as isize;
        let next = if enabled { flags | bit } else { flags & !bit };
        if next != flags {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next);
        }
    }
}

pub fn hotkeys(hwnd: HWND, settings: &crate::settings::Hotkeys) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN,
        VK_F1,
    };
    for (id, text) in [
        (1, &settings.toggle),
        (2, &settings.clipboard),
        (3, &settings.translate),
    ] {
        unsafe {
            let _ = UnregisterHotKey(Some(hwnd), id);
        }
        let mut mods = MOD_NOREPEAT;
        let mut key = None;
        for part in text.split('+').map(|part| part.trim().to_ascii_uppercase()) {
            match part.as_str() {
                "ALT" => mods |= MOD_ALT,
                "CTRL" | "CONTROL" => mods |= MOD_CONTROL,
                "SHIFT" => mods |= MOD_SHIFT,
                "WIN" => mods |= MOD_WIN,
                part => {
                    key = match part.as_bytes() {
                        [byte] if byte.is_ascii_alphanumeric() => Some(u32::from(*byte)),
                        _ => part
                            .strip_prefix('F')
                            .and_then(|n| n.parse::<u16>().ok())
                            .filter(|n| (1..=24).contains(n))
                            .map(|n| u32::from(VK_F1.0 + n - 1)),
                    }
                }
            }
        }
        if let Some(key) = key {
            unsafe {
                let _ = RegisterHotKey(Some(hwnd), id, mods, key);
            }
        }
    }
}

pub fn compositor_alpha(hwnd: HWND) {
    use windows::Win32::Graphics::Gdi::CreateRectRgn;
    // DWM provides alpha composition. The tinted blur is clipped by the island mesh.
    unsafe {
        let region = CreateRectRgn(0, 0, 0, 0);
        let alpha = DWM_BLURBEHIND {
            dwFlags: DWM_BB_ENABLE | DWM_BB_BLURREGION,
            fEnable: true.into(),
            hRgnBlur: region,
            ..Default::default()
        };
        let _ = DwmEnableBlurBehindWindow(hwnd, &alpha);
        let _ = DeleteObject(region.into());
    }
}

pub const BACKDROP_W: usize = 12;
pub const BACKDROP_H: usize = 8;
pub const BACKDROP_BYTES: usize = BACKDROP_W * BACKDROP_H * 3;

pub fn blurred_desktop(bounds: Rect) -> [u8; BACKDROP_BYTES] {
    blurred_desktop_avoiding(bounds, Rect::NOTHING)
}

/// Twelve by eight desktop samples for the adaptive theme and the surface tint.
///
/// Two things mattered here. First, every sample has to come from *outside* the
/// island: the old code stretched the whole expanded area down to 12x8 and the
/// renderer spread that grid across the capsule, so a bright window behind the
/// panel turned into the light block users kept reporting. Second, reading the
/// desktop one pixel at a time is ruinous - a `GetPixel` round trip costs about
/// 6 ms on this machine, so the previous 96-point grid would have frozen the
/// renderer for over five seconds. The two bands above and below the island are
/// copied with a single `StretchBlt` each.
pub fn blurred_desktop_avoiding(bounds: Rect, excluded: Rect) -> [u8; BACKDROP_BYTES] {
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, GetDC, ReleaseDC, SelectObject,
        SetStretchBltMode, StretchBlt, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
        HALFTONE, SRCCOPY,
    };
    let mut colors = [64; BACKDROP_BYTES];
    let mut pixels = std::ptr::null_mut();
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: BACKDROP_W as i32,
            biHeight: -(BACKDROP_H as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let band = 72.0;
    let margin = if excluded.is_positive() { 8.0 } else { 0.0 };
    unsafe {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        if let Ok(bitmap) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut pixels, None, 0)
        {
            let old = SelectObject(dc, bitmap.into());
            SetStretchBltMode(dc, HALFTONE);
            // rows 0..4 come from the band above the island, rows 4..8 from below.
            for (row, from_top) in [(0, true), (BACKDROP_H as i32 / 2, false)] {
                let (source_y, source_h) = if from_top {
                    (bounds.top() - band, band)
                } else {
                    (bounds.bottom() + margin, band)
                };
                let _ = StretchBlt(
                    dc,
                    0,
                    row,
                    BACKDROP_W as i32,
                    BACKDROP_H as i32 / 2,
                    Some(screen),
                    bounds.left().round() as i32,
                    source_y.round() as i32,
                    bounds.width().round().max(1.0) as i32,
                    source_h.round().max(1.0) as i32,
                    SRCCOPY,
                );
            }
            if !pixels.is_null() {
                let pixels =
                    std::slice::from_raw_parts(pixels.cast::<u8>(), BACKDROP_W * BACKDROP_H * 4);
                for (src, dst) in pixels.chunks_exact(4).zip(colors.chunks_exact_mut(3)) {
                    dst.copy_from_slice(&[src[2], src[1], src[0]]);
                }
            }
            SelectObject(dc, old);
            let _ = DeleteObject(bitmap.into());
        }
        let _ = DeleteDC(dc);
        let _ = ReleaseDC(None, screen);
    }
    colors
}

pub fn open(path: impl AsRef<Path>) {
    let path: Vec<u16> = path.as_ref().as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        let _ = ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(path.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

pub fn executable_icon(path: &str) -> Option<eframe::egui::ColorImage> {
    use windows::core::Interface;
    use windows::Win32::{
        Graphics::Gdi::{
            CreateCompatibleDC, CreateDIBSection, DeleteDC, SelectObject, BITMAPINFO,
            BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
        },
        UI::{
            Shell::{
                ExtractIconExW, IShellLinkW, SHGetFileInfoW, ShellLink, SHFILEINFOW, SHGFI_ICON,
            },
            WindowsAndMessaging::{DestroyIcon, DrawIconEx, DI_NORMAL},
        },
    };
    const SIZE: usize = 32;
    // Read the link's own icon resource or its target icon, without asking the
    // Shell to decorate the .lnk itself. The launch path stays the original link.
    let shortcut = std::path::Path::new(path)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"));
    let link_icon = if shortcut {
        unsafe {
            (|| -> Option<_> {
                use windows::Win32::System::Com::{
                    CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ,
                };
                let link: IShellLinkW =
                    CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
                let file: IPersistFile = link.cast().ok()?;
                let wide: Vec<u16> = path.encode_utf16().chain([0]).collect();
                file.Load(PCWSTR(wide.as_ptr()), STGM_READ).ok()?;
                let mut resource = [0u16; 32768];
                let mut index = 0;
                if link.GetIconLocation(&mut resource, &mut index).is_ok() && resource[0] != 0 {
                    let mut icon = Default::default();
                    if ExtractIconExW(PCWSTR(resource.as_ptr()), index, Some(&mut icon), None, 1)
                        == 1
                    {
                        return Some(icon);
                    }
                }
                let mut target = [0u16; 32768];
                link.GetPath(&mut target, std::ptr::null_mut(), 0).ok()?;
                if target[0] == 0 {
                    return None;
                }
                let mut info = SHFILEINFOW::default();
                if SHGetFileInfoW(
                    PCWSTR(target.as_ptr()),
                    Default::default(),
                    Some(&mut info),
                    size_of::<SHFILEINFOW>() as u32,
                    SHGFI_ICON,
                ) != 0
                {
                    Some(info.hIcon)
                } else {
                    None
                }
            })()
        }
    } else {
        None
    };
    let path: Vec<u16> = path.encode_utf16().chain([0]).collect();
    let mut shell_info = SHFILEINFOW::default();
    let mut buffer = std::ptr::null_mut();
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: SIZE as i32,
            biHeight: -(SIZE as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let pixels = unsafe {
        if let Some(icon) = link_icon {
            shell_info.hIcon = icon;
        } else if shortcut {
            // Unresolvable links use the neutral fallback rather than an arrow.
            return None;
        } else if SHGetFileInfoW(
            PCWSTR(path.as_ptr()),
            Default::default(),
            Some(&mut shell_info),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON,
        ) == 0
            || shell_info.hIcon.is_invalid()
        {
            return None;
        }
        let icon = shell_info.hIcon;
        let dc = CreateCompatibleDC(None);
        let result = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut buffer, None, 0)
            .ok()
            .and_then(|bitmap| {
                let old = SelectObject(dc, bitmap.into());
                let result =
                    DrawIconEx(dc, 0, 0, icon, SIZE as i32, SIZE as i32, 0, None, DI_NORMAL)
                        .ok()
                        .map(|_| {
                            std::slice::from_raw_parts(buffer.cast::<u8>(), SIZE * SIZE * 4)
                                .to_vec()
                        });
                SelectObject(dc, old);
                let _ = DeleteObject(bitmap.into());
                result
            });
        let _ = DeleteDC(dc);
        let _ = DestroyIcon(icon);
        result?
    };
    let mut pixels = pixels;
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    Some(eframe::egui::ColorImage::from_rgba_premultiplied(
        [SIZE, SIZE],
        &pixels,
    ))
}

pub fn file_image(path: &Path, thumbnail: bool) -> Option<eframe::egui::ColorImage> {
    use windows::Win32::{
        Foundation::SIZE,
        Graphics::Gdi::{
            GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
            DIB_RGB_COLORS,
        },
        System::Com::{CoInitializeEx, CoUninitialize, IBindCtx, COINIT_APARTMENTTHREADED},
        UI::Shell::{
            IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_ICONONLY,
            SIIGBF_THUMBNAILONLY,
        },
    };
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_err() {
            return None;
        }
        let result = (|| {
            let factory: IShellItemImageFactory =
                SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None::<&IBindCtx>).ok()?;
            let size = if thumbnail { 480 } else { 64 };
            let bitmap = factory
                .GetImage(
                    SIZE { cx: size, cy: size },
                    if thumbnail {
                        SIIGBF_THUMBNAILONLY
                    } else {
                        SIIGBF_ICONONLY
                    },
                )
                .ok()?;
            let image = (|| {
                let mut object = BITMAP::default();
                if GetObjectW(
                    bitmap.into(),
                    size_of::<BITMAP>() as i32,
                    Some((&mut object as *mut BITMAP).cast()),
                ) == 0
                {
                    return None;
                }
                let width = object.bmWidth.unsigned_abs() as usize;
                let height = object.bmHeight.unsigned_abs() as usize;
                if width == 0 || height == 0 || width > 1024 || height > 1024 {
                    return None;
                }
                let mut info = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: width as i32,
                        biHeight: -(height as i32),
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB.0,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let mut pixels = vec![0u8; width * height * 4];
                let dc = GetDC(None);
                let lines = GetDIBits(
                    dc,
                    bitmap,
                    0,
                    height as u32,
                    Some(pixels.as_mut_ptr().cast()),
                    &mut info,
                    DIB_RGB_COLORS,
                );
                ReleaseDC(None, dc);
                if lines != height as i32 {
                    return None;
                }
                let opaque = pixels.chunks_exact(4).all(|pixel| pixel[3] == 0);
                for pixel in pixels.chunks_exact_mut(4) {
                    pixel.swap(0, 2);
                    if opaque {
                        pixel[3] = 255;
                    }
                }
                Some(eframe::egui::ColorImage::from_rgba_premultiplied(
                    [width, height],
                    &pixels,
                ))
            })();
            let _ = DeleteObject(bitmap.into());
            image
        })();
        CoUninitialize();
        result
    }
}

pub fn windows() -> Vec<(isize, String)> {
    unsafe extern "system" fn collect(hwnd: HWND, data: LPARAM) -> BOOL {
        let windows = unsafe { &mut *(data.0 as *mut Vec<(isize, String)>) };
        let mut title = [0u16; 256];
        if unsafe { IsWindowVisible(hwnd) }.as_bool()
            && unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } & WS_EX_TOOLWINDOW.0 as isize == 0
        {
            let size = unsafe { GetWindowTextW(hwnd, &mut title) } as usize;
            if size > 0 {
                let title = String::from_utf16_lossy(&title[..size]);
                if title != "NieoLand" {
                    windows.push((hwnd.0 as isize, title));
                }
            }
        }
        true.into()
    }
    let mut windows = Vec::<(isize, String)>::new();
    unsafe {
        let _ = EnumWindows(
            Some(collect),
            LPARAM((&mut windows as *mut Vec<(isize, String)>) as isize),
        );
    }
    windows
}

pub fn append_window_menu(menu: &tray_icon::menu::Submenu) {
    use tray_icon::menu::MenuItem;
    let windows = windows();
    if windows.is_empty() {
        let _ = menu.append(&MenuItem::new("没有可唤醒的窗口", false, None));
    }
    for (handle, name) in windows {
        let _ = menu.append(&MenuItem::with_id(
            format!("window:{handle}"),
            name.replace('&', "&&"),
            true,
            None,
        ));
    }
}

pub fn wake_window(handle: isize) {
    let hwnd = HWND(handle as *mut c_void);
    unsafe {
        if IsWindow(Some(hwnd)).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(hwnd);
        }
    }
}

pub fn notification_group(hwnd: HWND) -> Option<usize> {
    use windows::core::PWSTR;
    use windows::Win32::{
        Foundation::CloseHandle,
        System::Threading::{
            OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
            PROCESS_QUERY_LIMITED_INFORMATION,
        },
        UI::WindowsAndMessaging::GetWindowThreadProcessId,
    };
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()? };
    let mut path = [0_u16; 1024];
    let mut length = path.len() as u32;
    let result = unsafe {
        let result = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut length,
        );
        let _ = CloseHandle(handle);
        result
    };
    result.ok()?;
    let path = String::from_utf16_lossy(&path[..length as usize]).to_ascii_lowercase();
    let exe = path.rsplit('\\').next()?;
    if exe == "wechat.exe" || exe == "weixin.exe" {
        return Some(1);
    }
    crate::notices::GROUPS
        .iter()
        .position(|(_, process, _, _)| *process == exe)
}

const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_NAME: PCWSTR = w!("NieoLand");

pub fn autostart_enabled() -> bool {
    let mut size = 0;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            RUN_NAME,
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        )
    }
    .is_ok()
}

pub fn toggle_autostart() {
    unsafe {
        if autostart_enabled() {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_NAME);
        } else if let Ok(exe) = std::env::current_exe() {
            let cmd: Vec<u16> = [b'"' as u16]
                .into_iter()
                .chain(exe.as_os_str().encode_wide())
                .chain([b'"' as u16])
                .chain([0])
                .collect();
            let _ = RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN_KEY,
                RUN_NAME,
                REG_SZ.0,
                Some(cmd.as_ptr().cast()),
                (cmd.len() * size_of::<u16>()) as u32,
            );
        }
    }
}
