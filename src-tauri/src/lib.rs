mod admin;
mod autotest;
mod bundled;
mod config;
mod filters;
mod integrity;
mod lists;
mod probe;
mod process;
mod strategy;
mod tools;
mod tray;

use autotest::{spawn_autotest, AutotestController};
use bundled::{ensure_bundled_ready, find_bundled_source, BUNDLED_VERSION};
use config::{auto_detect_zapret_dir, load_config, save_config, validate_zapret_dir, AppConfig};
use filters::{
    read_filters_state, replace_active_fake, set_game_filter_mode, set_ipset_mode,
    set_youtube_ws_mode, FiltersState,
};
use integrity::{hash_store_path_from_config, sha256_file_hex, verify_before_launch};
use lists::{add_user_list_entry, read_user_list, save_user_list, UserListData};
use probe::ServicesProbeResult;
use process::{start_process, ProcessManager, ProcessStatus};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use strategy::{parse_strategy_bat, scan_strategies, StrategyItem};
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WindowEvent};
use tauri_plugin_dialog::DialogExt;
use tools::{
    check_app_update, check_zapret_update, clear_discord_cache, download_app_installer,
    open_github_url, read_local_zapret_version, run_diagnostics, update_ipset_from_github,
    update_zapret_from_github, ActionResult, AppUpdateCheck, DiagnosticsReport, UpdateCheckResult,
};

