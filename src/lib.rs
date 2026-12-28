pub mod admin;
pub mod autostart;
pub mod autotest;
pub mod backend;
pub mod backup;
pub mod bundled;
pub mod config;
pub mod filters;
pub mod integrity;
pub mod lists;
pub mod probe;
pub mod process;
pub mod single_instance;
pub mod strategy;
pub mod tg_proxy;
pub mod tools;
pub mod tray;
pub mod ui;

use crate::backend::AppCore;
use crate::single_instance::SingleInstanceGuard;
use crate::tray::{load_window_icon_rgba, TrayAction, TrayController, TrayVisualState};
use crate::ui::ZapretApp;
use std::sync::atomic::Ordering;
use std::sync::Arc;

pub fn run_app(instance_guard: SingleInstanceGuard) -> Result<(), String> {
    let (core, ui_rx) = AppCore::new();
    core.start_auto_recovery_watchdog();
    let initial = core.initial_snapshot();

    let launched_via_autostart = std::env::args().any(|a| a == "--autostart");
    let start_hidden = launched_via_autostart && initial.start_minimized;
    if start_hidden {
        core.window_visible.store(false, Ordering::SeqCst);
    }

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Zapret UI")
        .with_inner_size([460.0, 690.0])
        .with_min_inner_size([440.0, 650.0])
        .with_resizable(false)
        .with_maximize_button(false)
        .with_decorations(false)
        .with_transparent(false)
        .with_visible(!start_hidden);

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
    let mut guard_opt = Some(instance_guard);
    let mut initial_opt = Some(initial);

    eframe::run_native(
        "Zapret UI",
        native_options,
        Box::new(move |cc| {
            let guard = guard_opt
                .take()
                .expect("SingleInstanceGuard must be moved once");
            let core_wake = Arc::clone(&core_for_run);
            guard.start_wake_listener(Arc::new(move || {
                core_wake.wake_window_show();
            }));

            let snap = initial_opt
                .take()
                .expect("InitialSnapshot must be moved once");
            let visual_state = TrayVisualState::from_status(
                &snap.process.state,
                core_for_run.autotest.running.load(Ordering::SeqCst),
            );
            let visible_for_handler = Arc::clone(&core_for_run.window_visible);
            let minimized_for_handler = Arc::clone(&core_for_run.window_minimized);
            let core_for_tray = Arc::clone(&core_for_run);

            // Создаём системный трей в выделенном потоке с собственным Win32 message loop —
            // он работает и обновляется мгновенно, даже когда окно eframe скрыто в трее.
            if let Ok(tray) = TrayController::new(
                visual_state,
                &snap.strategies,
                snap.selected_strategy.as_deref(),
                &snap.autotest_results,
                snap.tg_proxy_status.state == "running",
                Arc::new(move |action| match action {
                    TrayAction::ShowWindow => {
                        core_for_tray.wake_window_show();
                    }
                    TrayAction::ToggleWindowVisibility => {
                        let visible = visible_for_handler.load(Ordering::SeqCst);
                        let minimized = minimized_for_handler.load(Ordering::SeqCst);
                        if !visible || minimized {
                            core_for_tray.wake_window_show();
                        } else {
                            core_for_tray.hide_window_to_tray();
                        }
                    }
                    TrayAction::ToggleBypass => {
                        core_for_tray.spawn_toggle_from_tray();
                    }
                    TrayAction::RestartBypass => {
                        core_for_tray.spawn_restart_zapret();
                    }
                    TrayAction::ToggleAutotest => {
                        core_for_tray.spawn_toggle_autotest_from_tray();
                    }
                    TrayAction::SelectStrategy(file_name) => {
                        core_for_tray.spawn_select_strategy(file_name, true);
                    }
                    TrayAction::ToggleTgProxy => {
                        core_for_tray.spawn_toggle_tg_proxy_from_tray();
                    }
                    TrayAction::OpenTgProxyLink => {
                        if let Err(err) = core_for_tray.open_tg_proxy_in_telegram() {
                            core_for_tray.wake_window_show();
                            core_for_tray.emit_toast(err, true);
                        }
                    }
                    TrayAction::Exit => {
                        core_for_tray.request_graceful_exit();
                    }
                }),
            ) {
                core_for_run.bind_tray(tray);
            }

            let rx = ui_rx_opt
                .take()
                .expect("AppCreator must be invoked exactly once");
            Ok(Box::new(ZapretApp::new(
                cc,
                Arc::clone(&core_for_run),
                snap,
                rx,
                guard,
            )))
        }),
    )
    .map_err(|e| format!("Ошибка запуска графического интерфейса: {e}"))
}
