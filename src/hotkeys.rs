#![cfg(windows)]
//! eframe 常驻入口（`--eframe-resident`）缺的两件事：全局热键与剪贴板收集。
//!
//! 原生入口（`src/resident.rs`）把这两件事都挂在胶囊自己的窗口上——它的
//! `WndProc` 就在那条 `GetMessageW` 线程上，`WM_HOTKEY` / `WM_CLIPBOARDUPDATE`
//! 顺手就处理了。eframe 入口的窗口由 winit 创建、消息循环在 winit 手里，
//! 我们既拿不到 `WM_HOTKEY` 也挂不上 `AddClipboardFormatListener`（同一个
//! 窗口重复挂监听会互相顶掉，而且 winit 的 WndProc 不转发这些消息）。
//!
//! 所以这里自建一条消息线程：不可见的顶层工具窗口接收 Shell 通知、
//! 不参与布局与绘制，热键按 id 注册到它身上，剪贴板监听也挂在它身上，事件通过
//! 通道回到调用方，再用 `wake` 把 egui 叫醒。这样 eframe 侧只多两个 `try_recv`
//! 循环，不必改动渲染路径。

use std::{
    cell::RefCell,
    sync::{
        atomic::{AtomicU32, Ordering},
        mpsc::{self, Receiver, Sender},
    },
};
use windows::{
    core::w,
    Win32::{
        Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM},
        System::{
            DataExchange::{AddClipboardFormatListener, RemoveClipboardFormatListener},
            LibraryLoader::GetModuleHandleW,
            Threading::GetCurrentThreadId,
        },
        UI::{
            Input::KeyboardAndMouse::{
                RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL,
                MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, VK_F1,
            },
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DeregisterShellHookWindow, DestroyWindow,
                DispatchMessageW, GetMessageW, PostQuitMessage, PostThreadMessageW,
                RegisterClassExW, RegisterShellHookWindow, RegisterWindowMessageW,
                TranslateMessage, MSG, WM_APP, WM_CLIPBOARDUPDATE, WM_HOTKEY, WNDCLASSEXW,
                WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
            },
        },
    },
};

/// 热键只有三种用途；id 与原生入口保持一致（1/2/3），配置文件在两个入口之间
/// 可以原样搬动，排错时看到的 `WM_HOTKEY` id 也就能直接对号。
const TOGGLE_ID: i32 = 1;
const CLIP_ID: i32 = 2;
const TRANSLATE_ID: i32 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hotkey {
    /// 展开/收起胶囊。
    Toggle,
    /// 打开剪贴板页：用户按下它是想看刚复制的东西。
    Clip,
    /// 翻译当前剪贴板内容。
    Translate,
}

/// 热键事件与剪贴板事件分两条通道：剪贴板更新非常频繁（每复制一次就来一发），
/// 混在一条通道里会让「按了热键」排在几十条复制事件后面，手感直接变差。
pub struct Watcher {
    pub events: Receiver<Hotkey>,
    pub clipboard: Receiver<()>,
    pub notifications: Receiver<usize>,
    pub status: Receiver<String>,
    bindings: Sender<[(i32, Option<Binding>); 3]>,
}

/// WndProc 是 C 回调，拿不到 `self`，也没有可用的 user data；消息只在这条线程上
/// 派发，所以发送端放 thread_local 最省事：不加锁，也不会和别的线程的对象生命
/// 周期纠缠（窗口随线程一起销毁，不存在悬垂）。
struct Sink {
    events: Sender<Hotkey>,
    clipboard: Sender<()>,
    notifications: Sender<usize>,
    wake: Box<dyn Fn() + Send>,
}

thread_local! {
    static SINK: RefCell<Option<Sink>> = const { RefCell::new(None) };
}

/// 消息线程 ID，用于唤醒正在等待的循环并重新绑定快捷键；0 表示未运行。
static PUMP_THREAD: AtomicU32 = AtomicU32::new(0);
static SHELL_MESSAGE: AtomicU32 = AtomicU32::new(0);

