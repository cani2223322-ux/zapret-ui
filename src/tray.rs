use crate::config::StrategyAutotestScore;
use crate::strategy::StrategyItem;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

pub const APP_ICON_32_PNG: &[u8] = include_bytes!("../icons/32x32.png");
pub const APP_ICON_128_PNG: &[u8] = include_bytes!("../icons/128x128.png");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayVisualState {
    Stopped,
    Starting,
    Running,
    Testing,
    Error,
}

impl TrayVisualState {
    pub fn from_status(proc_state: &str, autotest_active: bool) -> Self {
        if autotest_active {
            return Self::Testing;
        }
        match proc_state {
            "running" => Self::Running,
            "starting" => Self::Starting,
            "error" => Self::Error,
            _ => Self::Stopped,
        }
    }

    fn dot_rgb(self) -> [u8; 3] {
        match self {
            Self::Running => [0x22, 0xC5, 0x5E],  // зелёный
            Self::Stopped => [0x64, 0x74, 0x8B],  // серый
            Self::Starting => [0xF5, 0x9E, 0x0B], // янтарный
            Self::Testing => [0x38, 0xBD, 0xF8],  // голубой
            Self::Error => [0xEF, 0x44, 0x44],    // красный
        }
    }
}

#[derive(Debug, Clone)]
pub enum TrayAction {
    ShowWindow,
    ToggleWindowVisibility,
    ToggleBypass,
    RestartBypass,
    ToggleAutotest,
    SelectStrategy(String),
    Exit,
}

pub struct TrayController {
    tray: Mutex<Option<TrayIcon>>,
    last_state: Mutex<TrayVisualState>,
}

impl TrayController {
    pub fn new(
        state: TrayVisualState,
        strategies: &[StrategyItem],
        selected_strategy: Option<&str>,
        scores: &BTreeMap<String, StrategyAutotestScore>,
        on_action: Arc<dyn Fn(TrayAction) + Send + Sync + 'static>,
    ) -> Result<Self, String> {
        let icon = load_tray_icon(state)?;
        let menu = build_tray_menu(state, strategies, selected_strategy, scores)?;

        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip(format_tooltip(state, strategies, selected_strategy))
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
            } else if id == "tray_restart" {
                on_menu(TrayAction::RestartBypass);
            } else if id == "tray_autotest" {
                on_menu(TrayAction::ToggleAutotest);
            } else if id == "tray_quit" {
                on_menu(TrayAction::Exit);
            } else if let Some(file_name) = id.strip_prefix("strat::") {
                on_menu(TrayAction::SelectStrategy(file_name.to_string()));
            }
        })));

        Ok(Self {
            tray: Mutex::new(Some(tray)),
            last_state: Mutex::new(state),
        })
    }

    pub fn refresh(
        &self,
        state: TrayVisualState,
        strategies: &[StrategyItem],
        selected_strategy: Option<&str>,
        scores: &BTreeMap<String, StrategyAutotestScore>,
    ) {
        let state_changed = {
            if let Ok(mut prev) = self.last_state.lock() {
                if *prev != state {
                    *prev = state;
                    true
                } else {
                    false
                }
            } else {
                false
            }
        };

        if let Ok(guard) = self.tray.lock() {
            if let Some(ref tray) = *guard {
                if state_changed {
                    if let Ok(icon) = load_tray_icon(state) {
                        let _ = tray.set_icon(Some(icon));
                    }
                }
                if let Ok(menu) = build_tray_menu(state, strategies, selected_strategy, scores) {
                    tray.set_menu(Some(Box::new(menu)));
                }
                let _ = tray.set_tooltip(Some(format_tooltip(
                    state,
                    strategies,
                    selected_strategy,
                )));
            }
        }
    }

    pub fn shutdown(&self) {
        if let Ok(mut guard) = self.tray.lock() {
            guard.take();
        }
    }
}

