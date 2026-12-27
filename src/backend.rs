use crate::admin;
use crate::autotest::{spawn_autotest, AutotestController, AutotestFinished, AutotestProgress};
use crate::bundled::{ensure_bundled_ready, find_bundled_source, BUNDLED_VERSION};
use crate::config::{
    app_config_dir, app_local_data_dir, auto_detect_zapret_dir, load_config, save_config,
    validate_zapret_dir, AppConfig, StrategyAutotestScore,
};
use crate::filters::{
    read_filters_state, replace_active_fake, set_game_filter_mode, set_ipset_mode,
    set_youtube_ws_mode, FiltersState,
};
use crate::integrity::{hash_store_path_from_config, sha256_file_hex, verify_before_launch};
use crate::lists::{
    add_user_list_entry, read_user_list, save_user_list, AddListEntryOutcome, UserListData,
};
use crate::probe::{self, ServicesProbeResult};
use crate::process::{start_process, ProcessExitCallback, ProcessManager, ProcessStatus};
use crate::strategy::{parse_strategy_bat, scan_strategies, StrategyItem};
use crate::tools::{
    check_app_update, check_zapret_update, clear_discord_cache, download_app_installer,
    read_local_zapret_version, run_diagnostics, update_ipset_from_github,
    update_zapret_from_github, ActionResult, AppUpdateCheck, DiagnosticsReport, UpdateCheckResult,
};
use crate::tray::TrayVisualState;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};

#[derive(Debug, Clone)]
pub struct InitialSnapshot {
    pub app_version: String,
    pub is_admin: bool,
    pub zapret_dir: Option<String>,
    pub using_bundled: bool,
    pub bundled_available: bool,
    pub bundled_version: String,
    pub local_version: String,
    pub minimize_to_tray: bool,
    pub auto_start_bypass: bool,
    pub start_minimized: bool,
    pub autostart_with_windows: bool,
    pub autotest_results: BTreeMap<String, StrategyAutotestScore>,
    pub strategies: Vec<StrategyItem>,
    pub selected_strategy: Option<String>,
    pub process: ProcessStatus,
    pub dir_error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ZapretDirSnapshot {
    pub zapret_dir: String,
    pub using_bundled: bool,
    pub local_version: String,
    pub strategies: Vec<StrategyItem>,
    pub selected_strategy: Option<String>,
    pub process: ProcessStatus,
    pub filters: FiltersState,
}

#[derive(Debug, Clone)]
pub struct FilterUpdateOutcome {
    pub filters: FiltersState,
    pub process: ProcessStatus,
    pub restarted: bool,
    pub label: String,
}

#[derive(Debug, Clone)]
pub enum UiEvent {
    ProcessChanged {
        status: ProcessStatus,
        refresh_services: bool,
    },
    StrategySelected {
        file_name: String,
        status: ProcessStatus,
        refresh_services: bool,
    },
    DirChanged(Result<ZapretDirSnapshot, String>),
    DirPickerCancelled,
    ServicesChecked(ServicesProbeResult),
    AutotestProgress(AutotestProgress),
    AutotestFinished(AutotestFinished),
    FiltersLoaded(Result<FiltersState, String>),
    FilterUpdated(Result<FilterUpdateOutcome, String>),
    UserListLoaded(Result<UserListData, String>),
    UserListSaved {
        result: Result<UserListData, String>,
        process: Option<ProcessStatus>,
        restarted: bool,
    },
    UserListEntryAdded {
        result: Result<AddListEntryOutcome, String>,
        process: Option<ProcessStatus>,
        restarted: bool,
    },
    DiagnosticsReady(Result<DiagnosticsReport, String>),
    DiscordCacheCleared(Result<ActionResult, String>),
    ZapretUpdateChecked(Result<UpdateCheckResult, String>),
    ZapretUpdated {
        result: Result<ActionResult, String>,
        snapshot: Option<InitialSnapshot>,
        filters: Option<FiltersState>,
    },
    IpsetUpdated {
        result: Result<ActionResult, String>,
        process: Option<ProcessStatus>,
        filters: Option<FiltersState>,
        restarted: bool,
    },
    AppUpdateChecked {
        silent: bool,
        result: Result<AppUpdateCheck, String>,
    },
    AppUpdateInstallResult(Result<ActionResult, String>),
    AutostartUpdated(Result<bool, String>),
    SyncTray {
        visual_state: TrayVisualState,
        strategies: Vec<StrategyItem>,
        selected_strategy: Option<String>,
        autotest_results: BTreeMap<String, StrategyAutotestScore>,
    },
    RequestShowWindow,
    RequestExit,
}

pub struct AppCore {
    pub rt: tokio::runtime::Runtime,
    pub config_path: PathBuf,
    pub bundled_dir: Option<PathBuf>,
    pub config: Arc<Mutex<AppConfig>>,
    pub process: Arc<Mutex<ProcessManager>>,
    pub autotest: AutotestController,
    pub force_exit: AtomicBool,
    pub window_visible: Arc<AtomicBool>,
    pub window_minimized: Arc<AtomicBool>,
    pub is_admin: bool,
    process_op_lock: tokio::sync::Mutex<()>,
    ui_tx: mpsc::Sender<UiEvent>,
    egui_ctx: OnceLock<egui::Context>,
}

impl AppCore {
    pub fn new() -> (Arc<Self>, mpsc::Receiver<UiEvent>) {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .worker_threads(4)
            .build()
            .expect("Не удалось создать Tokio runtime");

        let cfg_dir = app_config_dir();
        let config_path = cfg_dir.join("config.json");
        let mut loaded = load_config(&config_path);
        let bundled_dir = ensure_bundled_ready().ok();
        let _ = resolve_active_dir(&mut loaded, bundled_dir.as_deref(), &config_path);

        let (ui_tx, ui_rx) = mpsc::channel();

        let core = Arc::new(Self {
            rt,
            config_path,
            bundled_dir,
            config: Arc::new(Mutex::new(loaded)),
            process: Arc::new(Mutex::new(ProcessManager::default())),
            autotest: AutotestController::default(),
            force_exit: AtomicBool::new(false),
            window_visible: Arc::new(AtomicBool::new(true)),
            window_minimized: Arc::new(AtomicBool::new(false)),
            is_admin: admin::is_elevated(),
            process_op_lock: tokio::sync::Mutex::new(()),
            ui_tx,
            egui_ctx: OnceLock::new(),
        });

        (core, ui_rx)
    }