const REBIND: u32 = WM_APP + 31;

pub fn valid(text: &str) -> bool {
    text.trim().is_empty() || Binding::parse(text).is_some()
}

impl Watcher {
    pub fn rebind(&self, settings: &crate::settings::Hotkeys) {
        if self.bindings.send(plan(settings)).is_ok() {
            let thread = PUMP_THREAD.load(Ordering::Relaxed);
            if thread != 0 {
                unsafe {
                    let _ = PostThreadMessageW(thread, REBIND, WPARAM(0), LPARAM(0));
                }
            }
        }
    }

    /// 在独立线程上注册三个全局热键和剪贴板格式监听；`wake` 在每次事件投递
    /// 成功后调用一次（egui 侧就是 `request_repaint`）。
    ///
    /// 单个热键注册失败不影响其余两个：被别的程序占用的组合很常见，用户改设置
    /// 之前不该整条监听跟着哑掉。只有当「一个热键都没注册上、剪贴板监听也没挂
    /// 上」时才返回 `None`——那种情况返回一个永远静默的 `Watcher` 只会让上层
    /// 以为功能开着。
    pub fn start(
        settings: &crate::settings::Hotkeys,
        wake: impl Fn() + Send + 'static,
    ) -> Option<Self> {
        let bindings = plan(settings);
        let (events, events_rx) = mpsc::channel();
        let (clipboard, clipboard_rx) = mpsc::channel();
        let (notifications, notifications_rx) = mpsc::channel();
        // setup 要在本线程里拿到窗口和注册结果，再决定 `start` 的返回值；
        // 一条一次性握手通道比 sleep 轮询稳，也不会拖慢启动（就一次调度）。
        let (ready, ready_rx) = mpsc::channel();
        let (binding_tx, binding_rx) = mpsc::channel();
        let (status_tx, status_rx) = mpsc::channel();
        let sink = Sink {
            events,
            clipboard,
            notifications,
            wake: Box::new(wake),
        };
        std::thread::Builder::new()
            .name("nieoland-hotkeys".into())
            .spawn(move || match setup(&bindings, sink) {
                Some((hwnd, ids)) => {
                    let _ = ready.send(true);
                    pump(hwnd, ids, binding_rx, status_tx);
                }
                None => {
                    let _ = ready.send(false);
                }
            })
            .ok()?;
        match ready_rx.recv() {
            // 线程在 setup 之后立刻进消息循环，接收端此时已经有效。
            Ok(true) => Some(Self {
                events: events_rx,
                clipboard: clipboard_rx,
                notifications: notifications_rx,
                status: status_rx,
                bindings: binding_tx,
            }),
            _ => None,
        }
    }
}

/// 从设置字符串解析出的绑定。`mods` 存成裸 u32 是为了让解析函数纯粹可测——
/// 测试里不需要构造任何 Win32 类型，也不可能真的注册热键。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Binding {
    mods: u32,
    key: u32,
}

