#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use zapret_ui_lib::{admin, config, single_instance};

#[cfg(windows)]
fn report_fatal_error(err: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};

    if let Some(dir) = config::app_local_data_dir() {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join("last-error.log"), err);
    }

    let title: Vec<u16> = "Zapret UI — Ошибка запуска\0".encode_utf16().collect();
    let msg: Vec<u16> = err.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            msg.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg(not(windows))]
fn report_fatal_error(err: &str) {
    eprintln!("{err}");
}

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

    // Защита от запуска второй копии: будим уже работающее (или свёрнутое в трей) окно.
    let Some(instance_guard) = single_instance::acquire_or_focus_existing("Zapret UI") else {
        return;
    };

    if let Err(err) = zapret_ui_lib::run_app(instance_guard) {
        report_fatal_error(&err);
    }
}
