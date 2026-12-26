pub mod admin;
pub mod autotest;
pub mod backend;
pub mod bundled;
pub mod config;
pub mod filters;
pub mod integrity;
pub mod lists;
pub mod probe;
pub mod process;
pub mod single_instance;
pub mod strategy;
pub mod tools;
pub mod tray;
pub mod ui;

use crate::backend::AppCore;
use crate::tray::{load_window_icon_rgba, TrayAction, TrayController};
use crate::ui::ZapretApp;
use std::sync::Arc;

pub fn run_app() -> Result<(), String> {
    let (core, ui_rx) = AppCore::new();

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Zapret UI")
        .with_inner_size([460.0, 690.0])
        .with_min_inner_size([440.0, 650.0])
        .with_resizable(false)
        .with_maximize_button(false)
        .with_decorations(false)
        .with_transparent(false);

    if let Some((rgba, w, h)) = load_window_icon_rgba() {
        viewport = viewport.with_icon(Arc::new(egui::IconData {
            rgba,
            width: w,
            height: h,
        }));
    }

    let native_options = eframe::NativeOptions {
        viewport,
        centered: true,
        ..Default::default()
    };

    let core_for_run = Arc::clone(&core);
    let mut ui_rx_opt = Some(ui_rx);

    eframe::run_native(
        "Zapret UI",
        native_options,
        Box::new(move |cc| {
            // Создаём системный трей в UI-потоке (где уже активен Win32 message loop winit).
            let snap = core_for_run.initial_snapshot();
            let is_running = snap.process.state == "running";
            let visible_flag = Arc::clone(&core_for_run.window_visible);
            let visible_for_handler = Arc::clone(&visible_flag);
            let core_for_tray = Arc::clone(&core_for_run);

            let tray = TrayController::new(
                is_running,
                &snap.strategies,
                snap.selected_strategy.as_deref(),
                Arc::new(move |action| match action {
                    TrayAction::ShowWindow => {
                        core_for_tray.wake_window_show();
                    }
                    TrayAction::ToggleWindowVisibility => {
                        if visible_for_handler.load(std::sync::atomic::Ordering::SeqCst) {
                            core_for_tray.hide_window_to_tray();
                        } else {
                            core_for_tray.wake_window_show();
                        }
                    }
                    TrayAction::ToggleBypass => {
                        core_for_tray.spawn_toggle_from_tray();
                    }
                    TrayAction::SelectStrategy(file_name) => {
                        core_for_tray.spawn_select_strategy(file_name);
                    }
                    TrayAction::Exit => {
                        core_for_tray.request_graceful_exit();
                    }
                }),
            )
            .ok();

            let rx = ui_rx_opt
                .take()
                .expect("AppCreator must be invoked exactly once");
            Ok(Box::new(ZapretApp::new(
                cc,
                Arc::clone(&core_for_run),
                rx,
                tray,
            )))
        }),
    )
    .map_err(|e| format!("Ошибка запуска графического интерфейса: {e}"))
}