impl Binding {
    /// 与 `src/native.rs::hotkeys` 完全一致的写法：`+` 分段、大小写不敏感、
    /// `CTRL`/`CONTROL` 都收、单字符取 ASCII 当虚拟键码、`F1..F24` 取 VK 序列。
    /// 两个入口读同一份配置，解析规则必须一模一样，否则切换入口后用户的
    /// 热键会「有时生效有时不生效」。后出现的非修饰键覆盖前一个，末尾空段
    /// （例如 `Ctrl+`）会把键位清空——这是原生入口现有的行为，一并保留。
    fn parse(text: &str) -> Option<Self> {
        let mut mods = MOD_NOREPEAT.0;
        let mut key = None;
        for part in text.split('+').map(|part| part.trim().to_ascii_uppercase()) {
            match part.as_str() {
                "ALT" => mods |= MOD_ALT.0,
                "CTRL" | "CONTROL" => mods |= MOD_CONTROL.0,
                "SHIFT" => mods |= MOD_SHIFT.0,
                "WIN" => mods |= MOD_WIN.0,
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
        key.map(|key| Self { mods, key })
    }
}

/// 设置里的三条字符串 -> (id, 绑定)。保持固定顺序，id 与 `Hotkey` 的对应关系
/// 只在这张表里定义一次。
fn plan(settings: &crate::settings::Hotkeys) -> [(i32, Option<Binding>); 3] {
    [
        (TOGGLE_ID, Binding::parse(&settings.toggle)),
        (CLIP_ID, Binding::parse(&settings.clipboard)),
        (TRANSLATE_ID, Binding::parse(&settings.translate)),
    ]
}

/// 绑定结果收敛成「这条线程还有没有必要活着」。纯函数，方便在测试里断言
/// 「一条都没绑上 -> `None`」而完全不碰真实的 `RegisterHotKey`。
fn keep(registered: Vec<i32>, listening: bool) -> Option<Vec<i32>> {
    if registered.is_empty() && !listening {
        None
    } else {
        Some(registered)
    }
}

fn hotkey_for(id: i32) -> Option<Hotkey> {
    match id {
        TOGGLE_ID => Some(Hotkey::Toggle),
        CLIP_ID => Some(Hotkey::Clip),
        TRANSLATE_ID => Some(Hotkey::Translate),
        _ => None,
    }
}

/// 建窗口、挂监听、注册热键。返回 `Some((hwnd, 已注册 id))` 时窗口还活着，
/// 调用方必须接着跑消息循环并在结束时 `cleanup`。
fn setup(bindings: &[(i32, Option<Binding>)], sink: Sink) -> Option<(HWND, Vec<i32>)> {
    let instance = unsafe { GetModuleHandleW(None) }.ok()?;
    let class = w!("NieoLand.HotkeyWatcher");
    let window_class = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(wndproc),
        hInstance: HINSTANCE(instance.0),
        lpszClassName: class,
        ..Default::default()
    };
    // 同一进程第二次 start() 会重复注册这个类，返回 0 但类已经在注册表里，
    // 直接继续建窗口即可，不必当成错误。
    unsafe {
        RegisterClassExW(&window_class);
    }
    // A hidden top-level tool window also receives taskbar shell notifications.
    // It is never shown and has no area, so it cannot intercept desktop clicks.
    let window = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class,
            w!("NieoLand.HotkeyWatcher"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(HINSTANCE(instance.0)),
            None,
        )
    };
    let Ok(hwnd) = window else {
        // 没有消息窗口就什么都做不了；sink 随作用域销毁，通道自然关闭。
        return None;
    };
    // 剪贴板监听失败（极少见，通常是会话/权限问题）不该连累热键。
    let listening = unsafe { AddClipboardFormatListener(hwnd).is_ok() };
    let shell_message = unsafe { RegisterWindowMessageW(w!("SHELLHOOK")) };
    SHELL_MESSAGE.store(shell_message, Ordering::Relaxed);
    let shell = shell_message != 0 && unsafe { RegisterShellHookWindow(hwnd).as_bool() };
    let mut registered = Vec::new();
    for (id, binding) in bindings {
        let Some(binding) = binding else {
            // 设置里写了个解析不出来的组合：跳过它，别让整条线程白跑。
            continue;
        };
        let bound = unsafe {
            RegisterHotKey(
                Some(hwnd),
                *id,
                HOT_KEY_MODIFIERS(binding.mods),
                binding.key,
            )
            .is_ok()
        };
        if bound {
            registered.push(*id);
        }
    }
    let Some(registered) = keep(registered, listening || shell) else {
        // 一个都没绑上：把已经建好的窗口拆掉再返回，绝不留下空转的消息窗口。
        cleanup(hwnd, &[]);
        return None;
    };
    PUMP_THREAD.store(unsafe { GetCurrentThreadId() }, Ordering::Relaxed);
    SINK.with(|slot| *slot.borrow_mut() = Some(sink));
    Some((hwnd, registered))
}

