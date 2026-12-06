// Adapted from Daozai commit 0615f19786d3d5b6b4c2c74be987fbe855e9fe03.
// Copyright (c) 2026 小唐的Token and Daozai contributors. MIT.
//! 兼容渲染的逐像素透明：独立的分层显示窗口（`UpdateLayeredWindow`）。
//!
//! 兼容后端（Direct3D 12 交换链、部分 AMD OpenGL 驱动）交给系统的画面没有可用的 alpha，
//! 透明画布会显示成黑块，过去只能按岛体轮廓裁剪窗口区域；窗口区域逐像素「要么有要么没有」，
//! 圆角和肩部必然出现锯齿。
//!
//! 现在的做法：
//! - 画面变化时把渲染结果读回（已预乘 alpha），交给一个只负责显示的分层窗口，
//!   它紧贴在岛仔窗口正上方、鼠标一律穿透，边缘保留抗锯齿；
//! - 岛仔窗口本身设成整体不透明度 1/255 的分层窗口：交换链的画面几乎完全看不见，
//!   但仍按原来的窗口区域与命中区接收点击、悬停和拖放（不透明度为 0 时系统不再命中）。
//!   直接对岛仔窗口用 `UpdateLayeredWindow` 不行：翻转模型交换链的画面会盖过分层内容。

use windows058::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows058::Win32::Graphics::Gdi::*;
use windows058::Win32::UI::WindowsAndMessaging::*;

/// 岛仔窗口的整体不透明度：1/255 仍可命中，交换链画面肉眼不可见。
const OWNER_ALPHA: u8 = 1;

