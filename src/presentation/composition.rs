// Adapted from Daozai commit 0615f19786d3d5b6b4c2c74be987fbe855e9fe03.
// Copyright (c) 2026 小唐的Token and Daozai contributors. MIT.
//! 毛玻璃皮肤的实时背景模糊：Windows 合成引擎（Windows.UI.Composition）。
//!
//! 早先用的 `SetWindowCompositionAttribute` 模糊总是铺满整个窗口矩形、不认窗口区域，
//! 而岛仔窗口是一大块透明画布，于是桌面顶部出现一整块深色方块。
//!
//! 现在的做法：单独建一个只承载合成视觉的「模糊底板」窗口（无重定向位图、不接收鼠标、
//! 不出现在任务栏），与岛仔窗口同位置同大小，并始终紧贴在它**正下方**。底板上的每块视觉
//! 都用宿主背景画刷（Windows 11 亚克力用的系统实时模糊），主体按圆角裁剪，顶部外翻的
//! 肩部按物理像素逐行拼出，模糊因此严格贴合岛体轮廓；岛体的着色、高光与文字仍由 egui
//! 画在上层的岛仔窗口里。（直接挂在岛仔窗口上时，部分显卡会把视觉层叠到内容之上。）

use super::BlurPiece;
use windows058::core::Interface;
use windows058::Foundation::Numerics::{Vector2, Vector3};
use windows058::System::DispatcherQueueController;
use windows058::Win32::Foundation::{BOOL, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows058::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_HOSTBACKDROPBRUSH};
use windows058::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows058::Win32::System::WinRT::{
    CreateDispatcherQueueController, DispatcherQueueOptions, RoInitialize, DQTAT_COM_NONE,
    DQTYPE_THREAD_CURRENT, RO_INIT_SINGLETHREADED,
};
use windows058::Win32::UI::WindowsAndMessaging::*;
use windows058::UI::Composition::Desktop::DesktopWindowTarget;
use windows058::UI::Composition::{
    CompositionBrush, CompositionRoundedRectangleGeometry, Compositor, ContainerVisual,
    SpriteVisual, VisualCollection,
};