    pub fn bind_egui_ctx(&self, ctx: egui::Context) {
        let _ = self.egui_ctx.set(ctx);
    }

    pub fn emit(&self, ev: UiEvent) {
        let _ = self.ui_tx.send(ev);
        if let Some(ctx) = self.egui_ctx.get() {
            ctx.request_repaint();
        }
    }

    pub fn wake_window_show(&self) {
        self.window_visible.store(true, Ordering::SeqCst);
        self.window_minimized.store(false, Ordering::SeqCst);
        if let Some(ctx) = self.egui_ctx.get() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            ctx.request_repaint();
        }
        crate::single_instance::focus_own_window_by_title("Zapret UI");
    }

    pub fn hide_window_to_tray(&self) {
        self.window_visible.store(false, Ordering::SeqCst);
        if let Some(ctx) = self.egui_ctx.get() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }
    }

    pub fn shutdown_on_exit(&self) {
        self.force_exit.store(true, Ordering::SeqCst);
        self.autotest.cancel.store(true, Ordering::SeqCst);
        if let Ok(mut guard) = self.process.lock() {
            guard.stop();
        }
    }

    pub fn request_graceful_exit(&self) {
        self.shutdown_on_exit();
        self.emit(UiEvent::RequestExit);
        if let Some(ctx) = self.egui_ctx.get() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            ctx.request_repaint();
        }
    }

    pub fn make_exit_callback(self: &Arc<Self>) -> ProcessExitCallback {
        let weak = Arc::downgrade(self);
        Arc::new(move |status: ProcessStatus| {
            if let Some(core) = weak.upgrade() {
                if !core.autotest.running.load(Ordering::SeqCst) {
                    core.sync_tray();
                    core.emit(UiEvent::ProcessChanged {
                        status,
                        refresh_services: true,
                    });
                }
            }
        })
    }

    pub fn initial_snapshot(&self) -> InitialSnapshot {
        let mut cfg = self.config.lock().unwrap();
        let (resolved_dir, using_bundled, strategies, dir_error) =
            resolve_active_dir(&mut cfg, self.bundled_dir.as_deref(), &self.config_path);
        let selected_strategy = cfg.last_strategy.clone();
        let minimize_to_tray = cfg.minimize_to_tray;
        let auto_start_bypass = cfg.auto_start_bypass;
        let start_minimized = cfg.start_minimized;
        let autotest_results = cfg.last_autotest_results.clone();
        drop(cfg);

        let local_version = resolved_dir
            .as_deref()
            .map(read_local_zapret_version)
            .unwrap_or_else(|| BUNDLED_VERSION.to_string());
        let process = self.process.lock().unwrap().status();

        InitialSnapshot {
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            is_admin: self.is_admin,
            zapret_dir: resolved_dir.map(|p| p.to_string_lossy().to_string()),
            using_bundled,
            bundled_available: self.bundled_dir.is_some(),
            bundled_version: BUNDLED_VERSION.to_string(),
            local_version,
            minimize_to_tray,
            auto_start_bypass,
            start_minimized,
            autostart_with_windows: crate::autostart::is_autostart_enabled(),
            autotest_results,
            strategies,
            selected_strategy,
            process,
            dir_error,
        }
    }

    pub fn current_effective_dir(&self) -> Option<PathBuf> {
        let cfg = self.config.lock().unwrap();
        if let Some(ref custom) = cfg.zapret_dir {
            let p = PathBuf::from(custom);
            if validate_zapret_dir(&p).is_ok() {
                return Some(p);
            }
        }
        self.bundled_dir.clone()
    }

    pub fn is_using_bundled_mode(&self, active_dir: &Path) -> bool {
        let cfg = self.config.lock().unwrap();
        if cfg.zapret_dir.is_some() {
            return false;
        }
        self.bundled_dir
            .as_deref()
            .map(|b| b == active_dir)
            .unwrap_or(false)
    }

    pub fn sync_tray(&self) {
        let proc_state = self.process.lock().unwrap().status().state;
        let autotest_active = self.autotest.running.load(Ordering::SeqCst);
        let visual_state = TrayVisualState::from_status(&proc_state, autotest_active);
        let (selected_strategy, autotest_results) = {
            let cfg = self.config.lock().unwrap();
            (cfg.last_strategy.clone(), cfg.last_autotest_results.clone())
        };
        let strategies = self
            .current_effective_dir()
            .and_then(|d| scan_strategies(&d).ok())
            .unwrap_or_default();
        self.emit(UiEvent::SyncTray {
            visual_state,
            strategies,
            selected_strategy,
            autotest_results,
        });
    }

    fn verify_launch_integrity(&self, zapret_dir: &Path) -> Result<(), String> {
        let is_bundled = self.is_using_bundled_mode(zapret_dir);
        let local_version = read_local_zapret_version(zapret_dir);
        let bundled_source = if is_bundled {
            find_bundled_source()
        } else {
            None
        };
        let store_path = hash_store_path_from_config(&self.config_path);
        verify_before_launch(
            zapret_dir,
            bundled_source.as_deref(),
            is_bundled,
            BUNDLED_VERSION,
            &local_version,
            Some(&store_path),
        )
    }

    /// Запускает текущую выбранную стратегию (используется как при включении, так и для перезапуска после обновлений/фильтров).
    async fn start_selected_strategy(self: &Arc<Self>, dir: &Path, strat: String) -> ProcessStatus {
        if !self.is_admin {
            return ProcessStatus {
                state: "error".to_string(),
                strategy: Some(strat),
                engine: None,
                pid: None,
                error: Some(
                    "Нет прав администратора. Нажмите «Запустить от админа» для работы драйвера WinDivert."
                        .to_string(),
                ),
            };
        }
        if let Err(err) = self.verify_launch_integrity(dir) {
            let st = self
                .process
                .lock()
                .unwrap()
                .set_error(Some(strat), err);
            self.sync_tray();
            return st;
        }
        let parsed = match parse_strategy_bat(dir, &strat) {
            Ok(p) => p,
            Err(err) => {
                let st = self
                    .process
                    .lock()
                    .unwrap()
                    .set_error(Some(strat), err);
                self.sync_tray();
                return st;
            }
        };

        let proc_arc = Arc::clone(&self.process);
        let exit_cb = self.make_exit_callback();
        let st = tokio::task::spawn_blocking(move || {
            start_process(&proc_arc, Some(exit_cb), strat, parsed)
        })
        .await
        .unwrap_or_default();
        self.sync_tray();
        st
    }

    async fn restart_if_running(self: &Arc<Self>) -> (ProcessStatus, bool) {
        let is_running = self.process.lock().unwrap().status().state == "running";
        if !is_running {
            return (self.process.lock().unwrap().status(), false);
        }
        let Some(dir) = self.current_effective_dir() else {
            return (self.process.lock().unwrap().status(), false);
        };
        let strat_opt = { self.config.lock().unwrap().last_strategy.clone() };
        let Some(strat) = strat_opt else {
            return (self.process.lock().unwrap().status(), false);
        };
        let st = self.start_selected_strategy(&dir, strat).await;
        (st.clone(), st.state == "running")
    }

    pub fn set_minimize_to_tray(&self, enabled: bool) -> Result<bool, String> {
        let mut cfg = self.config.lock().unwrap();
        cfg.minimize_to_tray = enabled;
        save_config(&self.config_path, &cfg)?;
        Ok(enabled)
    }

    pub fn set_auto_start_bypass(&self, enabled: bool) -> Result<bool, String> {
        let mut cfg = self.config.lock().unwrap();
        cfg.auto_start_bypass = enabled;
        save_config(&self.config_path, &cfg)?;
        Ok(enabled)
    }

    pub fn set_start_minimized(&self, enabled: bool) -> Result<bool, String> {
        let mut cfg = self.config.lock().unwrap();
        cfg.start_minimized = enabled;
        save_config(&self.config_path, &cfg)?;
        Ok(enabled)
    }

    pub fn spawn_set_autostart_with_windows(self: &Arc<Self>, enabled: bool) {
        let core = Arc::clone(self);
        let is_admin = self.is_admin;
        self.rt.spawn(async move {
            let res = tokio::task::spawn_blocking(move || {
                crate::autostart::set_autostart_enabled(enabled, is_admin)
            })
            .await
            .map_err(|e| format!("Ошибка настройки автозапуска: {e}"))
            .and_then(|r| r);
            core.emit(UiEvent::AutostartUpdated(res));
        });
    }

    pub fn spawn_restart_zapret(self: &Arc<Self>) {
        let core = Arc::clone(self);
        self.rt.spawn(async move {
            let _op = core.process_op_lock.lock().await;
            if core.autotest.running.load(Ordering::SeqCst) {
                return;
            }
            let Some(dir) = core.current_effective_dir() else {
                core.wake_window_show();
                let st = core.process.lock().unwrap().set_error(
                    None,
                    "Папка со стратегиями zapret не найдена.".to_string(),
                );
                core.emit(UiEvent::ProcessChanged {
                    status: st,
                    refresh_services: false,
                });
                return;
            };
            let strat_opt = { core.config.lock().unwrap().last_strategy.clone() };
            let Some(strat) = strat_opt else {
                core.wake_window_show();
                let st = core.process.lock().unwrap().set_error(
                    None,
                    "Выберите стратегию для запуска.".to_string(),
                );
                core.emit(UiEvent::ProcessChanged {
                    status: st,
                    refresh_services: false,
                });
                return;
            };
            let st = core.start_selected_strategy(&dir, strat).await;
            if st.state == "error" {
                core.wake_window_show();
            }
            let refresh = st.state == "running";
            core.emit(UiEvent::ProcessChanged {
                status: st,
                refresh_services: refresh,
            });
        });
    }

    pub fn spawn_toggle_autotest_from_tray(self: &Arc<Self>) {
        if self.autotest.running.load(Ordering::SeqCst) {
            self.cancel_autotest();
            return;
        }
        let core = Arc::clone(self);
        if let Err(err) = core.start_autotest() {
            core.wake_window_show();
            let strat = core.config.lock().unwrap().last_strategy.clone();
            let st = core.process.lock().unwrap().set_error(strat, err);
            core.sync_tray();
            core.emit(UiEvent::ProcessChanged {
                status: st,
                refresh_services: false,
            });
        }
    }

    pub fn spawn_check_services(self: &Arc<Self>) {
        let core = Arc::clone(self);
        self.rt.spawn(async move {
            let res = probe::check_services().await;
            core.emit(UiEvent::ServicesChecked(res));
        });
    }

    pub fn spawn_toggle_zapret(self: &Arc<Self>, enable: bool, show_window_on_error: bool) {
        let core = Arc::clone(self);
        self.rt.spawn(async move {
            let _op = core.process_op_lock.lock().await;
            if core.autotest.running.load(Ordering::SeqCst) {
                let st = core.process.lock().unwrap().status();
                core.emit(UiEvent::ProcessChanged {
                    status: st,
                    refresh_services: false,
                });
                return;
            }
            let status = if !enable {
                let proc_arc = Arc::clone(&core.process);
                let st = tokio::task::spawn_blocking(move || proc_arc.lock().unwrap().stop())
                    .await
                    .unwrap_or_default();
                core.sync_tray();
                st
            } else {
                let Some(dir) = core.current_effective_dir() else {
                    if show_window_on_error {
                        core.wake_window_show();
                    }
                    let st = ProcessStatus {
                        state: "error".to_string(),
                        strategy: None,
                        engine: None,
                        pid: None,
                        error: Some(
                            "Папка со стратегиями zapret не найдена. Выберите её вручную."
                                .to_string(),
                        ),
                    };
                    core.emit(UiEvent::ProcessChanged {
                        status: st,
                        refresh_services: false,
                    });
                    return;
                };
                let strat_opt = { core.config.lock().unwrap().last_strategy.clone() };
                let Some(strat) = strat_opt else {
                    if show_window_on_error {
                        core.wake_window_show();
                    }
                    let st = ProcessStatus {
                        state: "error".to_string(),
                        strategy: None,
                        engine: None,
                        pid: None,
                        error: Some("Выберите стратегию для запуска.".to_string()),
                    };
                    core.emit(UiEvent::ProcessChanged {
                        status: st,
                        refresh_services: false,
                    });
                    return;
                };
                if let Err(err) = validate_zapret_dir(&dir) {
                    if show_window_on_error {
                        core.wake_window_show();
                    }
                    let st = core.process.lock().unwrap().set_error(Some(strat), err);
                    core.sync_tray();
                    st
                } else {
                    let st = core.start_selected_strategy(&dir, strat).await;
                    if show_window_on_error && st.state == "error" {
                        core.wake_window_show();
                    }
                    st
                }
            };

            let should_probe = status.state == "running" || status.state == "stopped";
            core.emit(UiEvent::ProcessChanged {
                status,
                refresh_services: should_probe,
            });
        });
    }

    pub fn spawn_toggle_from_tray(self: &Arc<Self>) {
        let is_running = self.process.lock().unwrap().status().state == "running";
        self.spawn_toggle_zapret(!is_running, true);
    }

    pub fn spawn_select_strategy(
        self: &Arc<Self>,
        file_name: String,
        show_window_on_error: bool,
    ) {
        let core = Arc::clone(self);
        self.rt.spawn(async move {
            let _op = core.process_op_lock.lock().await;
            if core.autotest.running.load(Ordering::SeqCst) {
                let current = core
                    .config
                    .lock()
                    .unwrap()
                    .last_strategy
                    .clone()
                    .unwrap_or(file_name);
                let st = core.process.lock().unwrap().status();
                core.emit(UiEvent::StrategySelected {
                    file_name: current,
                    status: st,
                    refresh_services: false,
                });
                return;
            }
            let Some(dir) = core.current_effective_dir() else {
                if show_window_on_error {
                    core.wake_window_show();
                }
                let st = core.process.lock().unwrap().set_error(
                    Some(file_name.clone()),
                    "Папка со стратегиями zapret не найдена.".to_string(),
                );
                core.emit(UiEvent::StrategySelected {
                    file_name,
                    status: st,
                    refresh_services: false,
                });
                return;
            };
            if !dir.join(&file_name).is_file() {
                if show_window_on_error {
                    core.wake_window_show();
                }
                let st = core.process.lock().unwrap().set_error(
                    Some(file_name.clone()),
                    format!("Стратегия «{file_name}» не найдена."),
                );
                core.emit(UiEvent::StrategySelected {
                    file_name,
                    status: st,
                    refresh_services: false,
                });
                return;
            }

            let was_running = {
                let mut cfg = core.config.lock().unwrap();
                cfg.last_strategy = Some(file_name.clone());
                if let Err(err) = save_config(&core.config_path, &cfg) {
                    if show_window_on_error {
                        core.wake_window_show();
                    }
                    let st = core
                        .process
                        .lock()
                        .unwrap()
                        .set_error(Some(file_name.clone()), err);
                    core.emit(UiEvent::StrategySelected {
                        file_name,
                        status: st,
                        refresh_services: false,
                    });
                    return;
                }
                core.process.lock().unwrap().status().state == "running"
            };

            let status = if was_running {
                let st = core.start_selected_strategy(&dir, file_name.clone()).await;
                if show_window_on_error && st.state == "error" {
                    core.wake_window_show();
                }
                st
            } else {
                core.sync_tray();
                core.process.lock().unwrap().status()
            };

            let refresh = was_running && status.state == "running";
            core.emit(UiEvent::StrategySelected {
                file_name,
                status,
                refresh_services: refresh,
            });
        });
    }

    pub fn spawn_pick_zapret_dir(self: &Arc<Self>) {
        let core = Arc::clone(self);
        self.rt.spawn(async move {
            let _op = core.process_op_lock.lock().await;
            if core.autotest.running.load(Ordering::SeqCst) {
                core.emit(UiEvent::DirPickerCancelled);
                return;
            }
            let initial_dir = core
                .config
                .lock()
                .unwrap()
                .zapret_dir
                .clone()
                .map(PathBuf::from)
                .filter(|p| p.is_dir());

            let picked = tokio::task::spawn_blocking(move || {
                let mut dialog =
                    rfd::FileDialog::new().set_title("Выберите папку с zapret-discord-youtube");
                if let Some(dir) = initial_dir {
                    dialog = dialog.set_directory(dir);
                }
                dialog.pick_folder()
            })
            .await
            .ok()
            .flatten();

            let Some(folder) = picked else {
                core.emit(UiEvent::DirPickerCancelled);
                return;
            };

            let res = core.apply_custom_dir(&folder);
            core.emit(UiEvent::DirChanged(res));
        });
    }

    fn apply_custom_dir(&self, dir: &Path) -> Result<ZapretDirSnapshot, String> {
        validate_zapret_dir(dir)?;
        let strategies = scan_strategies(dir)?;
        if strategies.is_empty() {
            return Err("В выбранной папке не найдены файлы general*.bat.".to_string());
        }

        let proc_status = {
            let mut proc_guard = self.process.lock().unwrap();
            if proc_guard.status().state == "running" {
                proc_guard.stop()
            } else {
                proc_guard.status()
            }
        };

        let mut cfg = self.config.lock().unwrap();
        cfg.zapret_dir = Some(dir.to_string_lossy().to_string());
        cfg.last_autotest_results.clear();
        ensure_selected_strategy(&mut cfg, &strategies);
        save_config(&self.config_path, &cfg)?;
        let selected_strategy = cfg.last_strategy.clone();
        let zapret_dir = cfg.zapret_dir.clone().unwrap_or_default();
        drop(cfg);

        let local_version = read_local_zapret_version(dir);
        let filters = read_filters_state(dir);
        self.sync_tray();

        Ok(ZapretDirSnapshot {
            zapret_dir,
            using_bundled: false,
            local_version,
            strategies,
            selected_strategy,
            process: proc_status,
            filters,
        })
    }

    pub fn spawn_use_bundled(self: &Arc<Self>) {
        let core = Arc::clone(self);
        self.rt.spawn(async move {
            let _op = core.process_op_lock.lock().await;
            if core.autotest.running.load(Ordering::SeqCst) {
                core.emit(UiEvent::DirPickerCancelled);
                return;
            }
            let res: Result<ZapretDirSnapshot, String> = (|| {
                let bundled = core
                    .bundled_dir
                    .clone()
                    .ok_or_else(|| "Встроенные стратегии недоступны.".to_string())?;
                validate_zapret_dir(&bundled)?;
                let strategies = scan_strategies(&bundled)?;

                let proc_status = {
                    let mut proc_guard = core.process.lock().unwrap();
                    if proc_guard.status().state == "running" {
                        proc_guard.stop()
                    } else {
                        proc_guard.status()
                    }
                };

                let mut cfg = core.config.lock().unwrap();
                cfg.zapret_dir = None;
                cfg.last_autotest_results.clear();
                ensure_selected_strategy(&mut cfg, &strategies);
                save_config(&core.config_path, &cfg)?;
                let selected_strategy = cfg.last_strategy.clone();
                drop(cfg);

                let local_version = read_local_zapret_version(&bundled);
                let filters = read_filters_state(&bundled);
                core.sync_tray();

                Ok(ZapretDirSnapshot {
                    zapret_dir: bundled.to_string_lossy().to_string(),
                    using_bundled: true,
                    local_version,
                    strategies,
                    selected_strategy,
                    process: proc_status,
                    filters,
                })
            })();
            core.emit(UiEvent::DirChanged(res));
        });
    }

    pub fn start_autotest(self: &Arc<Self>) -> Result<usize, String> {
        if !self.is_admin {
            return Err(
                "Для автоподбора стратегий нужны права администратора (для драйвера WinDivert)."
                    .to_string(),
            );
        }

        let zapret_dir = self
            .current_effective_dir()
            .ok_or_else(|| "Папка со стратегиями zapret не найдена.".to_string())?;
        validate_zapret_dir(&zapret_dir)?;
        self.verify_launch_integrity(&zapret_dir)?;
        let strategies = scan_strategies(&zapret_dir)?;
        if strategies.is_empty() {
            return Err("Не найдено ни одной стратегии для проверки.".to_string());
        }

        if self
            .autotest
            .running
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err("Автоподбор уже запущен.".to_string());
        }

        self.autotest.cancel.store(false, Ordering::SeqCst);
        let total = strategies.len();
        // Сразу переключаем иконку трея в голубое состояние Testing.
        self.sync_tray();

        let core_prog = Arc::clone(self);
        let on_progress = Arc::new(move |p: AutotestProgress| {
            core_prog.emit(UiEvent::AutotestProgress(p));
        });

        let core_fin = Arc::clone(self);
        let on_finished = Arc::new(move |fin: AutotestFinished| {
            // Исправление бага #2: всегда синхронизируем системный трей после завершения автоподбора!
            core_fin.sync_tray();
            core_fin.emit(UiEvent::AutotestFinished(fin));
        });

        let exit_cb = self.make_exit_callback();

        spawn_autotest(
            self.rt.handle().clone(),
            zapret_dir,
            strategies,
            self.config_path.clone(),
            Arc::clone(&self.config),
            Arc::clone(&self.process),
            Arc::clone(&self.autotest.running),
            Arc::clone(&self.autotest.cancel),
            on_progress,
            on_finished,
            Some(exit_cb),
        );

        Ok(total)
    }

    pub fn cancel_autotest(&self) -> bool {
        if self.autotest.running.load(Ordering::SeqCst) {
            self.autotest.cancel.store(true, Ordering::SeqCst);
            true
        } else {
            false
        }
    }

    pub fn spawn_load_filters(self: &Arc<Self>) {
        let core = Arc::clone(self);
        self.rt.spawn(async move {
            let res = core
                .current_effective_dir()
                .ok_or_else(|| "Папка zapret не найдена.".to_string())
                .map(|dir| read_filters_state(&dir));
            core.emit(UiEvent::FiltersLoaded(res));
        });
    }

    pub fn spawn_set_game_filter(self: &Arc<Self>, mode: String, label: String) {
        let core = Arc::clone(self);
        self.rt.spawn(async move {
            let _op = core.process_op_lock.lock().await;
            if core.autotest.running.load(Ordering::SeqCst) {
                core.emit(UiEvent::FilterUpdated(Err(
                    "Дождитесь завершения автоподбора стратегий.".to_string(),
                )));
                return;
            }
            let res = match core.current_effective_dir() {
                None => Err("Папка zapret не найдена.".to_string()),
                Some(dir) => match set_game_filter_mode(&dir, &mode) {
                    Ok(filters) => {
                        let (process, restarted) = core.restart_if_running().await;
                        Ok(FilterUpdateOutcome {
                            filters,
                            process,
                            restarted,
                            label,
                        })
                    }
                    Err(e) => Err(e),
                },
            };
            core.emit(UiEvent::FilterUpdated(res));
        });
    }

    pub fn spawn_set_ipset_filter(self: &Arc<Self>, mode: String, label: String) {
        let core = Arc::clone(self);
        self.rt.spawn(async move {
            let _op = core.process_op_lock.lock().await;
            if core.autotest.running.load(Ordering::SeqCst) {
                core.emit(UiEvent::FilterUpdated(Err(
                    "Дождитесь завершения автоподбора стратегий.".to_string(),
                )));
                return;
            }
            let res = match core.current_effective_dir() {
                None => Err("Папка zapret не найдена.".to_string()),
                Some(dir) => match set_ipset_mode(&dir, &mode) {
                    Ok(filters) => {
                        let (process, restarted) = core.restart_if_running().await;
                        Ok(FilterUpdateOutcome {
                            filters,
                            process,
                            restarted,
                            label,
                        })
                    }
                    Err(e) => Err(e),
                },
            };
            core.emit(UiEvent::FilterUpdated(res));
        });
    }

    pub fn spawn_set_youtube_ws(self: &Arc<Self>, mode: String, label: String) {
        let core = Arc::clone(self);
        self.rt.spawn(async move {
            let _op = core.process_op_lock.lock().await;
            if core.autotest.running.load(Ordering::SeqCst) {
                core.emit(UiEvent::FilterUpdated(Err(
                    "Дождитесь завершения автоподбора стратегий.".to_string(),
                )));
                return;
            }
            let res = match core.current_effective_dir() {
                None => Err("Папка zapret не найдена.".to_string()),
                Some(dir) => match set_youtube_ws_mode(&dir, &mode) {
                    Ok(filters) => {
                        let (process, restarted) = core.restart_if_running().await;
                        Ok(FilterUpdateOutcome {
                            filters,
                            process,
                            restarted,
                            label,
                        })
                    }
                    Err(e) => Err(e),
                },
            };
            core.emit(UiEvent::FilterUpdated(res));
        });
    }

    pub fn spawn_set_active_fake(
        self: &Arc<Self>,
        target: String,
        fake_name: String,
        label: String,
    ) {
        let core = Arc::clone(self);
        self.rt.spawn(async move {
            let _op = core.process_op_lock.lock().await;
            if core.autotest.running.load(Ordering::SeqCst) {
                core.emit(UiEvent::FilterUpdated(Err(
                    "Дождитесь завершения автоподбора стратегий.".to_string(),
                )));
                return;
            }
            let res = match core.current_effective_dir() {
                None => Err("Папка zapret не найдена.".to_string()),
                Some(dir) => match replace_active_fake(&dir, &target, &fake_name) {
                    Ok(filters) => {
                        let (process, restarted) = core.restart_if_running().await;
                        Ok(FilterUpdateOutcome {
                            filters,
                            process,
                            restarted,
                            label,
                        })
                    }
                    Err(e) => Err(e),
                },
            };
            core.emit(UiEvent::FilterUpdated(res));
        });
    }

    pub fn spawn_load_user_list(self: &Arc<Self>, kind: String) {
        let core = Arc::clone(self);
        self.rt.spawn(async move {
            let res = core
                .current_effective_dir()
                .ok_or_else(|| "Папка zapret не найдена.".to_string())
                .and_then(|dir| read_user_list(&dir, &kind));
            core.emit(UiEvent::UserListLoaded(res));
        });
    }

    pub fn spawn_save_user_list(self: &Arc<Self>, kind: String, content: String) {
        let core = Arc::clone(self);
        self.rt.spawn(async move {
            let _op = core.process_op_lock.lock().await;
            if core.autotest.running.load(Ordering::SeqCst) {
                core.emit(UiEvent::UserListSaved {
                    result: Err("Дождитесь завершения автоподбора стратегий.".to_string()),
                    process: None,
                    restarted: false,
                });
                return;
            }
            let res = core
                .current_effective_dir()
                .ok_or_else(|| "Папка zapret не найдена.".to_string())
                .and_then(|dir| save_user_list(&dir, &kind, &content));
            let (process, restarted) = if res.is_ok() {
                // Исправление бага #4: возвращаем обновлённый ProcessStatus после перезапуска!
                let (st, r) = core.restart_if_running().await;
                (Some(st), r)
            } else {
                (None, false)
            };
            core.emit(UiEvent::UserListSaved {
                result: res,
                process,
                restarted,
            });
        });
    }

    pub fn spawn_add_user_list_entry(self: &Arc<Self>, kind: String, entry: String) {
        let core = Arc::clone(self);
        self.rt.spawn(async move {
            let _op = core.process_op_lock.lock().await;
            if core.autotest.running.load(Ordering::SeqCst) {
                core.emit(UiEvent::UserListEntryAdded {
                    result: Err("Дождитесь завершения автоподбора стратегий.".to_string()),
                    process: None,
                    restarted: false,
                });
                return;
            }
            let res = core
                .current_effective_dir()
                .ok_or_else(|| "Папка zapret не найдена.".to_string())
                .and_then(|dir| add_user_list_entry(&dir, &kind, &entry));
            let (process, restarted) = match &res {
                Ok(out) if !out.already_existed => {
                    let (st, r) = core.restart_if_running().await;
                    (Some(st), r)
                }
                _ => (None, false),
            };
            core.emit(UiEvent::UserListEntryAdded {
                result: res,
                process,
                restarted,
            });
        });
    }

    pub fn spawn_run_diagnostics(self: &Arc<Self>) {
        let core = Arc::clone(self);
        self.rt.spawn(async move {
            let dir = core.current_effective_dir();
            let is_admin = core.is_admin;
            let is_bundled = dir
                .as_deref()
                .map(|d| core.is_using_bundled_mode(d))
                .unwrap_or(false);
            let store_path = hash_store_path_from_config(&core.config_path);
            let res = tokio::task::spawn_blocking(move || {
                run_diagnostics(dir.as_deref(), is_admin, is_bundled, Some(&store_path))
            })
            .await
            .map_err(|e| format!("Ошибка запуска диагностики: {e}"));
            core.emit(UiEvent::DiagnosticsReady(res));
        });
    }

    pub fn spawn_clear_discord_cache(self: &Arc<Self>) {
        let core = Arc::clone(self);
        self.rt.spawn(async move {
            let res = tokio::task::spawn_blocking(clear_discord_cache)
                .await
                .map_err(|e| format!("Ошибка очистки кэша Discord: {e}"))
                .and_then(|r| r);
            core.emit(UiEvent::DiscordCacheCleared(res));
        });
    }

    pub fn spawn_check_zapret_update(self: &Arc<Self>) {
        let core = Arc::clone(self);
        self.rt.spawn(async move {
            let res = match core.current_effective_dir() {
                None => Err("Папка zapret не найдена.".to_string()),
                Some(dir) => check_zapret_update(&dir).await,
            };
            core.emit(UiEvent::ZapretUpdateChecked(res));
        });
    }

    pub fn spawn_update_zapret(self: &Arc<Self>) {
        let core = Arc::clone(self);
        self.rt.spawn(async move {
            let _op = core.process_op_lock.lock().await;
            if core.autotest.running.load(Ordering::SeqCst) {
                core.emit(UiEvent::ZapretUpdated {
                    result: Err("Дождитесь завершения автоподбора стратегий.".to_string()),
                    snapshot: None,
                    filters: None,
                });
                return;
            }
            let Some(dir) = core.current_effective_dir() else {
                core.emit(UiEvent::ZapretUpdated {
                    result: Err("Папка zapret не найдена.".to_string()),
                    snapshot: None,
                    filters: None,
                });
                return;
            };

            // Останавливаем winws2.exe перед перезаписью файлов в bin/
            let was_running = {
                let mut proc_guard = core.process.lock().unwrap();
                let running = proc_guard.status().state == "running";
                if running {
                    proc_guard.stop();
                }
                running
            };

            let store_path = hash_store_path_from_config(&core.config_path);
            let update_res = update_zapret_from_github(&dir, Some(&store_path)).await;

            // Пересканируем стратегии и при необходимости обновляем выбранную
            if update_res.is_ok() {
                if let Ok(strategies) = scan_strategies(&dir) {
                    let mut cfg = core.config.lock().unwrap();
                    ensure_selected_strategy(&mut cfg, &strategies);
                    let _ = save_config(&core.config_path, &cfg);
                }
            }

            // Исправление бага #1: если обход был активен до обновления — ЗАПУСКАЕМ его заново напрямую,
            // а не через restart_if_running() (который видел уже остановленный процесс и ничего не делал)!
            if was_running && core.is_admin {
                let strat_opt = { core.config.lock().unwrap().last_strategy.clone() };
                if let Some(strat) = strat_opt {
                    let _ = core.start_selected_strategy(&dir, strat).await;
                }
            }

            core.sync_tray();
            let snapshot = Some(core.initial_snapshot());
            let filters = Some(read_filters_state(&dir));

            core.emit(UiEvent::ZapretUpdated {
                result: update_res,
                snapshot,
                filters,
            });
        });
    }

    pub fn spawn_update_ipset(self: &Arc<Self>) {
        let core = Arc::clone(self);
        self.rt.spawn(async move {
            let _op = core.process_op_lock.lock().await;
            if core.autotest.running.load(Ordering::SeqCst) {
                core.emit(UiEvent::IpsetUpdated {
                    result: Err("Дождитесь завершения автоподбора стратегий.".to_string()),
                    process: None,
                    filters: None,
                    restarted: false,
                });
                return;
            }
            let Some(dir) = core.current_effective_dir() else {
                core.emit(UiEvent::IpsetUpdated {
                    result: Err("Папка zapret не найдена.".to_string()),
                    process: None,
                    filters: None,
                    restarted: false,
                });
                return;
            };

            let res = update_ipset_from_github(&dir).await;
            let (process, filters, restarted) = if res.is_ok() {
                let (st, r) = core.restart_if_running().await;
                (Some(st), Some(read_filters_state(&dir)), r)
            } else {
                (None, None, false)
            };

            core.emit(UiEvent::IpsetUpdated {
                result: res,
                process,
                filters,
                restarted,
            });
        });
    }

    pub fn spawn_check_app_update(self: &Arc<Self>, silent: bool) {
        let core = Arc::clone(self);
        self.rt.spawn(async move {
            let res = check_app_update().await;
            core.emit(UiEvent::AppUpdateChecked { silent, result: res });
        });
    }

    pub fn spawn_install_app_update(self: &Arc<Self>) {
        let core = Arc::clone(self);
        self.rt.spawn(async move {
            let updates_dir = app_local_data_dir().map(|d| d.join("updates"));
            let verified = match download_app_installer(updates_dir.as_deref()).await {
                Ok(v) => v,
                Err(e) => {
                    core.emit(UiEvent::AppUpdateInstallResult(Err(e)));
                    return;
                }
            };

            // Останавливаем winws2 и автоподбор перед запуском установщика
            core.autotest.cancel.store(true, Ordering::SeqCst);
            {
                let mut proc_guard = core.process.lock().unwrap();
                proc_guard.stop();
            }

            // Финальная проверка SHA-256 файла на диске непосредственно перед запуском
            match sha256_file_hex(&verified.path) {
                Ok(actual_sha) if actual_sha.eq_ignore_ascii_case(&verified.expected_sha256) => {}
                _ => {
                    let _ = std::fs::remove_file(&verified.path);
                    core.emit(UiEvent::AppUpdateInstallResult(Err(
                        "Обнаружена подмена установщика на диске перед запуском — установка отменена!"
                            .to_string(),
                    )));
                    return;
                }
            }

            if let Err(e) = std::process::Command::new(&verified.path).spawn() {
                core.emit(UiEvent::AppUpdateInstallResult(Err(format!(
                    "Не удалось запустить установщик обновления: {e}"
                ))));
                return;
            }

            core.emit(UiEvent::AppUpdateInstallResult(Ok(ActionResult {
                ok: true,
                message:
                    "Подпись Ed25519 проверена. Установщик запущен, приложение сейчас закроется..."
                        .to_string(),
            })));

            tokio::time::sleep(std::time::Duration::from_millis(450)).await;
            core.request_graceful_exit();
        });
    }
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
            dir_error = Some(format!("Сохранённая папка недоступна ({saved}): {err}"));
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
            return (Some(bundled.to_path_buf()), true, strategies, dir_error);
        }
    }

    if let Some(detected) = auto_detect_zapret_dir() {
        let detected_str = detected.to_string_lossy().to_string();
        let strategies = scan_strategies(&detected).unwrap_or_default();
        cfg.zapret_dir = Some(detected_str);
        ensure_selected_strategy(cfg, &strategies);
        let _ = save_config(config_path, cfg);
        return (Some(detected), false, strategies, dir_error);
    }

    (None, false, Vec::new(), dir_error)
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