struct AppState {
    config_path: PathBuf,
    bundled_dir: Option<PathBuf>,
    config: Arc<Mutex<AppConfig>>,
    process: Arc<Mutex<ProcessManager>>,
    autotest: AutotestController,
    force_exit: AtomicBool,
    is_admin: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct InitialState {
    pub app_version: String,
    pub is_admin: bool,
    pub zapret_dir: Option<String>,
    pub using_bundled: bool,
    pub bundled_available: bool,
    pub bundled_version: String,
    pub local_version: String,
    pub minimize_to_tray: bool,
    pub strategies: Vec<StrategyItem>,
    pub selected_strategy: Option<String>,
    pub process: ProcessStatus,
    pub dir_error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ZapretDirInfo {
    pub zapret_dir: String,
    pub using_bundled: bool,
    pub bundled_version: String,
    pub local_version: String,
    pub strategies: Vec<StrategyItem>,
    pub selected_strategy: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FilterUpdateResult {
    pub filters: FiltersState,
    pub process: ProcessStatus,
    pub restarted: bool,
}

fn resolve_active_dir(
    cfg: &mut AppConfig,
    bundled_dir: Option<&Path>,
    config_path: &Path,
) -> (Option<PathBuf>, bool, Vec<StrategyItem>, Option<String>) {
    let mut dir_error: Option<String> = None;

    if let Some(saved) = cfg.zapret_dir.clone() {
        let p = PathBuf::from(&saved);
        if let Err(err) = validate_zapret_dir(&p) {
            dir_error = Some(err);
        } else {
            let strategies = scan_strategies(&p).unwrap_or_default();
            ensure_selected_strategy(cfg, &strategies);
            let _ = save_config(config_path, cfg);
            return (Some(p), false, strategies, None);
        }
    }

    if let Some(bundled) = bundled_dir {
        if validate_zapret_dir(bundled).is_ok() {
            let strategies = scan_strategies(bundled).unwrap_or_default();
            ensure_selected_strategy(cfg, &strategies);
            let _ = save_config(config_path, cfg);
            return (Some(bundled.to_path_buf()), true, strategies, None);
        }
    }

    if let Some(detected) = auto_detect_zapret_dir() {
        let detected_str = detected.to_string_lossy().to_string();
        let strategies = scan_strategies(&detected).unwrap_or_default();
        cfg.zapret_dir = Some(detected_str);
        ensure_selected_strategy(cfg, &strategies);
        let _ = save_config(config_path, cfg);
        return (Some(detected), false, strategies, None);
    }

    (None, false, Vec::new(), dir_error)
}

fn current_effective_dir(state: &AppState) -> Option<PathBuf> {
    let cfg = state.config.lock().unwrap();
    if let Some(ref custom) = cfg.zapret_dir {
        let p = PathBuf::from(custom);
        if validate_zapret_dir(&p).is_ok() {
            return Some(p);
        }
    }
    state.bundled_dir.clone()
}

fn is_using_bundled_mode(state: &AppState, active_dir: &Path) -> bool {
    let cfg = state.config.lock().unwrap();
    if cfg.zapret_dir.is_some() {
        return false;
    }
    state
        .bundled_dir
        .as_deref()
        .map(|b| b == active_dir)
        .unwrap_or(false)
}

fn verify_launch_integrity(
    app: &AppHandle,
    state: &AppState,
    zapret_dir: &Path,
) -> Result<(), String> {
    let is_bundled = is_using_bundled_mode(state, zapret_dir);
    let local_version = read_local_zapret_version(zapret_dir);
    let bundled_source = if is_bundled {
        find_bundled_source(app)
    } else {
        None
    };
    let store_path = hash_store_path_from_config(&state.config_path);
    verify_before_launch(
        zapret_dir,
        bundled_source.as_deref(),
        is_bundled,
        BUNDLED_VERSION,
        &local_version,
        Some(&store_path),
    )
}

fn ensure_selected_strategy(cfg: &mut AppConfig, strategies: &[StrategyItem]) {
    if strategies.is_empty() {
        cfg.last_strategy = None;
        return;
    }
    let valid_existing = cfg
        .last_strategy
        .as_ref()
        .map(|sel| strategies.iter().any(|s| &s.file_name == sel))
        .unwrap_or(false);

    if !valid_existing {
        cfg.last_strategy = Some(strategies[0].file_name.clone());
    }
}

fn sync_tray(app: &AppHandle) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let is_running = state.process.lock().unwrap().status().state == "running";
    let selected = state.config.lock().unwrap().last_strategy.clone();
    let strategies = current_effective_dir(&state)
        .and_then(|d| scan_strategies(&d).ok())
        .unwrap_or_default();
    tray::refresh_tray_menu(app, is_running, &strategies, selected.as_deref());
}

async fn restart_if_running(app: &AppHandle, state: &AppState) -> (ProcessStatus, bool) {
    let is_running = state.process.lock().unwrap().status().state == "running";
    if !is_running || !state.is_admin {
        return (state.process.lock().unwrap().status(), false);
    }
    let Some(dir) = current_effective_dir(state) else {
        return (state.process.lock().unwrap().status(), false);
    };
    let Some(strat) = state.config.lock().unwrap().last_strategy.clone() else {
        return (state.process.lock().unwrap().status(), false);
    };
    if let Err(err) = verify_launch_integrity(app, state, &dir) {
        let mut proc_guard = state.process.lock().unwrap();
        proc_guard.stop();
        let st = ProcessStatus {
            state: "error".to_string(),
            strategy: Some(strat),
            engine: None,
            pid: None,
            error: Some(err),
        };
        return (st, false);
    }
    let Ok(parsed) = parse_strategy_bat(&dir, &strat) else {
        return (state.process.lock().unwrap().status(), false);
    };

    let proc_arc = Arc::clone(&state.process);
    let app_clone = app.clone();
    let st = tokio::task::spawn_blocking(move || start_process(&proc_arc, &app_clone, strat, parsed))
        .await
        .unwrap_or_default();
    sync_tray(app);
    (st, true)
}

pub(crate) fn toggle_from_tray(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let Some(state) = app.try_state::<AppState>() else {
            return;
        };
        if state.autotest.running.load(Ordering::SeqCst) {
            return;
        }
        let currently_running = state.process.lock().unwrap().status().state == "running";
        let next_status = if currently_running {
            let proc_arc = Arc::clone(&state.process);
            tokio::task::spawn_blocking(move || proc_arc.lock().unwrap().stop())
                .await
                .unwrap_or_default()
        } else {
            if !state.is_admin {
                tray::show_main_window(&app);
                let st = ProcessStatus {
                    state: "error".to_string(),
                    strategy: state.config.lock().unwrap().last_strategy.clone(),
                    engine: None,
                    pid: None,
                    error: Some(
                        "Нет прав администратора. Запустите приложение от имени администратора."
                            .to_string(),
                    ),
                };
                let _ = app.emit("zapret-state-changed", st);
                return;
            }
            let Some(dir) = current_effective_dir(&state) else {
                tray::show_main_window(&app);
                return;
            };
            let Some(strat) = state.config.lock().unwrap().last_strategy.clone() else {
                tray::show_main_window(&app);
                return;
            };
            if let Err(e) = verify_launch_integrity(&app, &state, &dir) {
                tray::show_main_window(&app);
                let st = ProcessStatus {
                    state: "error".to_string(),
                    strategy: Some(strat),
                    engine: None,
                    pid: None,
                    error: Some(e),
                };
                let _ = app.emit("zapret-state-changed", st);
                sync_tray(&app);
                return;
            }
            match parse_strategy_bat(&dir, &strat) {
                Ok(parsed) => {
                    let proc_arc = Arc::clone(&state.process);
                    let app_clone = app.clone();
                    tokio::task::spawn_blocking(move || {
                        start_process(&proc_arc, &app_clone, strat, parsed)
                    })
                    .await
                    .unwrap_or_default()
                }
                Err(e) => ProcessStatus {
                    state: "error".to_string(),
                    strategy: Some(strat),
                    engine: None,
                    pid: None,
                    error: Some(e),
                },
            }
        };

        let _ = app.emit("zapret-state-changed", next_status);
        sync_tray(&app);
    });
}

