//! 托盘图标和它的菜单。

use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconEvent};
use tauri::{AppHandle, Manager, Wry};

use crate::app;

/// 托盘菜单里需要事后改状态的项。
pub struct Items {
    toggle: CheckMenuItem<Wry>,
}

pub fn build(app: &AppHandle) -> tauri::Result<()> {
    let show = MenuItem::with_id(app, "show", "打开主窗口", true, None::<&str>)?;
    let toggle = CheckMenuItem::with_id(app, "toggle", "接管键盘", true, false, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "退出 KeyBridge", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[&show, &toggle, &PredefinedMenuItem::separator(app)?, &quit],
    )?;

    let mut builder = tauri::tray::TrayIconBuilder::new()
        .menu(&menu)
        .show_menu_on_left_click(false)
        .tooltip("KeyBridge")
        .on_menu_event(|app, event| match event.id().as_ref() {
            "show" => app::show_window(app),
            "toggle" => app::toggle_takeover(app),
            "quit" => app::quit_everything(app),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            // 左键点一下图标就把主窗口叫出来
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Down,
                ..
            } = event
            {
                app::show_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    app.manage(Items { toggle });
    Ok(())
}

/// 让托盘菜单里的勾跟界面上的接管状态一致。
pub fn sync(app: &AppHandle, takeover: bool) {
    if let Some(items) = app.try_state::<Items>() {
        let _ = items.toggle.set_checked(takeover);
    }
}
