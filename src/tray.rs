use crate::settings::IslandSettings;
use std::sync::mpsc::{self, Receiver};
use tray_icon::{
    menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu},
    Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
};

pub struct Tray {
    pub icon: Option<TrayIcon>,
    pub actions: Receiver<String>,
}

impl Tray {
    pub fn new(settings: &IslandSettings, wake: impl Fn() + Clone + Send + Sync + 'static) -> Self {
        Self::create(Some(settings), wake)
    }

    pub fn menu_only(wake: impl Fn() + Clone + Send + Sync + 'static) -> Self {
        Self::create(None, wake)
    }

    fn create(
        settings: Option<&IslandSettings>,
        wake: impl Fn() + Clone + Send + Sync + 'static,
    ) -> Self {
        let (send, actions) = mpsc::channel::<String>();
        let menu_sender = send.clone();
        let repaint = wake.clone();
        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            if menu_sender.send(event.id.0).is_ok() {
                repaint();
            }
        }));
        TrayIconEvent::set_event_handler(Some(move |event| {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) && send.send("toggle".into()).is_ok()
            {
                wake();
            }
        }));
        let icon = settings.and_then(|settings| {
            icon().and_then(|icon| {
                TrayIconBuilder::new()
                    .with_icon(icon)
                    .with_tooltip("NieoLand")
                    .with_menu(Box::new(menu(settings, true)))
                    .with_menu_on_left_click(false)
                    .build()
                    .ok()
            })
        });
        Self { icon, actions }
    }

    pub fn refresh(&self, settings: &IslandSettings) {
        if let Some(icon) = &self.icon {
            icon.set_menu(Some(Box::new(menu(settings, true))));
        }
    }
}

fn icon() -> Option<Icon> {
    Icon::from_rgba(crate::branding::rgba(32).into_raw(), 32, 32).ok()
}

pub fn menu(_settings: &IslandSettings, tray: bool) -> Menu {
    let menu = Menu::new();
    let item = |id, text| MenuItem::with_id(id, text, true, None);
    if tray {
        let _ = menu.append(&item("wake", "唤醒灵动岛"));
        let _ = menu.append(&item("toggle", "展开 / 收起"));
        let windows = Submenu::new("唤醒应用窗口", true);
        crate::native::append_window_menu(&windows);
        let _ = menu.append(&windows);
    }
    let _ = menu.append(&item("settings", "设置"));
    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&item("exit", "退出 NieoLand"));
    menu
}
