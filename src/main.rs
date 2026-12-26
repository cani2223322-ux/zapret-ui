#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use zapret_ui_lib::{admin, single_instance};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let skip_elevate = args.iter().any(|a| a == "--no-elevate" || a == "--elevated-retry");

    // Автоматическое повышение прав администратора (fallback на случай запуска без UAC-манифеста,
    // например через `cargo run` или сторонний лаунчер). В релизном .exe также вшит UAC-манифест `requireAdministrator`.
    if !skip_elevate && !admin::is_elevated() {
        if admin::relaunch_as_admin().is_ok() {
            return;
        }
    }

    // Защита от запуска второй копии: активируем уже работающее (или свёрнутое в трей) окно.
    let Some(_instance_guard) = single_instance::acquire_or_focus_existing("Zapret UI") else {
        return;
    };

    if let Err(err) = zapret_ui_lib::run_app() {
        eprintln!("{err}");
    }
}
