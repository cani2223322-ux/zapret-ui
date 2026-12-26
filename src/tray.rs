use crate::strategy::StrategyItem;
use std::sync::{Arc, Mutex};
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

pub const APP_ICON_32_PNG: &[u8] = include_bytes!("../icons/32x32.png");
pub const APP_ICON_128_PNG: &[u8] = include_bytes!("../icons/128x128.png");

#[derive(Debug, Clone)]
pub enum TrayAction {
    ShowWindow,
    ToggleWindowVisibility,
    ToggleBypass,
    SelectStrategy(String),
    Exit,
}

pub struct TrayController {
    tray: Mutex<Option<TrayIcon>>,
}

impl TrayController {
    pub fn new(
        is_running: bool,
        strategies: &[StrategyItem],
        selected_strategy: Option<&str>,
        on_action: Arc<dyn Fn(TrayAction) + Send + Sync + 'static>,
    ) -> Result<Self, String> {
        let icon = load_tray_icon()?;
        let menu = build_tray_menu(is_running, strategies, selected_strategy)?;

        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip(format_tooltip(is_running, selected_strategy))
            .with_icon(icon)
            .with_menu_on_left_click(false)
            .build()
            .map_err(|e| format!("Не удалось создать иконку системного трея: {e}"))?;

        let on_tray_click = Arc::clone(&on_action);
        TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                on_tray_click(TrayAction::ToggleWindowVisibility);
            }
        }));

        let on_menu = Arc::clone(&on_action);
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            let id = event.id.0.as_str();
            if id == "tray_open" {
                on_menu(TrayAction::ShowWindow);
            } else if id == "tray_toggle" {
                on_menu(TrayAction::ToggleBypass);
            } else if id == "tray_quit" {
                on_menu(TrayAction::Exit);
            } else if let Some(file_name) = id.strip_prefix("strat::") {
                on_menu(TrayAction::SelectStrategy(file_name.to_string()));
            }
        })));

        Ok(Self {
            tray: Mutex::new(Some(tray)),
        })
    }

    pub fn refresh(
        &self,
        is_running: bool,
        strategies: &[StrategyItem],
        selected_strategy: Option<&str>,
    ) {
        if let Ok(guard) = self.tray.lock() {
            if let Some(ref tray) = *guard {
                if let Ok(menu) = build_tray_menu(is_running, strategies, selected_strategy) {
                    tray.set_menu(Some(Box::new(menu)));
                }
                let _ = tray.set_tooltip(Some(format_tooltip(is_running, selected_strategy)));
            }
        }
    }

    pub fn shutdown(&self) {
        if let Ok(mut guard) = self.tray.lock() {
            guard.take();
        }
    }
}

fn format_tooltip(is_running: bool, selected_strategy: Option<&str>) -> String {
    if is_running {
        match selected_strategy {
            Some(s) => format!("Zapret UI — Активно ({s})"),
            None => "Zapret UI — Активно".to_string(),
        }
    } else {
        "Zapret UI — Отключено".to_string()
    }
}

fn load_tray_icon() -> Result<Icon, String> {
    let img = image::load_from_memory(APP_ICON_32_PNG)
        .map_err(|e| format!("Не удалось декодировать иконку трея: {e}"))?
        .into_rgba8();
    let (w, h) = img.dimensions();
    Icon::from_rgba(img.into_raw(), w, h)
        .map_err(|e| format!("Не удалось создать Icon трея: {e}"))
}

pub fn load_window_icon_rgba() -> Option<(Vec<u8>, u32, u32)> {
    let img = image::load_from_memory(APP_ICON_128_PNG).ok()?.into_rgba8();
    let (w, h) = img.dimensions();
    Some((img.into_raw(), w, h))
}

fn build_tray_menu(
    is_running: bool,
    strategies: &[StrategyItem],
    selected_strategy: Option<&str>,
) -> Result<Menu, String> {
    let menu = Menu::new();
    let open_item = MenuItem::with_id(MenuId::new("tray_open"), "Открыть Zapret UI", true, None);
    let toggle_label = if is_running {
        "Отключить обход"
    } else {
        "Включить обход"
    };
    let toggle_item = MenuItem::with_id(MenuId::new("tray_toggle"), toggle_label, true, None);
    let sep1 = PredefinedMenuItem::separator();

    let submenu = Submenu::new("Стратегия", !strategies.is_empty());
    for item in strategies.iter().take(25) {
        let is_selected = selected_strategy
            .map(|s| s == item.file_name)
            .unwrap_or(false);
        let label = if is_selected {
            format!("✓ {}", item.display_name)
        } else {
            item.display_name.clone()
        };
        let entry = MenuItem::with_id(
            MenuId::new(format!("strat::{}", item.file_name)),
            label,
            true,
            None,
        );
        submenu
            .append(&entry)
            .map_err(|e| format!("Ошибка меню трея: {e}"))?;
    }

    let sep2 = PredefinedMenuItem::separator();
    let quit_item = MenuItem::with_id(MenuId::new("tray_quit"), "Выход", true, None);

    menu.append_items(&[&open_item, &toggle_item, &sep1, &submenu, &sep2, &quit_item])
        .map_err(|e| format!("Ошибка сборки меню трея: {e}"))?;

    Ok(menu)
}