/// 读回画面的哈希：画面没变时不必重设分层窗口，也不再请求下一次读回。
pub fn image_hash(size: [usize; 2], rgba: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325 ^ ((size[0] as u64) << 32 | size[1] as u64);
    for p in rgba.chunks_exact(8) {
        h = (h ^ u64::from_le_bytes(p.try_into().unwrap())).wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// 画面自己在动（歌词滚动、动效）而没有用户输入时，两次读回的最小间隔：约 30 帧/秒。
/// 每次读回都要 GPU 回传整帧、换通道再交给系统合成，2 倍缩放下每帧约 2ms，60 帧/秒会持续占掉十几个百分点的单核。
pub const AMBIENT_READBACK: std::time::Duration = std::time::Duration::from_millis(33);

/// 这一帧要不要请求下一次读回：`None` 立即请求；`Some(d)` 先等 d 再重绘、到时再请求（保证最后一帧不会漏掉）。
/// 拖动、悬停、点击等有输入的帧保持满帧，跟手不打折扣。
/// `pace` 是界面自己要求的重绘间隔（宠物 20 帧 / 睡眠 10 帧 / 媒体 30 帧）：读回不能比它更密。
/// 否则每次读回产生的截图事件会再触发一帧、发现画面变了又读回，把只需 10 帧的宠物动画带到约 60 帧（#170 排查，DX12 下闲置约占 17% 单核）。
pub fn readback_delay(
    last: Option<std::time::Instant>,
    now: std::time::Instant,
    interactive: bool,
    pace: std::time::Duration,
) -> Option<std::time::Duration> {
    if interactive {
        return None;
    }
    let interval = AMBIENT_READBACK.max(pace);
    let elapsed = now.saturating_duration_since(last?);
    (elapsed < interval).then(|| interval - elapsed)
}

/// 读回的画面里必须真的有透明像素（画布四角一定是透明的），否则说明这条路径读不到 alpha，
/// 不能切到分层窗口（整块画布会变成黑底）。
pub fn has_real_alpha(size: [usize; 2], rgba: &[u8]) -> bool {
    let [w, h] = size;
    if w == 0 || h == 0 || rgba.len() != w * h * 4 {
        return false;
    }
    let corner = |x: usize, y: usize| rgba[(y * w + x) * 4 + 3];
    [
        corner(0, 0),
        corner(w - 1, 0),
        corner(0, h - 1),
        corner(w - 1, h - 1),
    ]
    .iter()
    .any(|&a| a < 255)
}

/// 读回画面没有 alpha 时（部分 AMD 显卡的 OpenGL 默认帧缓冲不带透明通道），按岛体轮廓
/// 算出每个像素被覆盖的比例当作 alpha：轮廓是物理像素坐标的闭合多边形，多块之间取并集。
/// 每行取 4 条子扫描线、横向按精确的线段长度累计，边缘过渡与 egui 自身的抗锯齿相当。
pub fn coverage_mask(size: [usize; 2], polygons: &[Vec<(f32, f32)>]) -> Vec<u8> {
    const SUB: usize = 4;
    let [w, h] = size;
    let mut mask = vec![0u8; w * h];
    type Edge = ((f32, f32), (f32, f32));
    let edges: Vec<Vec<Edge>> = polygons
        .iter()
        .filter(|p| p.len() >= 3)
        .map(|p| {
            p.iter()
                .zip(p.iter().cycle().skip(1))
                .map(|(a, b)| (*a, *b))
                .collect()
        })
        .collect();
    let (top, bottom) = edges
        .iter()
        .flatten()
        .fold((f32::MAX, f32::MIN), |(t, b), (p, q)| {
            (t.min(p.1).min(q.1), b.max(p.1).max(q.1))
        });
    if w == 0
        || h == 0
        || edges.is_empty()
        || top.partial_cmp(&bottom) != Some(std::cmp::Ordering::Less)
    {
        return mask;
    }
    let (y0, y1) = (
        top.floor().max(0.0) as usize,
        (bottom.ceil().max(0.0) as usize).min(h),
    );
    let (mut row, mut part) = (vec![0f32; w + 1], vec![0f32; w + 1]);
    let mut xs: Vec<(f32, i32)> = Vec::new();
    let weight = 1.0 / SUB as f32;
    for y in y0..y1 {
        row.fill(0.0);
        for poly in &edges {
            part.fill(0.0);
            for s in 0..SUB {
                let sy = y as f32 + (s as f32 + 0.5) * weight;
                xs.clear();
                for &((ax, ay), (bx, by)) in poly {
                    if (ay <= sy) != (by <= sy) {
                        xs.push((
                            ax + (sy - ay) / (by - ay) * (bx - ax),
                            if by > ay { 1 } else { -1 },
                        ));
                    }
                }
                xs.sort_by(|a, b| a.0.total_cmp(&b.0));
                // 非零环绕：环绕数从 0 变非 0 处开始、回到 0 处结束，与 GDI 的 WINDING 区域一致。
                let (mut wind, mut start) = (0, 0.0f32);
                for &(x, dir) in &xs {
                    if wind == 0 {
                        start = x;
                    }
                    wind += dir;
                    if wind == 0 {
                        let (a, b) = (start.clamp(0.0, w as f32), x.clamp(0.0, w as f32));
                        if b <= a {
                            continue;
                        }
                        let (ia, ib) = (a as usize, b as usize);
                        if ia == ib {
                            part[ia] += (b - a) * weight;
                            continue;
                        }
                        part[ia] += ((ia + 1) as f32 - a) * weight;
                        for v in &mut part[ia + 1..ib] {
                            *v += weight;
                        }
                        part[ib] += (b - ib as f32) * weight;
                    }
                }
            }
            for (r, p) in row.iter_mut().zip(&part) {
                *r = r.max(*p);
            }
        }
        for (m, r) in mask[y * w..(y + 1) * w].iter_mut().zip(&row) {
            *m = (r.min(1.0) * 255.0).round() as u8;
        }
    }
    mask
}

/// 把轮廓算出的 alpha 套到读回的画面上：画布清屏色是透明黑，读回的 RGB 本来就是「颜色 × 覆盖率」，
/// 再按预乘要求把每个通道压到不超过 alpha，轮廓外的像素全部清空。
pub fn apply_mask(rgba: &[u8], mask: &[u8], out: &mut Vec<u8>) {
    out.clear();
    out.extend(rgba.chunks_exact(4).zip(mask).flat_map(|(p, &mask)| {
        let a = p[3].min(mask);
        [p[0].min(a), p[1].min(a), p[2].min(a), a]
    }));
}

/// 显示窗口：鼠标一律穿透、不激活。
unsafe extern "system" fn display_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn create_display_window() -> windows058::core::Result<HWND> {
    use windows058::Win32::System::LibraryLoader::GetModuleHandleW;
    static CLASS: std::sync::Once = std::sync::Once::new();
    let instance = unsafe { GetModuleHandleW(None)? };
    let class = windows058::core::w!("DaozaiLayeredDisplay");
    CLASS.call_once(|| unsafe {
        let wc = WNDCLASSW {
            lpfnWndProc: Some(display_proc),
            hInstance: instance.into(),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassW(&wc);
    });
    unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            class,
            windows058::core::w!(""),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            instance,
            None,
        )
    }
}

/// 让岛仔窗口自身几乎不可见但仍可命中；winit 改样式时可能抹掉分层位，每帧兜底。
unsafe fn hide_owner(owner: HWND, first_frame: bool) -> windows058::core::Result<()> {
    let ex = GetWindowLongPtrW(owner, GWL_EXSTYLE);
    if ex & WS_EX_LAYERED.0 as isize == 0 {
        SetWindowLongPtrW(owner, GWL_EXSTYLE, ex | WS_EX_LAYERED.0 as isize);
    }
    if first_frame || ex & WS_EX_LAYERED.0 as isize == 0 {
        SetLayeredWindowAttributes(owner, COLORREF(0), OWNER_ALPHA, LWA_ALPHA)?;
    }
    Ok(())
}

unsafe fn owner_visible(owner: HWND) -> bool {
    IsWindowVisible(owner).as_bool() && GetWindowRgnBox(owner, &mut RECT::default()) != NULLREGION
}

/// 层级上紧挨在下面的可见窗口（跳过输入法等隐藏的辅助窗口）。
unsafe fn next_visible(hwnd: HWND) -> Option<HWND> {
    let mut current = hwnd;
    while let Ok(next) = GetWindow(current, GW_HWNDNEXT) {
        if IsWindowVisible(next).as_bool() {
            return Some(next);
        }
        current = next;
    }
    None
}

pub struct Layered {
    display: HWND,
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    size: (i32, i32),
    last: Option<u64>,
}

impl Layered {
    pub fn new() -> windows058::core::Result<Self> {
        let display = create_display_window()?;
        let dc = unsafe { CreateCompatibleDC(None) };
        if dc.is_invalid() {
            unsafe {
                let _ = DestroyWindow(display);
            }
            return Err(windows058::core::Error::from_win32());
        }
        Ok(Self {
            display,
            dc,
            bitmap: HBITMAP::default(),
            old: HGDIOBJ::default(),
            bits: std::ptr::null_mut(),
            size: (0, 0),
            last: None,
        })
    }

    fn ensure_bitmap(&mut self, w: i32, h: i32) -> bool {
        if self.size == (w, h) && !self.bits.is_null() {
            return true;
        }
        unsafe {
            self.release_bitmap();
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // 自上而下
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let Ok(bitmap) = CreateDIBSection(self.dc, &info, DIB_RGB_COLORS, &mut bits, None, 0)
            else {
                return false;
            };
            if bits.is_null() {
                let _ = DeleteObject(bitmap);
                return false;
            }
            self.old = SelectObject(self.dc, bitmap);
            self.bitmap = bitmap;
            self.bits = bits.cast();
            self.size = (w, h);
        }
        true
    }

    unsafe fn release_bitmap(&mut self) {
        if !self.bitmap.is_invalid() {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bitmap);
        }
        self.bitmap = HBITMAP::default();
        self.bits = std::ptr::null_mut();
        self.size = (0, 0);
    }

    /// 把一帧（RGBA，已预乘）交给显示窗口。画面没变返回 Ok(false)；
    /// 尺寸与岛仔窗口当前大小不符（读回之后窗口又改了大小）时跳过，等下一帧。
    pub fn present(
        &mut self,
        owner: HWND,
        size: [usize; 2],
        rgba: &[u8],
    ) -> windows058::core::Result<bool> {
        let (w, h) = (size[0] as i32, size[1] as i32);
        let mut rect = RECT::default();
        unsafe {
            GetWindowRect(owner, &mut rect)?;
        }
        if (rect.right - rect.left, rect.bottom - rect.top) != (w, h)
            || rgba.len() != size[0] * size[1] * 4
        {
            return Ok(false);
        }
        let hash = image_hash(size, rgba);
        if self.last == Some(hash) {
            return Ok(false);
        }
        if !self.ensure_bitmap(w, h) {
            return Err(windows058::core::Error::from_win32());
        }
        unsafe {
            let dst = std::slice::from_raw_parts_mut(self.bits, rgba.len());
            for (out, p) in dst.chunks_exact_mut(4).zip(rgba.chunks_exact(4)) {
                out[0] = p[2];
                out[1] = p[1];
                out[2] = p[0];
                out[3] = p[3];
            }
            let _ = GdiFlush();
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let (src, dst_pos, sz) = (
                POINT::default(),
                POINT {
                    x: rect.left,
                    y: rect.top,
                },
                SIZE { cx: w, cy: h },
            );
            UpdateLayeredWindow(
                self.display,
                None,
                Some(&dst_pos),
                Some(&sz),
                self.dc,
                Some(&src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )?;
            // 首次接管时，先显示已有像素的显示层，再淡化仍可见的主窗口。
            if self.last.is_none() && owner_visible(owner) {
                SetWindowPos(
                    self.display,
                    HWND_TOPMOST,
                    rect.left,
                    rect.top,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOSIZE | SWP_SHOWWINDOW,
                )?;
            }
            // 显示窗口有了内容之后才把岛仔窗口自身藏起来，避免切换瞬间什么都看不到。
            hide_owner(owner, self.last.is_none())?;
        }
        self.last = Some(hash);
        self.sync(owner, false);
        Ok(true)
    }

    /// 每帧跟随岛仔窗口：可见性、位置，以及紧贴在它正上方的层级。
    pub fn sync(&mut self, owner: HWND, raise: bool) {
        if self.last.is_none() {
            return;
        }
        unsafe {
            let _ = hide_owner(owner, false);
            // 全屏隐藏只清空主窗口区域，仍需同步隐藏独立的显示层。
            let display_visible = IsWindowVisible(self.display).as_bool();
            if !owner_visible(owner) {
                if display_visible {
                    let _ = ShowWindow(self.display, SW_HIDE);
                }
                return;
            }
            let (mut o, mut d) = (RECT::default(), RECT::default());
            if GetWindowRect(owner, &mut o).is_err() || GetWindowRect(self.display, &mut d).is_err()
            {
                return;
            }
            let flags = SWP_NOACTIVATE | SWP_NOSIZE;
            let x = o.left;
            if (x, o.top) != (d.left, d.top) || !display_visible || raise {
                let _ = SetWindowPos(
                    self.display,
                    HWND_TOPMOST,
                    x,
                    o.top,
                    0,
                    0,
                    flags | SWP_SHOWWINDOW,
                );
            }
            // 岛仔窗口紧贴在显示窗口下面：别的置顶窗口不会夹在两者之间。
            if next_visible(self.display) != Some(owner) {
                let _ = SetWindowPos(owner, self.display, 0, 0, 0, 0, flags | SWP_NOMOVE);
            }
        }
    }

    /// 放弃分层显示，岛仔窗口恢复为普通窗口（回到轮廓裁剪）。
    pub fn detach(&mut self, owner: HWND) {
        unsafe {
            let ex = GetWindowLongPtrW(owner, GWL_EXSTYLE);
            if ex & WS_EX_LAYERED.0 as isize != 0 {
                SetWindowLongPtrW(owner, GWL_EXSTYLE, ex & !(WS_EX_LAYERED.0 as isize));
            }
            let _ = ShowWindow(self.display, SW_HIDE);
        }
        self.last = None;
    }
}

impl Drop for Layered {
    fn drop(&mut self) {
        unsafe {
            self.release_bitmap();
            let _ = DeleteDC(self.dc);
            let _ = DestroyWindow(self.display);
        }
    }
}

#[cfg(test)]
mod theme_alpha_tests {
    #[test]
    fn coverage_mask_preserves_background_transparency_and_opaque_text() {
        let rgba = [20, 30, 40, 80, 240, 240, 240, 255, 0, 0, 0, 0];
        let mut output = Vec::new();
        super::apply_mask(&rgba, &[255, 255, 255], &mut output);
        assert_eq!(output, rgba);
        super::apply_mask(&[100, 70, 30, 255], &[64], &mut output);
        assert_eq!(output, [64, 64, 30, 64]);
    }
}