pub(crate) fn switch_strategy_from_tray(app: AppHandle, file_name: String) {
    tauri::async_runtime::spawn(async move {
        let Some(state) = app.try_state::<AppState>() else {
            return;
        };
        if state.autotest.running.load(Ordering::SeqCst) {
            return;
        }
        let Some(dir) = current_effective_dir(&state) else {
            return;
        };
        if !dir.join(&file_name).is_file() {
            return;
        }
        {
            let mut cfg = state.config.lock().unwrap();
            cfg.last_strategy = Some(file_name.clone());
            let _ = save_config(&state.config_path, &cfg);
        }

        let (status, _) = restart_if_running(&app, &state).await;
        let _ = app.emit("strategy-changed-from-tray", &file_name);
        let _ = app.emit("zapret-state-changed", status);
        sync_tray(&app);
    });
}

pub(crate) fn exit_app_from_tray(app: AppHandle) {
    if let Some(state) = app.try_state::<AppState>() {
        state.force_exit.store(true, Ordering::SeqCst);
        state.autotest.cancel.store(true, Ordering::SeqCst);
        if let Ok(mut proc_guard) = state.process.lock() {
            proc_guard.stop();
        }
    }
    app.exit(0);
}

#[tauri::command]
fn get_initial_state(app: AppHandle, state: State<'_, AppState>) -> InitialState {
    let mut cfg = state.config.lock().unwrap();
    let (resolved_dir, using_bundled, strategies, dir_error) = resolve_active_dir(
        &mut cfg,
        state.bundled_dir.as_deref(),
        &state.config_path,
    );
    let selected_strategy = cfg.last_strategy.clone();
    let minimize_to_tray = cfg.minimize_to_tray;
    drop(cfg);

    let local_version = resolved_dir
        .as_deref()
        .map(read_local_zapret_version)
        .unwrap_or_else(|| BUNDLED_VERSION.to_string());
    let process = state.process.lock().unwrap().status();

    sync_tray(&app);

    InitialState {
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        is_admin: state.is_admin,
        zapret_dir: resolved_dir.map(|p| p.to_string_lossy().to_string()),
        using_bundled,
        bundled_available: state.bundled_dir.is_some(),
        bundled_version: BUNDLED_VERSION.to_string(),
        local_version,
        minimize_to_tray,
        strategies,
        selected_strategy,
        process,
        dir_error,
    }
}

#[tauri::command]
fn set_minimize_to_tray(enabled: bool, state: State<'_, AppState>) -> Result<bool, String> {
    let mut cfg = state.config.lock().unwrap();
    cfg.minimize_to_tray = enabled;
    save_config(&state.config_path, &cfg)?;
    Ok(enabled)
}

