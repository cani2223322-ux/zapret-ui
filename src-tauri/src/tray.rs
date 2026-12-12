use crate::strategy::StrategyItem;
use crate::{toggle_from_tray, switch_strategy_from_tray, exit_app_from_tray};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};

pub const TRAY_ID: &str = "zapret-main-tray";

pub fn build_tray_menu(
    app: &AppHandle,
    is_running: bool,
    strategies: &[StrategyItem],
    selected_strategy: Option<&str>,
) -> tauri::Result<Menu<tauri::Wry>> {
    let open_item = MenuItem::with_id(app, "tray_open", "Открыть Zapret UI", true, None::<&str>)?;
    let toggle_label = if is_running {
        "Отключить обход"
    } else {
        "Включить обход"
    };
    let toggle_item = MenuItem::with_id(app, "tray_toggle", toggle_label, true, None::<&str>)?;
    let sep1 = PredefinedMenuItem::separator(app)?;

    let submenu = Submenu::new(app, "Стратегия", !strategies.is_empty())?;
    for item in strategies.iter().take(25) {
        let is_selected = selected_strategy
            .map(|s| s == item.file_name)
            .unwrap_or(false);
        let label = if is_selected {
            format!("✓ {}", item.display_name)
        } else {
            item.display_name.clone()
        };
        let id = format!("strat::{}", item.file_name);
        let entry = MenuItem::with_id(app, id, label, true, None::<&str>)?;
        submenu.append(&entry)?;
    }

    let sep2 = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, "tray_quit", "Выход", true, None::<&str>)?;

    Menu::with_items(
        app,
        &[&open_item, &toggle_item, &sep1, &submenu, &sep2, &quit_item],
    )
}

pub fn init_tray(
    app: &AppHandle,
    is_running: bool,
    strategies: &[StrategyItem],
    selected_strategy: Option<&str>,
) -> tauri::Result<()> {
    let menu = build_tray_menu(app, is_running, strategies, selected_strategy)?;

    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .menu(&menu)
        .tooltip("Zapret UI")
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| {
            let id = event.id().as_ref();
            if id == "tray_open" {
                show_main_window(app);
            } else if id == "tray_toggle" {
                toggle_from_tray(app.clone());
            } else if id == "tray_quit" {
                exit_app_from_tray(app.clone());
            } else if let Some(file_name) = id.strip_prefix("strat::") {
                switch_strategy_from_tray(app.clone(), file_name.to_string());
            }
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let app = tray.app_handle();
                if let Some(win) = app.get_webview_window("main") {
                    if win.is_visible().unwrap_or(false) {
                        let _ = win.hide();
                    } else {
                        show_main_window(app);
                    }
                }
            }
        });

    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }

    builder.build(app)?;
    Ok(())
}

pub fn refresh_tray_menu(
    app: &AppHandle,
    is_running: bool,
    strategies: &[StrategyItem],
    selected_strategy: Option<&str>,
) {
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        if let Ok(menu) = build_tray_menu(app, is_running, strategies, selected_strategy) {
            let _ = tray.set_menu(Some(menu));
        }
        let tip = if is_running {
            match selected_strategy {
                Some(s) => format!("Zapret UI — Активно ({s})"),
                None => "Zapret UI — Активно".to_string(),
            }
        } else {
            "Zapret UI — Отключено".to_string()
        };
        let _ = tray.set_tooltip(Some(tip));
    }
}

pub fn show_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    }
}