/// 消息循环。正常退出和投递失败都通过 `WM_QUIT` 进入同一个收尾路径。
fn pump(
    hwnd: HWND,
    mut ids: Vec<i32>,
    bindings: Receiver<[(i32, Option<Binding>); 3]>,
    status: Sender<String>,
) {
    let _capture_hook = match crate::capture::Hook::install() {
        Ok(hook) => Some(hook),
        Err(error) => {
            let _ = status.send(format!("截图快捷键监听失败：{error}；可使用控制页截图入口"));
            None
        }
    };
    let mut message = MSG::default();
    loop {
        let got = unsafe { GetMessageW(&mut message, None, 0, 0) };
        if got.0 <= 0 {
            break;
        }
        if message.message == REBIND {
            let mut latest = None;
            while let Ok(next) = bindings.try_recv() {
                latest = Some(next);
            }
            if let Some(next) = latest {
                for id in ids.drain(..) {
                    unsafe {
                        let _ = UnregisterHotKey(Some(hwnd), id);
                    }
                }
                let mut failed = Vec::new();
                for (id, binding) in next {
                    if let Some(binding) = binding {
                        if unsafe {
                            RegisterHotKey(
                                Some(hwnd),
                                id,
                                HOT_KEY_MODIFIERS(binding.mods),
                                binding.key,
                            )
                            .is_ok()
                        } {
                            ids.push(id);
                        } else {
                            failed.push(match id {
                                TOGGLE_ID => "展开 / 收起",
                                CLIP_ID => "剪贴板",
                                _ => "翻译",
                            });
                        }
                    }
                }
                let text = if failed.is_empty() {
                    "快捷键已应用".into()
                } else {
                    format!("快捷键被占用，未注册：{}", failed.join("、"))
                };
                let _ = status.send(text);
                SINK.with(|sink| {
                    if let Some(sink) = sink.borrow().as_ref() {
                        (sink.wake)();
                    }
                });
            }
            continue;
        }
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    cleanup(hwnd, &ids);
}

/// 收尾顺序有讲究：先摘掉监听再销毁窗口，否则 `DestroyWindow` 之后
/// `RemoveClipboardFormatListener` 只能拿到失败，系统里的登记就留下来了。
fn cleanup(hwnd: HWND, ids: &[i32]) {
    SINK.with(|slot| {
        slot.borrow_mut().take();
    });
    PUMP_THREAD.store(0, Ordering::Relaxed);
    for id in ids {
        unsafe {
            let _ = UnregisterHotKey(Some(hwnd), *id);
        }
    }
    unsafe {
        let _ = DeregisterShellHookWindow(hwnd);
        let _ = RemoveClipboardFormatListener(hwnd);
        let _ = DestroyWindow(hwnd);
    }
}

/// `None` 表示剪贴板事件：两条通道共用「投递 -> 唤醒 -> 失败即收尾」的一段逻辑，
/// 免得热键和剪贴板各写一份还写出差别。
fn deliver(hotkey: Option<Hotkey>) {
    SINK.with(|slot| {
        let borrow = slot.borrow();
        let Some(sink) = borrow.as_ref() else {
            return;
        };
        let delivered = match hotkey {
            Some(hotkey) => sink.events.send(hotkey).is_ok(),
            None => sink.clipboard.send(()).is_ok(),
        };
        if delivered {
            (sink.wake)();
        } else {
            // 接收端已经没人要了（`Watcher` 被丢掉）：投 `WM_QUIT` 让循环自己
            // 收尾，比带着注册好的全局热键继续空转安全得多。
            unsafe { PostQuitMessage(0) };
        }
    });
}

unsafe extern "system" fn wndproc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let shell_message = SHELL_MESSAGE.load(Ordering::Relaxed);
    if shell_message != 0 && message == shell_message {
        // HSHELL_FLASH (0x8006) means a taskbar attention request. Activation,
        // creation and ordinary redraw events must not become fake messages.
        if is_notification_shell_event(wparam.0) {
            if let Some(group) = crate::native::notification_group(HWND(lparam.0 as *mut _)) {
                SINK.with(|slot| {
                    if let Some(sink) = slot.borrow().as_ref() {
                        if sink.notifications.send(group).is_ok() {
                            (sink.wake)();
                        }
                    }
                });
            }
        }
        return LRESULT(0);
    }
    match message {
        WM_HOTKEY => {
            // wParam 是注册时的 id；未知 id 说明有别的代码在同一个窗口上注册过，
            // 忽略即可。
            if let Some(hotkey) = hotkey_for(wparam.0 as i32) {
                deliver(Some(hotkey));
            }
            LRESULT(0)
        }
        WM_CLIPBOARDUPDATE => {
            // 读取与落盘都在这条线程上做完：`clipboard::remember()` 内部要抢
            // history.lock 并写文件，扔给 UI 线程会卡帧，交给另一个工作线程又要
            // 多一层排队，反而不如就地做完（一次复制只发生一次）。
            crate::clipboard::remember();
            deliver(None);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

fn is_notification_shell_event(event: usize) -> bool {
    event == 0x8006
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_taskbar_attention_is_a_message() {
        assert!(is_notification_shell_event(0x8006));
        for event in [1, 2, 4, 6, 0x8004] {
            assert!(!is_notification_shell_event(event));
        }
    }

    fn settings(toggle: &str, clipboard: &str, translate: &str) -> crate::settings::Hotkeys {
        crate::settings::Hotkeys {
            toggle: toggle.into(),
            clipboard: clipboard.into(),
            translate: translate.into(),
        }
    }

    #[test]
    fn parses_the_shipped_defaults() {
        // 三个默认值正好对应胶囊最常用的三件事，配置解析错一位用户就会报
        // 「热键失灵」。
        assert_eq!(
            Binding::parse("Ctrl+Alt+I"),
            Some(Binding {
                mods: MOD_NOREPEAT.0 | MOD_CONTROL.0 | MOD_ALT.0,
                key: u32::from(b'I'),
            })
        );
        assert_eq!(
            Binding::parse("Ctrl+Alt+V"),
            Some(Binding {
                mods: MOD_NOREPEAT.0 | MOD_CONTROL.0 | MOD_ALT.0,
                key: u32::from(b'V'),
            })
        );
        assert_eq!(
            Binding::parse("Ctrl+Alt+J"),
            Some(Binding {
                mods: MOD_NOREPEAT.0 | MOD_CONTROL.0 | MOD_ALT.0,
                key: u32::from(b'J'),
            })
        );
    }

    #[test]
    fn accepts_every_form_the_native_entry_accepts() {
        // 小写、空格、`CONTROL` 别名、`WIN`、F1..F24——native.rs 认的写法这里
        // 必须全认，否则同一份 config.json 在两个入口表现不同。
        assert_eq!(
            Binding::parse("  control + shift + f1  "),
            Some(Binding {
                mods: MOD_NOREPEAT.0 | MOD_CONTROL.0 | MOD_SHIFT.0,
                key: u32::from(VK_F1.0),
            })
        );
        assert_eq!(
            Binding::parse("win+alt+f24"),
            Some(Binding {
                mods: MOD_NOREPEAT.0 | MOD_WIN.0 | MOD_ALT.0,
                key: u32::from(VK_F1.0 + 23),
            })
        );
        assert_eq!(
            Binding::parse("SHIFT+9"),
            Some(Binding {
                mods: MOD_NOREPEAT.0 | MOD_SHIFT.0,
                key: u32::from(b'9'),
            })
        );
        // 无修饰键也能解析（原生入口同样会把 fsModifiers 只留 NOREPEAT）。
        assert_eq!(
            Binding::parse("F12"),
            Some(Binding {
                mods: MOD_NOREPEAT.0,
                key: u32::from(VK_F1.0 + 11),
            })
        );
        // 单个字母先被当成字母键：`F` 是 F 键，`F1` 才是功能键。原生入口
        // 的匹配顺序就是这样，别在这里"顺手修正"，否则两个入口会分叉。
        assert_eq!(
            Binding::parse("F"),
            Some(Binding {
                mods: MOD_NOREPEAT.0,
                key: u32::from(b'F'),
            })
        );
        // 后出现的非修饰键覆盖前一个，与原生入口一致。
        assert_eq!(
            Binding::parse("Ctrl+A+B"),
            Some(Binding {
                mods: MOD_NOREPEAT.0 | MOD_CONTROL.0,
                key: u32::from(b'B'),
            })
        );
    }

    #[test]
    fn rejects_incomplete_or_unknown_bindings() {
        // 这些都注册不出去，解析必须给出 None，好让 start() 跳过而不是拿一个
        // 半解析的组合去占坑。
        assert_eq!(Binding::parse(""), None);
        assert_eq!(Binding::parse("Ctrl+"), None);
        assert_eq!(Binding::parse('+'.to_string().as_str()), None);
        assert_eq!(Binding::parse("F25"), None);
        assert_eq!(Binding::parse("F0"), None);
        assert_eq!(Binding::parse("Alt+Space"), None);
    }

    #[test]
    fn plan_wires_ids_in_native_order() {
        // 用显式字符串而不是 `Hotkeys::default()`：这条测试守的是「哪个设置
        // 串落到哪个 id」的约定，不该被将来改默认值带偏。
        let plan = plan(&settings("Ctrl+Alt+I", "Ctrl+Alt+V", "Ctrl+Alt+J"));
        assert_eq!(plan.len(), 3);
        assert_eq!(plan[0].0, TOGGLE_ID);
        assert_eq!(plan[1].0, CLIP_ID);
        assert_eq!(plan[2].0, TRANSLATE_ID);
        assert_eq!(
            plan[1].1.map(|binding| binding.key),
            Some(u32::from(b'V')),
            "clipboard 设置串应落在 CLIP_ID 上"
        );
        assert_eq!(
            plan[2].1.map(|binding| binding.key),
            Some(u32::from(b'J')),
            "translate 设置串应落在 TRANSLATE_ID 上"
        );
        // id -> 事件方向的映射也必须闭合，否则按了热键发错枚举。
        for (id, _) in plan {
            assert!(hotkey_for(id).is_some());
        }
        assert_eq!(hotkey_for(96), None);
    }

    #[test]
    fn no_binding_means_no_watcher() {
        // 设置里三条全是空串：一条都解析不出来，于是 keep 只能给 None，
        // `Watcher::start` 走的就是这个分支——测试因此不需要真注册热键。
        let bindings = plan(&settings("", "", ""));
        let registered: Vec<i32> = bindings
            .iter()
            .filter(|(_, binding)| binding.is_some())
            .map(|(id, _)| *id)
            .collect();
        assert!(registered.is_empty());
        assert_eq!(keep(registered, false), None);
    }

    #[test]
    fn clipboard_only_still_runs() {
        // 热键一个都没注册上、但剪贴板监听挂住了：这仍然是有用的监听线程，
        // 不该被当成失败。
        assert_eq!(keep(Vec::new(), true), Some(Vec::new()));
        assert_eq!(keep(vec![CLIP_ID], false), Some(vec![CLIP_ID]));
        assert_eq!(
            keep(vec![TOGGLE_ID, CLIP_ID], false),
            Some(vec![TOGGLE_ID, CLIP_ID])
        );
    }
}