/// 底板窗口：鼠标一律穿透、不激活。
unsafe extern "system" fn backdrop_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn create_backdrop_window() -> windows058::core::Result<HWND> {
    use windows058::Win32::System::LibraryLoader::GetModuleHandleW;
    static CLASS: std::sync::Once = std::sync::Once::new();
    let instance = unsafe { GetModuleHandleW(None)? };
    let class = windows058::core::w!("DaozaiGlassBackdrop");
    CLASS.call_once(|| unsafe {
        let wc = WNDCLASSW {
            lpfnWndProc: Some(backdrop_proc),
            hInstance: instance.into(),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassW(&wc);
    });
    const WS_EX_NOREDIRECTIONBITMAP: WINDOW_EX_STYLE = WINDOW_EX_STYLE(0x0020_0000);
    unsafe {
        CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP
                | WS_EX_TOOLWINDOW
                | WS_EX_NOACTIVATE
                | WS_EX_TOPMOST
                | WS_EX_TRANSPARENT,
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

fn enable_host_backdrop(hwnd: HWND) -> windows058::core::Result<()> {
    unsafe {
        let on = BOOL::from(true);
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_HOSTBACKDROPBRUSH,
            (&on as *const BOOL).cast(),
            std::mem::size_of::<BOOL>() as u32,
        )
    }
}

// HTTRANSPARENT only forwards to windows on the same thread. The native
// window region must exclude desktop outside the island, as in Daozai.
fn clip_to_pieces(
    hwnd: HWND,
    pieces: &[BlurPiece],
    applied: &mut Option<Vec<(i32, i32, i32, i32)>>,
) -> windows058::core::Result<()> {
    use windows058::Win32::Graphics::Gdi::{
        CombineRgn, CreateRectRgn, DeleteObject, SetWindowRgn, RGN_OR,
    };
    const GRID: i32 = 8;
    let down = |v: f32| (v.floor() as i32).div_euclid(GRID) * GRID;
    let up = |v: f32| -((-(v.ceil() as i32)).div_euclid(GRID) * GRID);
    let mut rects: Vec<_> = pieces
        .iter()
        .filter(|p| p.w > 0.0 && p.h > 0.0)
        .map(|p| (down(p.x), down(p.y), up(p.x + p.w), up(p.y + p.h)))
        .collect();
    rects.sort_unstable();
    rects.dedup();
    if applied.as_ref() == Some(&rects) {
        return Ok(());
    }
    unsafe {
        let all = CreateRectRgn(0, 0, 0, 0);
        if all.0.is_null() {
            return Err(windows058::core::Error::from_win32());
        }
        for &(left, top, right, bottom) in &rects {
            let part = CreateRectRgn(left, top, right, bottom);
            if part.0.is_null() {
                let _ = DeleteObject(all);
                return Err(windows058::core::Error::from_win32());
            }
            let result = CombineRgn(all, all, part, RGN_OR);
            let _ = DeleteObject(part);
            if result.0 == 0 {
                let _ = DeleteObject(all);
                return Err(windows058::core::Error::from_win32());
            }
        }
        if SetWindowRgn(hwnd, all, false) == 0 {
            let _ = DeleteObject(all);
            return Err(windows058::core::Error::from_win32());
        }
    }
    *applied = Some(rects);
    Ok(())
}

struct Surface {
    hwnd: HWND,
    placed: (RECT, bool),
    // 合成器依赖当前线程的 DispatcherQueue；控制器必须与合成器同生命周期。
    _queue: Option<DispatcherQueueController>,
    compositor: Compositor,
    _target: DesktopWindowTarget,
    root: ContainerVisual,
    children: VisualCollection,
    brush: CompositionBrush,
    pool: Vec<(SpriteVisual, CompositionRoundedRectangleGeometry)>,
    shown: Vec<BlurPiece>,
    visible: bool,
    clip: Option<Vec<(i32, i32, i32, i32)>>,
}

impl Surface {
    pub fn new() -> windows058::core::Result<Self> {
        let hwnd = create_backdrop_window()?;
        // Win10 不支持这个 Win32 宿主背景属性。失败时不能继续绘制纯色画刷，
        // 交给上层使用半透明底色，并释放尚未显示的底板窗口。
        if let Err(error) = enable_host_backdrop(hwnd) {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            return Err(error);
        }
        unsafe {
            // 主线程已由窗口框架初始化为单线程套间时返回 S_FALSE，忽略即可。
            let _ = RoInitialize(RO_INIT_SINGLETHREADED);
        }
        let queue = unsafe {
            CreateDispatcherQueueController(DispatcherQueueOptions {
                dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32,
                threadType: DQTYPE_THREAD_CURRENT,
                apartmentType: DQTAT_COM_NONE,
            })
        }
        .ok();
        let compositor = Compositor::new()?;
        let interop: ICompositorDesktopInterop = compositor.cast()?;
        // 底板窗口没有自己的内容，视觉树就是它的全部画面。
        let target = unsafe { interop.CreateDesktopWindowTarget(hwnd, BOOL::from(true)) }?;
        let root = compositor.CreateContainerVisual()?;
        target.SetRoot(&root)?;
        let children = root.Children()?;
        let brush: CompositionBrush = compositor.CreateHostBackdropBrush()?.cast()?;
        root.SetIsVisible(false)?;
        let mut backdrop = Self {
            hwnd,
            placed: (RECT::default(), false),
            _queue: queue,
            compositor,
            _target: target,
            root,
            children,
            brush,
            pool: Vec::new(),
            shown: Vec::new(),
            visible: false,
            clip: None,
        };
        // Allocate ordinary panel rows at startup, rather than on first hover.
        // The pool can still grow for taller panels and higher DPI.
        backdrop.reserve(128)?;
        Ok(backdrop)
    }

    fn reserve(&mut self, count: usize) -> windows058::core::Result<()> {
        while self.pool.len() < count {
            let visual = self.compositor.CreateSpriteVisual()?;
            visual.SetBrush(&self.brush)?;
            let geometry = self.compositor.CreateRoundedRectangleGeometry()?;
            visual.SetClip(&self.compositor.CreateGeometricClipWithGeometry(&geometry)?)?;
            visual.SetIsVisible(false)?;
            self.children.InsertAtTop(&visual)?;
            self.pool.push((visual, geometry));
        }
        Ok(())
    }

    /// 让底板与岛仔窗口重合，并紧贴在它正下方。
    fn follow(&mut self, island: HWND, rect: RECT) -> bool {
        unsafe {
            let below = GetWindow(island, GW_HWNDNEXT).ok() == Some(self.hwnd);
            if self.placed.0 != rect || !below || !self.placed.1 {
                let _ = SetWindowPos(
                    self.hwnd,
                    island,
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                self.placed = (rect, true);
                return true;
            }
            false
        }
    }

    /// 显示并更新模糊块（物理像素，岛仔窗口坐标）。形状不变时不提交任何改动。
    fn show(
        &mut self,
        island: HWND,
        pieces: &[BlurPiece],
        bounds: RECT,
    ) -> windows058::core::Result<()> {
        if pieces.is_empty() {
            self.hide();
            return Ok(());
        }
        if let Err(error) = clip_to_pieces(self.hwnd, pieces, &mut self.clip) {
            self.hide();
            return Err(error);
        }
        let moved = self.follow(island, bounds);
        let changed = pieces != self.shown.as_slice();
        if changed {
            self.reserve(pieces.len())?;
            for (i, p) in pieces.iter().enumerate() {
                let (visual, geometry) = &self.pool[i];
                let previous = self.shown.get(i);
                if previous == Some(p) {
                    continue;
                }
                let size = Vector2 { X: p.w, Y: p.h };
                if previous.is_none_or(|old| old.x != p.x || old.y != p.y) {
                    visual.SetOffset(Vector3 {
                        X: p.x,
                        Y: p.y,
                        Z: 0.0,
                    })?;
                }
                if previous.is_none_or(|old| old.w != p.w || old.h != p.h) {
                    visual.SetSize(size)?;
                    geometry.SetSize(size)?;
                }
                if previous.is_none_or(|old| old.radius != p.radius) {
                    geometry.SetCornerRadius(Vector2 {
                        X: p.radius,
                        Y: p.radius,
                    })?;
                }
                if previous.is_none() {
                    visual.SetIsVisible(true)?;
                }
            }
            for (visual, _) in self.pool.iter().take(self.shown.len()).skip(pieces.len()) {
                visual.SetIsVisible(false)?;
            }
            self.shown = pieces.to_vec();
        }
        if !self.visible {
            self.root.SetIsVisible(true)?;
            self.visible = true;
        }
        if changed || moved {
            // Submit now instead of waiting behind the rest of egui's update.
            let trace = std::env::var("NIEOLAND_TRACE_GLASS").is_ok_and(|v| v == "1");
            let started = std::time::Instant::now();
            if let Ok(action) = self.compositor.RequestCommitAsync() {
                if trace {
                    static SERIAL: std::sync::atomic::AtomicU64 =
                        std::sync::atomic::AtomicU64::new(0);
                    let serial = SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let stamp = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_micros();
                    eprintln!("glass-request {serial} {stamp} rows={}", pieces.len());
                    let _ = action.SetCompleted(
                        &windows058::Foundation::AsyncActionCompletedHandler::new(
                            move |_, status| {
                                eprintln!(
                                    "glass-complete {serial} {:.3} {status:?}",
                                    started.elapsed().as_secs_f64() * 1000.0
                                );
                                Ok(())
                            },
                        ),
                    );
                }
            }
        }
        Ok(())
    }

    pub fn hide(&mut self) {
        if self.visible {
            let _ = self.root.SetIsVisible(false);
            self.visible = false;
        }
        if self.placed.1 {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            self.placed.1 = false;
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

// Composition's DispatcherQueue must keep pumping while egui is laying out and
// painting. Keep every COM visual and the backdrop HWND on this dedicated STA.
const FRAME_READY: u32 = WM_APP + 0x391;
const STOP_BACKDROP: u32 = WM_APP + 0x392;
struct Frame {
    owner: isize,
    bounds: RECT,
    pieces: Vec<BlurPiece>,
}
pub struct Backdrop {
    hwnd: HWND,
    latest: std::sync::Arc<std::sync::Mutex<Option<Frame>>>,
}
impl Backdrop {
    pub fn new() -> windows058::core::Result<Self> {
        let latest = std::sync::Arc::new(std::sync::Mutex::new(None::<Frame>));
        let pending = latest.clone();
        let (ready, receive) = std::sync::mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("nieoland-glass".into())
            .spawn(move || {
                let mut surface = match Surface::new() {
                    Ok(surface) => surface,
                    Err(error) => {
                        let _ = ready.send(Err(error.code()));
                        return;
                    }
                };
                if ready.send(Ok(surface.hwnd.0 as isize)).is_err() {
                    return;
                }
                unsafe {
                    let mut message = MSG::default();
                    while GetMessageW(&mut message, HWND::default(), 0, 0).0 > 0 {
                        if message.message == STOP_BACKDROP {
                            break;
                        }
                        if message.message == FRAME_READY {
                            let frame = pending.lock().unwrap_or_else(|e| e.into_inner()).take();
                            if let Some(frame) = frame {
                                if surface
                                    .show(HWND(frame.owner as *mut _), &frame.pieces, frame.bounds)
                                    .is_err()
                                {
                                    surface.hide();
                                }
                            }
                        } else {
                            let _ = TranslateMessage(&message);
                            DispatchMessageW(&message);
                        }
                    }
                }
            })
            .map_err(|_| windows058::core::Error::from_win32())?;
        let hwnd = receive
            .recv_timeout(std::time::Duration::from_secs(3))
            .map_err(|_| {
                windows058::core::Error::new(
                    windows058::core::HRESULT(0x80004005u32 as i32),
                    "Backdrop startup timed out",
                )
            })?
            .map_err(windows058::core::Error::from)?;
        Ok(Self {
            hwnd: HWND(hwnd as *mut _),
            latest,
        })
    }
    pub fn show(&mut self, owner: HWND, pieces: &[BlurPiece]) -> windows058::core::Result<()> {
        let mut bounds = RECT::default();
        unsafe {
            GetWindowRect(owner, &mut bounds)?;
        }
        *self.latest.lock().unwrap_or_else(|e| e.into_inner()) = Some(Frame {
            owner: owner.0 as isize,
            bounds,
            pieces: pieces.to_vec(),
        });
        unsafe { PostMessageW(self.hwnd, FRAME_READY, WPARAM(0), LPARAM(0)) }
    }
}
impl Drop for Backdrop {
    fn drop(&mut self) {
        unsafe {
            let _ = PostMessageW(self.hwnd, STOP_BACKDROP, WPARAM(0), LPARAM(0));
        }
    }
}
