//! Screenshot compatibility mode never marks windows as protected content.
//! It hides only this process's visible, uncloaked windows before passing a
//! screenshot key on to Windows, then restores exactly those windows.
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::{Duration, Instant},
};
use windows::{
    core::BOOL,
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        Graphics::Dwm::{DwmFlush, DwmGetWindowAttribute, DWMWA_CLOAKED},
        UI::{
            Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LWIN, VK_RWIN, VK_SHIFT, VK_SNAPSHOT},
            WindowsAndMessaging::{
                CallNextHookEx, EnumWindows, GetWindowThreadProcessId, IsWindow, IsWindowVisible,
                SetWindowsHookExW, UnhookWindowsHookEx, HHOOK, KBDLLHOOKSTRUCT, WH_KEYBOARD_LL,
                WM_KEYDOWN, WM_SYSKEYDOWN,
            },
        },
    },
};

static COMPATIBLE: AtomicBool = AtomicBool::new(false);
static HIDDEN: Mutex<Hidden> = Mutex::new(Hidden {
    windows: Vec::new(),
    until: None,
});
const HIDE_FOR: Duration = Duration::from_secs(3);

struct Hidden {
    windows: Vec<isize>,
    until: Option<Instant>,
}

pub fn configure(exclude: bool, protected: bool) {
    COMPATIBLE.store(exclude && !protected, Ordering::Relaxed);
}

fn screenshot_key(key: u32, win: bool, shift: bool) -> bool {
    key == u32::from(VK_SNAPSHOT.0) || (key == u32::from(b'S') && win && shift)
}

pub struct Hook(HHOOK);

impl Hook {
    pub fn install() -> windows::core::Result<Self> {
        unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), None, 0) }.map(Self)
    }
}

impl Drop for Hook {
    fn drop(&mut self) {
        unsafe {
            let _ = UnhookWindowsHookEx(self.0);
        }
        restore(&mut HIDDEN.lock().unwrap());
    }
}

unsafe extern "system" fn keyboard(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 && matches!(wp.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN) {
        let key = &*(lp.0 as *const KBDLLHOOKSTRUCT);
        let win = GetAsyncKeyState(i32::from(VK_LWIN.0)) < 0
            || GetAsyncKeyState(i32::from(VK_RWIN.0)) < 0;
        if screenshot_key(key.vkCode, win, GetAsyncKeyState(i32::from(VK_SHIFT.0)) < 0) {
            hide_for_screenshot();
        }
    }
    // Observe, never consume or re-inject a user's screenshot shortcut.
    CallNextHookEx(None, code, wp, lp)
}

pub fn snip() {
    hide_for_screenshot();
    crate::native::open("ms-screenclip:");
}

fn restore(hidden: &mut Hidden) {
    for raw in hidden.windows.drain(..) {
        let hwnd = HWND(raw as *mut _);
        if unsafe { IsWindow(Some(hwnd)) }.as_bool() {
            crate::native::cloak(hwnd, false);
        }
    }
    hidden.until = None;
}

fn hide_for_screenshot() {
    if !COMPATIBLE.load(Ordering::Relaxed) {
        return;
    }
    let mut hidden = HIDDEN.lock().unwrap();
    let running = hidden.until.is_some();
    hidden.until = Some(Instant::now() + HIDE_FOR);
    unsafe extern "system" fn collect(hwnd: HWND, data: LPARAM) -> BOOL {
        let windows = &mut *(data.0 as *mut Vec<isize>);
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid != std::process::id() || !IsWindowVisible(hwnd).as_bool() {
            return true.into();
        }
        let mut cloaked = 0u32;
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            std::ptr::from_mut(&mut cloaked).cast(),
            4,
        )
        .is_ok()
            && cloaked == 0
            && crate::native::cloak(hwnd, true)
        {
            windows.push(hwnd.0 as isize);
        }
        true.into()
    }
    unsafe {
        let _ = EnumWindows(
            Some(collect),
            LPARAM(std::ptr::from_mut(&mut hidden.windows) as isize),
        );
        // Commit hiding before the OS takes its frozen screenshot.
        let _ = DwmFlush();
    }
    if running {
        return;
    }
    if std::thread::Builder::new()
        .name("nieoland-screenshot".into())
        .spawn(|| loop {
            let delay = {
                let mut hidden = HIDDEN.lock().unwrap();
                let Some(until) = hidden.until else { return };
                let delay = until.saturating_duration_since(Instant::now());
                if delay.is_zero() {
                    restore(&mut hidden);
                    return;
                }
                delay
            };
            std::thread::sleep(delay);
        })
        .is_err()
    {
        restore(&mut hidden);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_screenshot_shortcuts_hide_windows() {
        assert!(screenshot_key(0x2c, false, false));
        assert!(screenshot_key(0x2c, true, false));
        assert!(screenshot_key(b'S'.into(), true, true));
        assert!(!screenshot_key(b'S'.into(), false, true));
        assert!(!screenshot_key(b'S'.into(), true, false));
        assert!(!screenshot_key(b'R'.into(), true, true));
    }

    #[test]
    fn compatibility_hides_and_restores_owned_windows_without_display_protection() {
        use windows::{
            core::w,
            Win32::UI::WindowsAndMessaging::{
                CreateWindowExW, DestroyWindow, GetWindowDisplayAffinity, WS_EX_TOOLWINDOW,
                WS_POPUP, WS_VISIBLE,
            },
        };
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!("NieoLand capture test"),
                WS_POPUP | WS_VISIBLE,
                -100,
                -100,
                12,
                12,
                None,
                None,
                None,
                None,
            )
        }
        .unwrap();
        let cloaked = || {
            let mut value = 0u32;
            unsafe {
                DwmGetWindowAttribute(
                    hwnd,
                    DWMWA_CLOAKED,
                    std::ptr::from_mut(&mut value).cast(),
                    4,
                )
            }
            .unwrap();
            value != 0
        };
        configure(false, false);
        hide_for_screenshot();
        assert!(!cloaked());
        configure(true, false);
        hide_for_screenshot();
        assert!(cloaked());
        let mut affinity = u32::MAX;
        unsafe { GetWindowDisplayAffinity(hwnd, &mut affinity) }.unwrap();
        assert_eq!(
            affinity, 0,
            "Compatibility mode must never protect the desktop"
        );
        std::thread::sleep(HIDE_FOR + Duration::from_millis(200));
        assert!(!cloaked(), "The screenshot window must not stay hidden");
        configure(false, false);
        unsafe { DestroyWindow(hwnd) }.unwrap();
    }
}