#[tauri::command]
fn set_zapret_dir(
    path: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ZapretDirInfo, String> {
    let dir = PathBuf::from(path.trim());
    validate_zapret_dir(&dir)?;
    let strategies = scan_strategies(&dir)?;
    if strategies.is_empty() {
        return Err("В выбранной папке не найдены файлы general*.bat.".to_string());
    }

    {
        let mut proc_guard = state.process.lock().unwrap();
        if proc_guard.status().state == "running" {
            proc_guard.stop();
        }
    }

    let mut cfg = state.config.lock().unwrap();
    cfg.zapret_dir = Some(dir.to_string_lossy().to_string());
    ensure_selected_strategy(&mut cfg, &strategies);
    save_config(&state.config_path, &cfg)?;
    let selected_strategy = cfg.last_strategy.clone();
    let zapret_dir = cfg.zapret_dir.clone().unwrap_or_default();
    drop(cfg);

    let local_version = read_local_zapret_version(&dir);
    sync_tray(&app);

    Ok(ZapretDirInfo {
        zapret_dir,
        using_bundled: false,
        bundled_version: BUNDLED_VERSION.to_string(),
        local_version,
        strategies,
        selected_strategy,
    })
}

#[tauri::command]
fn use_bundled_zapret(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ZapretDirInfo, String> {
    let bundled = state
        .bundled_dir
        .clone()
        .ok_or_else(|| "Встроенные стратегии недоступны.".to_string())?;
    validate_zapret_dir(&bundled)?;
    let strategies = scan_strategies(&bundled)?;

    {
        let mut proc_guard = state.process.lock().unwrap();
        if proc_guard.status().state == "running" {
            proc_guard.stop();
        }
    }

    let mut cfg = state.config.lock().unwrap();
    cfg.zapret_dir = None;
    ensure_selected_strategy(&mut cfg, &strategies);
    save_config(&state.config_path, &cfg)?;
    let selected_strategy = cfg.last_strategy.clone();
    drop(cfg);

    let local_version = read_local_zapret_version(&bundled);
    sync_tray(&app);

    Ok(ZapretDirInfo {
        zapret_dir: bundled.to_string_lossy().to_string(),
        using_bundled: true,
        bundled_version: BUNDLED_VERSION.to_string(),
        local_version,
        strategies,
        selected_strategy,
    })
}

#[tauri::command]
async fn pick_zapret_dir(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Option<ZapretDirInfo>, String> {
    let initial_dir = state
        .config
        .lock()
        .unwrap()
        .zapret_dir
        .clone()
        .map(PathBuf::from)
        .filter(|p| p.is_dir());

    let app_for_dialog = app.clone();
    let picked = tokio::task::spawn_blocking(move || {
        let mut builder = app_for_dialog
            .dialog()
            .file()
            .set_title("Выберите папку с zapret-discord-youtube");
        if let Some(dir) = initial_dir {
            builder = builder.set_directory(dir);
        }
        builder.blocking_pick_folder()
    })
    .await
    .map_err(|e| format!("Ошибка диалога выбора папки: {e}"))?;

    let Some(folder) = picked else {
        return Ok(None);
    };

    let path_str = folder
        .into_path()
        .map_err(|_| "Не удалось получить путь выбранной папки.".to_string())?
        .to_string_lossy()
        .to_string();

    let info = set_zapret_dir(path_str, app, state)?;
    Ok(Some(info))
}

#[tauri::command]
fn scan_strategies_cmd(state: State<'_, AppState>) -> Result<Vec<StrategyItem>, String> {
    let dir = current_effective_dir(&state)
        .ok_or_else(|| "Папка zapret не найдена.".to_string())?;
    validate_zapret_dir(&dir)?;
    let strategies = scan_strategies(&dir)?;
    let mut cfg = state.config.lock().unwrap();
    ensure_selected_strategy(&mut cfg, &strategies);
    let _ = save_config(&state.config_path, &cfg);
    Ok(strategies)
}

#[tauri::command]
async fn set_selected_strategy(
    file_name: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ProcessStatus, String> {
    let zapret_dir = current_effective_dir(&state)
        .ok_or_else(|| "Папка zapret не найдена.".to_string())?;

    let is_running = {
        let mut cfg = state.config.lock().unwrap();
        if !zapret_dir.join(&file_name).is_file() {
            return Err(format!("Стратегия «{file_name}» не найдена."));
        }
        cfg.last_strategy = Some(file_name.clone());
        save_config(&state.config_path, &cfg)?;
        state.process.lock().unwrap().status().state == "running"
    };

    let status = if is_running {
        if !state.is_admin {
            return Err(
                "Для запуска драйвера WinDivert требуются права администратора.".to_string(),
            );
        }
        verify_launch_integrity(&app, &state, &zapret_dir)?;
        let parsed = parse_strategy_bat(&zapret_dir, &file_name)?;
        let proc_arc = Arc::clone(&state.process);
        let app_clone = app.clone();
        tokio::task::spawn_blocking(move || start_process(&proc_arc, &app_clone, file_name, parsed))
            .await
            .map_err(|e| format!("Ошибка перезапуска стратегии: {e}"))?
    } else {
        state.process.lock().unwrap().status()
    };

    sync_tray(&app);
    Ok(status)
}

#[tauri::command]
async fn toggle_zapret(
    enable: bool,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ProcessStatus, String> {
    if !enable {
        let proc_arc = Arc::clone(&state.process);
        let status = tokio::task::spawn_blocking(move || proc_arc.lock().unwrap().stop())
            .await
            .map_err(|e| format!("Ошибка остановки процесса: {e}"))?;
        sync_tray(&app);
        return Ok(status);
    }

    if !state.is_admin {
        let err_msg =
            "Нет прав администратора. Закройте приложение и запустите его от имени администратора для работы WinDivert."
                .to_string();
        return Ok(ProcessStatus {
            state: "error".to_string(),
            strategy: state.config.lock().unwrap().last_strategy.clone(),
            engine: None,
            pid: None,
            error: Some(err_msg),
        });
    }

    let zapret_dir = current_effective_dir(&state).ok_or_else(|| {
        "Папка со стратегиями zapret не найдена. Выберите её вручную.".to_string()
    })?;

    let strategy_file = {
        let cfg = state.config.lock().unwrap();
        cfg.last_strategy
            .clone()
            .ok_or_else(|| "Выберите стратегию для запуска.".to_string())?
    };

    validate_zapret_dir(&zapret_dir)?;
    verify_launch_integrity(&app, &state, &zapret_dir)?;
    let parsed = parse_strategy_bat(&zapret_dir, &strategy_file)?;

    let proc_arc = Arc::clone(&state.process);
    let app_clone = app.clone();
    let status = tokio::task::spawn_blocking(move || {
        start_process(&proc_arc, &app_clone, strategy_file, parsed)
    })
    .await
    .map_err(|e| format!("Ошибка запуска процесса: {e}"))?;

    sync_tray(&app);
    Ok(status)
}

#[tauri::command]
fn start_autotest(app: AppHandle, state: State<'_, AppState>) -> Result<usize, String> {
    if !state.is_admin {
        return Err(
            "Для автоподбора стратегий запустите приложение от имени администратора (нужно для WinDivert)."
                .to_string(),
        );
    }

    let zapret_dir = current_effective_dir(&state)
        .ok_or_else(|| "Папка со стратегиями zapret не найдена.".to_string())?;
    validate_zapret_dir(&zapret_dir)?;
    verify_launch_integrity(&app, &state, &zapret_dir)?;
    let strategies = scan_strategies(&zapret_dir)?;
    if strategies.is_empty() {
        return Err("Не найдено ни одной стратегии для проверки.".to_string());
    }

    if state
        .autotest
        .running
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("Автоподбор уже запущен.".to_string());
    }

    state.autotest.cancel.store(false, Ordering::SeqCst);
    let total = strategies.len();

    spawn_autotest(
        app,
        zapret_dir,
        strategies,
        state.config_path.clone(),
        Arc::clone(&state.config),
        Arc::clone(&state.process),
        Arc::clone(&state.autotest.running),
        Arc::clone(&state.autotest.cancel),
    );

    Ok(total)
}

#[tauri::command]
fn cancel_autotest(state: State<'_, AppState>) -> bool {
    if state.autotest.running.load(Ordering::SeqCst) {
        state.autotest.cancel.store(true, Ordering::SeqCst);
        true
    } else {
        false
    }
}

#[tauri::command]
async fn check_services() -> ServicesProbeResult {
    probe::check_services().await
}

// === ФИЛЬТРЫ И РЕЖИМЫ ===

#[tauri::command]
fn get_filters_state(state: State<'_, AppState>) -> Result<FiltersState, String> {
    let dir = current_effective_dir(&state)
        .ok_or_else(|| "Папка zapret не найдена.".to_string())?;
    Ok(read_filters_state(&dir))
}

#[tauri::command]
async fn set_game_filter(
    mode: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<FilterUpdateResult, String> {
    let dir = current_effective_dir(&state)
        .ok_or_else(|| "Папка zapret не найдена.".to_string())?;
    let filters = set_game_filter_mode(&dir, &mode)?;
    let (process, restarted) = restart_if_running(&app, &state).await;
    Ok(FilterUpdateResult {
        filters,
        process,
        restarted,
    })
}

#[tauri::command]
async fn set_ipset_filter(
    mode: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<FilterUpdateResult, String> {
    let dir = current_effective_dir(&state)
        .ok_or_else(|| "Папка zapret не найдена.".to_string())?;
    let filters = set_ipset_mode(&dir, &mode)?;
    let (process, restarted) = restart_if_running(&app, &state).await;
    Ok(FilterUpdateResult {
        filters,
        process,
        restarted,
    })
}

#[tauri::command]
async fn set_youtube_ws(
    mode: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<FilterUpdateResult, String> {
    let dir = current_effective_dir(&state)
        .ok_or_else(|| "Папка zapret не найдена.".to_string())?;
    let filters = set_youtube_ws_mode(&dir, &mode)?;
    let (process, restarted) = restart_if_running(&app, &state).await;
    Ok(FilterUpdateResult {
        filters,
        process,
        restarted,
    })
}

#[tauri::command]
async fn set_active_fake(
    target: String,
    fake_name: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<FilterUpdateResult, String> {
    let dir = current_effective_dir(&state)
        .ok_or_else(|| "Папка zapret не найдена.".to_string())?;
    let filters = replace_active_fake(&dir, &target, &fake_name)?;
    let (process, restarted) = restart_if_running(&app, &state).await;
    Ok(FilterUpdateResult {
        filters,
        process,
        restarted,
    })
}

// === ПОЛЬЗОВАТЕЛЬСКИЕ СПИСКИ ===

#[tauri::command]
fn get_user_list(kind: String, state: State<'_, AppState>) -> Result<UserListData, String> {
    let dir = current_effective_dir(&state)
        .ok_or_else(|| "Папка zapret не найдена.".to_string())?;
    read_user_list(&dir, &kind)
}

#[tauri::command]
async fn save_user_list_cmd(
    kind: String,
    content: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<UserListData, String> {
    let dir = current_effective_dir(&state)
        .ok_or_else(|| "Папка zapret не найдена.".to_string())?;
    let saved = save_user_list(&dir, &kind, &content)?;
    let _ = restart_if_running(&app, &state).await;
    Ok(saved)
}

#[tauri::command]
async fn add_user_list_entry_cmd(
    kind: String,
    entry: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<UserListData, String> {
    let dir = current_effective_dir(&state)
        .ok_or_else(|| "Папка zapret не найдена.".to_string())?;
    let saved = add_user_list_entry(&dir, &kind, &entry)?;
    let _ = restart_if_running(&app, &state).await;
    Ok(saved)
}

// === ДИАГНОСТИКА, КЭШ DISCORD, ОБНОВЛЕНИЯ GITHUB ===

#[tauri::command]
async fn run_diagnostics_cmd(state: State<'_, AppState>) -> Result<DiagnosticsReport, String> {
    let dir = current_effective_dir(&state);
    let is_admin = state.is_admin;
    let is_bundled = dir
        .as_deref()
        .map(|d| is_using_bundled_mode(&state, d))
        .unwrap_or(false);
    let store_path = hash_store_path_from_config(&state.config_path);
    tokio::task::spawn_blocking(move || {
        run_diagnostics(dir.as_deref(), is_admin, is_bundled, Some(&store_path))
    })
    .await
    .map_err(|e| format!("Ошибка запуска диагностики: {e}"))
}

#[tauri::command]
async fn clear_discord_cache_cmd() -> Result<ActionResult, String> {
    tokio::task::spawn_blocking(clear_discord_cache)
        .await
        .map_err(|e| format!("Ошибка очистки кэша Discord: {e}"))?
}

#[tauri::command]
async fn check_zapret_update_cmd(state: State<'_, AppState>) -> Result<UpdateCheckResult, String> {
    let dir = current_effective_dir(&state)
        .ok_or_else(|| "Папка zapret не найдена.".to_string())?;
    check_zapret_update(&dir).await
}

#[tauri::command]
async fn update_zapret_cmd(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ActionResult, String> {
    let dir = current_effective_dir(&state)
        .ok_or_else(|| "Папка zapret не найдена.".to_string())?;

    // Stop winws2.exe before replacing files in bin/
    let was_running = {
        let mut proc_guard = state.process.lock().unwrap();
        let running = proc_guard.status().state == "running";
        if running {
            proc_guard.stop();
        }
        running
    };

    let store_path = hash_store_path_from_config(&state.config_path);
    let res = update_zapret_from_github(&dir, Some(&store_path)).await?;

    if was_running && state.is_admin {
        let _ = restart_if_running(&app, &state).await;
    }
    sync_tray(&app);
    Ok(res)
}

#[tauri::command]
async fn update_ipset_cmd(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ActionResult, String> {
    let dir = current_effective_dir(&state)
        .ok_or_else(|| "Папка zapret не найдена.".to_string())?;
    let res = update_ipset_from_github(&dir).await?;
    let _ = restart_if_running(&app, &state).await;
    Ok(res)
}

#[tauri::command]
async fn check_app_update_cmd() -> Result<AppUpdateCheck, String> {
    check_app_update().await
}

#[tauri::command]
async fn install_app_update_cmd(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ActionResult, String> {
    let updates_dir = app
        .path()
        .app_local_data_dir()
        .ok()
        .map(|d| d.join("updates"));
    let verified = download_app_installer(updates_dir.as_deref()).await?;

    // Stop active zapret child process and cancel any autotest before launching installer.
    state.autotest.cancel.store(true, Ordering::SeqCst);
    {
        let mut proc_guard = state.process.lock().unwrap();
        proc_guard.stop();
    }

    // Финальная проверка SHA-256 файла на диске непосредственно перед запуском.
    let actual_sha = sha256_file_hex(&verified.path)?;
    if !actual_sha.eq_ignore_ascii_case(&verified.expected_sha256) {
        let _ = std::fs::remove_file(&verified.path);
        return Err(
            "Обнаружена подмена установщика на диске перед запуском — установка отменена!"
                .to_string(),
        );
    }

    std::process::Command::new(&verified.path)
        .spawn()
        .map_err(|e| format!("Не удалось запустить установщик обновления: {e}"))?;

    state.force_exit.store(true, Ordering::SeqCst);
    let app_to_exit = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(350));
        app_to_exit.exit(0);
    });

    Ok(ActionResult {
        ok: true,
        message: "Подпись Ed25519 проверена. Установщик запущен, приложение сейчас закроется..."
            .to_string(),
    })
}

#[tauri::command]
fn open_external_url(url: String) -> Result<(), String> {
    open_github_url(&url)
}

pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let cfg_dir = app
                .path()
                .app_config_dir()
                .unwrap_or_else(|_| PathBuf::from("."));
            let config_path = cfg_dir.join("config.json");
            let mut loaded = load_config(&config_path);
            let bundled_dir = ensure_bundled_ready(app.handle()).ok();

            let (_, _, strategies, _) =
                resolve_active_dir(&mut loaded, bundled_dir.as_deref(), &config_path);
            let selected = loaded.last_strategy.clone();

            let state = AppState {
                config_path,
                bundled_dir,
                config: Arc::new(Mutex::new(loaded)),
                process: Arc::new(Mutex::new(ProcessManager::default())),
                autotest: AutotestController::default(),
                force_exit: AtomicBool::new(false),
                is_admin: admin::is_elevated(),
            };
            app.manage(state);

            let _ = tray::init_tray(app.handle(), false, &strategies, selected.as_deref());
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let app = window.app_handle();
                if let Some(state) = app.try_state::<AppState>() {
                    let force = state.force_exit.load(Ordering::SeqCst);
                    let to_tray = state.config.lock().unwrap().minimize_to_tray;
                    if !force && to_tray {
                        api.prevent_close();
                        let _ = window.hide();
                    }
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_initial_state,
            set_minimize_to_tray,
            set_zapret_dir,
            use_bundled_zapret,
            pick_zapret_dir,
            scan_strategies_cmd,
            set_selected_strategy,
            toggle_zapret,
            start_autotest,
            cancel_autotest,
            check_services,
            get_filters_state,
            set_game_filter,
            set_ipset_filter,
            set_youtube_ws,
            set_active_fake,
            get_user_list,
            save_user_list_cmd,
            add_user_list_entry_cmd,
            run_diagnostics_cmd,
            clear_discord_cache_cmd,
            check_zapret_update_cmd,
            update_zapret_cmd,
            update_ipset_cmd,
            check_app_update_cmd,
            install_app_update_cmd,
            open_external_url,
        ])
        .build(tauri::generate_context!())
        .expect("Ошибка инициализации Tauri");

    app.run(|app_handle, event| match event {
        RunEvent::ExitRequested { .. } | RunEvent::Exit => {
            if let Some(state) = app_handle.try_state::<AppState>() {
                state.autotest.cancel.store(true, Ordering::SeqCst);
                if let Ok(mut proc_guard) = state.process.lock() {
                    proc_guard.stop();
                }
            }
        }
        _ => {}
    });
}