fn selected_display_name<'a>(
    strategies: &'a [StrategyItem],
    selected_strategy: Option<&'a str>,
) -> Option<&'a str> {
    let sel = selected_strategy?;
    strategies
        .iter()
        .find(|s| s.file_name == sel)
        .map(|s| s.display_name.as_str())
        .or(Some(sel))
}

fn format_tooltip(
    state: TrayVisualState,
    strategies: &[StrategyItem],
    selected_strategy: Option<&str>,
) -> String {
    match state {
        TrayVisualState::Running => match selected_display_name(strategies, selected_strategy) {
            Some(s) => format!("Zapret UI — Активно ({s})"),
            None => "Zapret UI — Активно".to_string(),
        },
        TrayVisualState::Starting => "Zapret UI — Запуск...".to_string(),
        TrayVisualState::Testing => "Zapret UI — Автоподбор стратегий...".to_string(),
        TrayVisualState::Error => "Zapret UI — Ошибка".to_string(),
        TrayVisualState::Stopped => "Zapret UI — Отключено".to_string(),
    }
}

/// Рисует поверх базовой иконки 32×32 цветную точку-индикатор состояния с тёмной обводкой.
fn build_colored_tray_rgba(state: TrayVisualState) -> Result<(Vec<u8>, u32, u32), String> {
    let img = image::load_from_memory(APP_ICON_32_PNG)
        .map_err(|e| format!("Не удалось декодировать иконку трея: {e}"))?
        .into_rgba8();
    let (w, h) = img.dimensions();
    let mut raw = img.into_raw();

    if w >= 24 && h >= 24 {
        let cx = 24.0_f32;
        let cy = 24.0_f32;
        let r_outer = 6.5_f32;
        let r_inner = 4.8_f32;
        let border_rgb = [0x0B_u8, 0x0E_u8, 0x14_u8];
        let dot_rgb = state.dot_rgb();

        for y in 0..h {
            for x in 0..w {
                let dx = x as f32 + 0.5 - cx;
                let dy = y as f32 + 0.5 - cy;
                let dist = (dx * dx + dy * dy).sqrt();
                if dist > r_outer + 0.7 {
                    continue;
                }
                let idx = ((y * w + x) * 4) as usize;
                let src_a = if dist <= r_inner {
                    1.0
                } else if dist <= r_outer {
                    1.0
                } else {
                    (1.0 - (dist - r_outer) / 0.7).clamp(0.0, 1.0)
                };

                let color = if dist <= r_inner - 0.5 {
                    dot_rgb
                } else if dist <= r_inner + 0.5 {
                    let t = (dist - (r_inner - 0.5)).clamp(0.0, 1.0);
                    [
                        (dot_rgb[0] as f32 * (1.0 - t) + border_rgb[0] as f32 * t) as u8,
                        (dot_rgb[1] as f32 * (1.0 - t) + border_rgb[1] as f32 * t) as u8,
                        (dot_rgb[2] as f32 * (1.0 - t) + border_rgb[2] as f32 * t) as u8,
                    ]
                } else {
                    border_rgb
                };

                let dst_a = raw[idx + 3] as f32 / 255.0;
                let out_a = src_a + dst_a * (1.0 - src_a);
                if out_a > 0.0 {
                    for c in 0..3 {
                        let blended = (color[c] as f32 * src_a
                            + raw[idx + c] as f32 * dst_a * (1.0 - src_a))
                            / out_a;
                        raw[idx + c] = blended.round().clamp(0.0, 255.0) as u8;
                    }
                    raw[idx + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
                }
            }
        }
    }

    Ok((raw, w, h))
}

fn load_tray_icon(state: TrayVisualState) -> Result<Icon, String> {
    let (raw, w, h) = build_colored_tray_rgba(state)?;
    Icon::from_rgba(raw, w, h).map_err(|e| format!("Не удалось создать Icon трея: {e}"))
}

pub fn load_window_icon_rgba() -> Option<(Vec<u8>, u32, u32)> {
    let img = image::load_from_memory(APP_ICON_128_PNG).ok()?.into_rgba8();
    let (w, h) = img.dimensions();
    Some((img.into_raw(), w, h))
}

fn build_tray_menu(
    state: TrayVisualState,
    strategies: &[StrategyItem],
    selected_strategy: Option<&str>,
    scores: &BTreeMap<String, StrategyAutotestScore>,
) -> Result<Menu, String> {
    let menu = Menu::new();

    let status_text = match state {
        TrayVisualState::Running => match selected_display_name(strategies, selected_strategy) {
            Some(name) => format!("● Активно — {name}"),
            None => "● Активно".to_string(),
        },
        TrayVisualState::Starting => "Запуск...".to_string(),
        TrayVisualState::Testing => "Автоподбор...".to_string(),
        TrayVisualState::Error => "Ошибка запуска".to_string(),
        TrayVisualState::Stopped => "○ Отключено".to_string(),
    };
    let status_item = MenuItem::with_id(MenuId::new("tray_status"), status_text, false, None);
    let sep0 = PredefinedMenuItem::separator();

    let open_item = MenuItem::with_id(MenuId::new("tray_open"), "Открыть Zapret UI", true, None);
    let toggle_label = if state == TrayVisualState::Running {
        "Отключить обход"
    } else {
        "Включить обход"
    };
    let toggle_enabled = !matches!(state, TrayVisualState::Testing | TrayVisualState::Starting);
    let toggle_item =
        MenuItem::with_id(MenuId::new("tray_toggle"), toggle_label, toggle_enabled, None);

    let restart_item = MenuItem::with_id(
        MenuId::new("tray_restart"),
        "Перезапустить обход",
        state == TrayVisualState::Running,
        None,
    );

    let autotest_label = if state == TrayVisualState::Testing {
        "Остановить автоподбор"
    } else {
        "Автоподбор стратегии"
    };
    let autotest_enabled = state != TrayVisualState::Starting && !strategies.is_empty();
    let autotest_item = MenuItem::with_id(
        MenuId::new("tray_autotest"),
        autotest_label,
        autotest_enabled,
        None,
    );

    let sep1 = PredefinedMenuItem::separator();

    let submenu = Submenu::new(
        "Стратегия",
        !strategies.is_empty() && state != TrayVisualState::Testing,
    );
    for item in strategies.iter().take(25) {
        let is_selected = selected_strategy
            .map(|s| s == item.file_name)
            .unwrap_or(false);
        let ping_suffix = scores
            .get(&item.file_name)
            .filter(|sc| sc.tier >= 2)
            .map(|sc| format!(" • {} мс", sc.latency_ms))
            .unwrap_or_default();
        let label = if is_selected {
            format!("✓ {}{}", item.display_name, ping_suffix)
        } else {
            format!("{}{}", item.display_name, ping_suffix)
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

    menu.append_items(&[
        &status_item,
        &sep0,
        &open_item,
        &toggle_item,
        &restart_item,
        &autotest_item,
        &sep1,
        &submenu,
        &sep2,
        &quit_item,
    ])
    .map_err(|e| format!("Ошибка сборки меню трея: {e}"))?;

    Ok(menu)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_colored_tray_icons_for_all_states() {
        let states = [
            TrayVisualState::Stopped,
            TrayVisualState::Starting,
            TrayVisualState::Running,
            TrayVisualState::Testing,
            TrayVisualState::Error,
        ];
        let mut center_pixels = Vec::new();
        for st in states {
            let (raw, w, h) = build_colored_tray_rgba(st).expect("icon rgba should build");
            assert_eq!(w, 32);
            assert_eq!(h, 32);
            assert_eq!(raw.len(), 32 * 32 * 4);
            let idx = ((24 * 32 + 24) * 4) as usize;
            let px = [raw[idx], raw[idx + 1], raw[idx + 2]];
            assert_eq!(px, st.dot_rgb());
            center_pixels.push(px);
        }
        // Убедимся, что цвета для всех состояний уникальны.
        for i in 0..center_pixels.len() {
            for j in (i + 1)..center_pixels.len() {
                assert_ne!(center_pixels[i], center_pixels[j]);
            }
        }
    }
}
