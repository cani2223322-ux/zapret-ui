use crate::admin;
use crate::autotest::{
    select_fast_top_strategies, spawn_autotest, AutotestController, AutotestFinished, AutotestMode,
    AutotestProgress,
};
use crate::backup::{export_backup, import_backup};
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
    add_user_list_entries_batch, add_user_list_entry, read_probeable_user_domains, read_user_list,
    save_user_list, AddListEntryOutcome, BatchAddListOutcome, UserListData,
};
use crate::probe::{self, CustomSiteCheck, ServicesProbeResult};
use crate::process::{start_process, ProcessExitCallback, ProcessManager, ProcessStatus};
use crate::strategy::{parse_strategy_bat, scan_strategies, StrategyItem};
use crate::tg_proxy::transport::{probe_tg_routes, TgRouteProbeReport};
use crate::tg_proxy::{
    build_tg_proxy_link, ensure_tg_proxy_firewall_rule, open_tg_proxy_link, TgProxyConfig,
    TgProxyManager, TgProxyStatus,
};
use crate::tools::{
    apply_diagnostic_fix, check_app_update, check_zapret_update, clear_discord_cache,
    download_app_installer, read_local_zapret_version, run_diagnostics, update_ipset_from_github,
    update_zapret_from_github, ActionResult, AppUpdateCheck, DiagnosticsReport, UpdateCheckResult,
};
use crate::tray::{TrayController, TrayVisualState};
use std::collections::{BTreeMap, HashSet};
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
    pub auto_recover_bypass: bool,
    pub tray_notifications: bool,
    pub autotest_include_user_sites: bool,
    pub autostart_with_windows: bool,
    pub autotest_results: BTreeMap<String, StrategyAutotestScore>,
    pub strategies: Vec<StrategyItem>,
    pub selected_strategy: Option<String>,
    pub process: ProcessStatus,
    pub dir_error: Option<String>,
    pub tg_proxy_config: TgProxyConfig,
    pub tg_proxy_status: TgProxyStatus,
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
    ServicesChecked {
        seq: u64,
        result: ServicesProbeResult,
    },
    AutotestProgress(AutotestProgress),
    AutotestCancelling,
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
    UserListBatchAdded {
        result: Result<BatchAddListOutcome, String>,
        process: Option<ProcessStatus>,
        restarted: bool,
    },
    CustomSiteChecked(Result<CustomSiteCheck, String>),
    DiagnosticsReady(Result<DiagnosticsReport, String>),
    DiagnosticFixApplied {
        result: Result<ActionResult, String>,
        rerun_diagnostics: bool,
    },
    AutoRecoveryNotice {
        message: String,
        status: ProcessStatus,
        selected_strategy: Option<String>,
        refresh_services: bool,
    },
    DiscordCacheCleared(Result<ActionResult, String>),
    ZapretUpdateChecked {
        silent: bool,
        result: Result<UpdateCheckResult, String>,
    },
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
    TgProxyChanged(TgProxyStatus),
    TgProxyConfigSaved(Result<(TgProxyConfig, TgProxyStatus), String>),
    TgRoutesProbed(TgRouteProbeReport),
    TgFirewallUpdated(Result<String, String>),
    BackupExported(Result<String, String>),
    BackupImported(Result<(String, InitialSnapshot), String>),
    Toast {
        message: String,
        is_error: bool,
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
    pub tg_proxy: Arc<TgProxyManager>,
    pub autotest: AutotestController,
    pub force_exit: AtomicBool,
    pub window_visible: Arc<AtomicBool>,
    pub window_minimized: Arc<AtomicBool>,
    pub is_admin: bool,
    process_op_lock: Arc<tokio::sync::Mutex<()>>,
    tg_proxy_op_lock: Arc<tokio::sync::Mutex<()>>,
    ui_tx: mpsc::Sender<UiEvent>,
    egui_ctx: OnceLock<egui::Context>,
    tray: OnceLock<TrayController>,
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
        if loaded.tg_proxy.ensure_secret() {
            let _ = save_config(&config_path, &loaded);
        }
        let bundled_dir = ensure_bundled_ready().ok();
        let _ = resolve_active_dir(&mut loaded, bundled_dir.as_deref(), &config_path);

        let (ui_tx, ui_rx) = mpsc::channel();

        let tg_proxy = Arc::new(TgProxyManager::default());
        tg_proxy.sync_stopped_config(
            loaded.tg_proxy.port,
            &loaded.tg_proxy.secret,
            loaded.tg_proxy.allow_lan,
        );

        let core = Arc::new(Self {
            rt,
            config_path,
            bundled_dir,
            config: Arc::new(Mutex::new(loaded)),
            process: Arc::new(Mutex::new(ProcessManager::default())),
            tg_proxy,
            autotest: AutotestController::default(),
            force_exit: AtomicBool::new(false),
            window_visible: Arc::new(AtomicBool::new(true)),
            window_minimized: Arc::new(AtomicBool::new(false)),
            is_admin: admin::is_elevated(),
            process_op_lock: Arc::new(tokio::sync::Mutex::new(())),
            tg_proxy_op_lock: Arc::new(tokio::sync::Mutex::new(())),
            ui_tx,
            egui_ctx: OnceLock::new(),
            tray: OnceLock::new(),
        });

        (core, ui_rx)
    }

    pub fn bind_egui_ctx(&self, ctx: egui::Context) {
        let _ = self.egui_ctx.set(ctx);
    }

    pub fn bind_tray(&self, tray: TrayController) {
        let _ = self.tray.set(tray);
    }

    pub fn emit(&self, ev: UiEvent) {
        let _ = self.ui_tx.send(ev);
        if let Some(ctx) = self.egui_ctx.get() {
            ctx.request_repaint();
        }
    }

    pub fn emit_toast(&self, message: impl Into<String>, is_error: bool) {
        self.emit(UiEvent::Toast {
            message: message.into(),
            is_error,
        });
    }

    pub fn notify_if_hidden(&self, title: &str, body: &str, is_error: bool) {
        let enabled = self.config.lock().unwrap().tray_notifications;
        if !enabled {
            return;
        }
        let hidden = !self.window_visible.load(Ordering::SeqCst)
            || self.window_minimized.load(Ordering::SeqCst);
        if hidden {
            if let Some(tray) = self.tray.get() {
                tray.notify(title.to_string(), body.to_string(), is_error);
            }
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
        self.tg_proxy.stop_sync();
        if let Ok(mut guard) = self.process.lock() {
            guard.stop();
        }
        if let Some(tray) = self.tray.get() {
            tray.shutdown();
        }
    }

    pub fn request_graceful_exit(&self) {
        self.shutdown_on_exit();
        self.emit(UiEvent::RequestExit);
        if let Some(ctx) = self.egui_ctx.get() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            ctx.request_repaint();
        }
        crate::single_instance::close_own_window_by_title("Zapret UI");
    }

    pub fn make_exit_callback(self: &Arc<Self>) -> ProcessExitCallback {
        let weak = Arc::downgrade(self);
        Arc::new(move |status: ProcessStatus| {
            if let Some(core) = weak.upgrade() {
                if !core.autotest.running.load(Ordering::SeqCst) {
                    if status.state == "error" {
                        let detail = status
                            .error
                            .as_deref()
                            .unwrap_or("Процесс обхода неожиданно завершился");
                        core.notify_if_hidden("Zapret UI — сбой обхода", detail, true);
                    }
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
        let auto_recover_bypass = cfg.auto_recover_bypass;
        let tray_notifications = cfg.tray_notifications;
        let autotest_include_user_sites = cfg.autotest_include_user_sites;
        let autotest_results = cfg.last_autotest_results.clone();
        let mut tg_proxy_config = cfg.tg_proxy.clone();
        if tg_proxy_config.ensure_secret() {
            cfg.tg_proxy = tg_proxy_config.clone();
            let _ = save_config(&self.config_path, &cfg);
        }
        drop(cfg);

        let local_version = resolved_dir
            .as_deref()
            .map(read_local_zapret_version)
            .unwrap_or_else(|| BUNDLED_VERSION.to_string());
        let process = self.process.lock().unwrap().status();
        self.tg_proxy.sync_stopped_config(
            tg_proxy_config.port,
            &tg_proxy_config.secret,
            tg_proxy_config.allow_lan,
        );
        let mut tg_proxy_status = self.tg_proxy.status();
        if tg_proxy_status.link.is_empty() {
            tg_proxy_status.port = tg_proxy_config.port;
            tg_proxy_status.link = build_tg_proxy_link(tg_proxy_config.port, &tg_proxy_config.secret);
        }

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
            auto_recover_bypass,
            tray_notifications,
            autotest_include_user_sites,
            autostart_with_windows: crate::autostart::is_autostart_enabled(),
            autotest_results,
            strategies,
            selected_strategy,
            process,
            dir_error,
            tg_proxy_config,
            tg_proxy_status,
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
        let Some(tray) = self.tray.get() else {
            return;
        };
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
        let tg_running = self.tg_proxy.is_running();
        tray.refresh(
            visual_state,
            strategies,
            selected_strategy,
            autotest_results,
            tg_running,
        );
    }

    pub fn tg_proxy_status_snapshot(&self) -> TgProxyStatus {
        let mut st = self.tg_proxy.status();
        if st.link.is_empty() {
            let cfg = self.config.lock().unwrap().tg_proxy.clone();
            st.port = cfg.port;
            st.link = build_tg_proxy_link(cfg.port, &cfg.secret);
        }
        st
    }

    pub fn tg_proxy_logs_snapshot(&self) -> String {
        self.tg_proxy.recent_logs()
    }

    pub fn clear_tg_proxy_logs(&self) {
        self.tg_proxy.clear_logs();
    }

    pub fn open_tg_proxy_in_telegram(&self) -> Result<(), String> {
        let cfg = self.config.lock().unwrap().tg_proxy.clone();
        let link = build_tg_proxy_link(cfg.port, &cfg.secret);
        open_tg_proxy_link(&link)
    }

    pub fn spawn_toggle_tg_proxy(self: &Arc<Self>, enable: bool) {
        let core = Arc::clone(self);
        self.rt.spawn(async move {
            let _op = core.tg_proxy_op_lock.lock().await;
            let status = if enable {
                let cfg = core.config.lock().unwrap().tg_proxy.clone();
                core.tg_proxy.start_async(cfg).await
            } else {
                core.tg_proxy.stop_async().await
            };
            core.sync_tray();
            core.emit(UiEvent::TgProxyChanged(status));
        });
    }

    pub fn spawn_toggle_tg_proxy_from_tray(self: &Arc<Self>) {
        let core = Arc::clone(self);
        self.rt.spawn(async move {
            let _op = core.tg_proxy_op_lock.lock().await;
            let enable = !core.tg_proxy.is_running();
            let status = if enable {
                let cfg = core.config.lock().unwrap().tg_proxy.clone();
                core.tg_proxy.start_async(cfg).await
            } else {
                core.tg_proxy.stop_async().await
            };
            core.sync_tray();
            core.emit(UiEvent::TgProxyChanged(status));
        });
    }

    pub fn spawn_restart_tg_proxy(self: &Arc<Self>) {
        self.spawn_toggle_tg_proxy(true);
    }

    pub fn spawn_save_tg_proxy_config(self: &Arc<Self>, mut next_cfg: TgProxyConfig) {
        let core = Arc::clone(self);
        self.rt.spawn(async move {
            let _op = core.tg_proxy_op_lock.lock().await;
            next_cfg.ensure_secret();
            if let Err(err) = next_cfg.validate() {
                core.emit(UiEvent::TgProxyConfigSaved(Err(err)));
                return;
            }
            {
                let mut cfg = core.config.lock().unwrap();
                cfg.tg_proxy = next_cfg.clone();
                if let Err(err) = save_config(&core.config_path, &cfg) {
                    core.emit(UiEvent::TgProxyConfigSaved(Err(err)));
                    return;
                }
            }
            let status = if core.tg_proxy.is_running() {
                core.tg_proxy.start_async(next_cfg.clone()).await
            } else {
                core.tg_proxy.sync_stopped_config(
                    next_cfg.port,
                    &next_cfg.secret,
                    next_cfg.allow_lan,
                );
                core.tg_proxy.status()
            };
            core.sync_tray();
            core.emit(UiEvent::TgProxyConfigSaved(Ok((next_cfg, status))));
        });
    }

    pub fn reset_tg_proxy_stats(&self) -> TgProxyStatus {
        self.tg_proxy.reset_stats()
    }

    pub fn spawn_probe_tg_routes(self: &Arc<Self>, override_cfg: Option<TgProxyConfig>) {
        let core = Arc::clone(self);
        self.rt.spawn(async move {
            let cfg = override_cfg
                .unwrap_or_else(|| core.config.lock().unwrap().tg_proxy.clone());
            let report = probe_tg_routes(cfg).await;
            core.emit(UiEvent::TgRoutesProbed(report));
        });
    }

    pub fn spawn_open_tg_firewall(self: &Arc<Self>, port: u16) {
        let core = Arc::clone(self);
        let is_admin = self.is_admin;
        self.rt.spawn(async move {
            let res =
                tokio::task::spawn_blocking(move || ensure_tg_proxy_firewall_rule(port, is_admin))
                    .await
                    .map_err(|e| format!("Ошибка настройки Windows Firewall: {e}"))
                    .and_then(|r| r);
            core.emit(UiEvent::TgFirewallUpdated(res));
        });
    }

    pub fn spawn_export_backup(self: &Arc<Self>) {
        let core = Arc::clone(self);
        self.rt.spawn(async move {
            let dest = tokio::task::spawn_blocking(|| {
                rfd::FileDialog::new()
                    .set_title("Экспорт резервной копии Zapret UI")
                    .set_file_name("zapret-ui-backup.json")
                    .add_filter("JSON backup", &["json"])
                    .save_file()
            })
            .await
            .ok()
            .flatten();
            let Some(path) = dest else {
                core.emit(UiEvent::BackupExported(Err(String::new())));
                return;
            };
            let cfg = core.config.lock().unwrap().clone();
            let dir = core.current_effective_dir();
            let res = tokio::task::spawn_blocking(move || {
                export_backup(&cfg, dir.as_deref(), &path)
            })
            .await
            .map_err(|e| format!("Ошибка экспорта настроек: {e}"))
            .and_then(|r| r);
            core.emit(UiEvent::BackupExported(res));
        });
    }

    pub fn spawn_import_backup(self: &Arc<Self>) {
        let core = Arc::clone(self);
        self.rt.spawn(async move {
            if core.autotest.running.load(Ordering::SeqCst) {
                core.emit(UiEvent::BackupImported(Err(
                    "Дождитесь завершения автоподбора стратегий.".to_string(),
                )));
                return;
            }
            let picked = tokio::task::spawn_blocking(|| {
                rfd::FileDialog::new()
                    .set_title("Импорт резервной копии Zapret UI")
                    .add_filter("JSON backup", &["json"])
                    .pick_file()
            })
            .await
            .ok()
            .flatten();
            let Some(path) = picked else {
                core.emit(UiEvent::BackupImported(Err(String::new())));
                return;
            };

            let _proc_op = core.process_op_lock.lock().await;
            if core.autotest.running.load(Ordering::SeqCst) {
                core.emit(UiEvent::BackupImported(Err(
                    "Дождитесь завершения автоподбора стратегий.".to_string(),
                )));
                return;
            }

            let cfg_path = core.config_path.clone();
            let bundled = core.bundled_dir.clone();
            let fallback_dir = core.current_effective_dir();
            let import_res = tokio::task::spawn_blocking(move || {
                import_backup(
                    &path,
                    &cfg_path,
                    bundled.as_deref(),
                    fallback_dir.as_deref(),
                )
            })
            .await
            .map_err(|e| format!("Ошибка импорта настроек: {e}"))
            .and_then(|r| r);

            match import_res {
                Ok((mut new_cfg, lists_count)) => {
                    let _ = resolve_active_dir(
                        &mut new_cfg,
                        core.bundled_dir.as_deref(),
                        &core.config_path,
                    );
                    {
                        let mut cfg = core.config.lock().unwrap();
                        *cfg = new_cfg.clone();
                    }
                    let (_, restarted_bypass) = core.restart_if_running().await;
                    let mut tg_error: Option<String> = None;
                    {
                        let _op = core.tg_proxy_op_lock.lock().await;
                        if core.tg_proxy.is_running() {
                            let st = core.tg_proxy.start_async(new_cfg.tg_proxy.clone()).await;
                            tg_error = st.error;
                        } else {
                            core.tg_proxy.sync_stopped_config(
                                new_cfg.tg_proxy.port,
                                &new_cfg.tg_proxy.secret,
                                new_cfg.tg_proxy.allow_lan,
                            );
                        }
                    }
                    core.sync_tray();
                    let snap = core.initial_snapshot();
                    let msg = if restarted_bypass {
                        format!("Настройки восстановлены (списков: {lists_count}, обход перезапущен)")
                    } else {
                        format!("Настройки восстановлены (списков: {lists_count})")
                    };
                    core.emit(UiEvent::BackupImported(Ok((msg, snap))));
                    if let Some(err) = tg_error {
                        core.emit_toast(err, true);
                    }
                }
                Err(err) => core.emit(UiEvent::BackupImported(Err(err))),
            }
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
                started_at: None,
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

    pub fn set_auto_recover_bypass(&self, enabled: bool) -> Result<bool, String> {
        let mut cfg = self.config.lock().unwrap();
        cfg.auto_recover_bypass = enabled;
        save_config(&self.config_path, &cfg)?;
        Ok(enabled)
    }

    pub fn set_tray_notifications(&self, enabled: bool) -> Result<bool, String> {
        let mut cfg = self.config.lock().unwrap();
        cfg.tray_notifications = enabled;
        save_config(&self.config_path, &cfg)?;
        Ok(enabled)
    }

    pub fn set_autotest_include_user_sites(&self, enabled: bool) -> Result<bool, String> {
        let mut cfg = self.config.lock().unwrap();
        cfg.autotest_include_user_sites = enabled;
        save_config(&self.config_path, &cfg)?;
        Ok(enabled)
    }

    pub fn engine_logs_snapshot(&self) -> String {
        self.process
            .lock()
            .map(|g| g.recent_logs())
            .unwrap_or_default()
    }

    pub fn clear_engine_logs(&self) {
        if let Ok(mut g) = self.process.lock() {
            g.clear_logs();
        }
    }

    pub fn start_auto_recovery_watchdog(self: &Arc<Self>) {
        let core = Arc::clone(self);
        self.rt.spawn(async move {
            use std::time::{Duration, Instant, SystemTime};

            let mut last_wall = SystemTime::now();
            let mut consecutive_failures = 0u8;
            let mut restarted_same_once = false;
            let mut was_running_last_tick = false;
            let mut last_observed_strategy: Option<String> = None;
            let mut tried_fallbacks: HashSet<String> = HashSet::new();
            let mut last_recovery_at: Option<Instant> = None;

            loop {
                tokio::time::sleep(Duration::from_secs(30)).await;
                if core.force_exit.load(Ordering::SeqCst) {
                    break;
                }

                let now_wall = SystemTime::now();
                let wall_elapsed = now_wall.duration_since(last_wall).unwrap_or_default();
                last_wall = now_wall;
                let woke_from_sleep = wall_elapsed > Duration::from_secs(90);

                let (enabled, proc_state, testing, current_strat_now) = {
                    let cfg = core.config.lock().unwrap();
                    let st = core.process.lock().unwrap().status().state;
                    let auto_testing = core.autotest.running.load(Ordering::SeqCst);
                    (
                        cfg.auto_recover_bypass,
                        st,
                        auto_testing,
                        cfg.last_strategy.clone(),
                    )
                };

                if current_strat_now != last_observed_strategy {
                    last_observed_strategy = current_strat_now;
                    consecutive_failures = 0;
                    restarted_same_once = false;
                    tried_fallbacks.clear();
                    last_recovery_at = None;
                }

                if !enabled || testing || !core.is_admin {
                    was_running_last_tick = false;
                    consecutive_failures = 0;
                    restarted_same_once = false;
                    tried_fallbacks.clear();
                    continue;
                }

                let crashed_after_running = proc_state == "error" && was_running_last_tick;
                if proc_state == "running" {
                    was_running_last_tick = true;
                } else if crashed_after_running {
                    was_running_last_tick = false;
                } else {
                    was_running_last_tick = false;
                    consecutive_failures = 0;
                    restarted_same_once = false;
                    tried_fallbacks.clear();
                    continue;
                }

                if let Some(prev) = last_recovery_at {
                    if prev.elapsed() < Duration::from_secs(90) {
                        continue;
                    }
                }

                if woke_from_sleep {
                    tokio::time::sleep(Duration::from_secs(4)).await;
                }

                if !crashed_after_running {
                    let (discord, youtube) = probe::check_basic_services().await;
                    if discord.status == "online" || youtube.status == "online" {
                        consecutive_failures = 0;
                        restarted_same_once = false;
                        tried_fallbacks.clear();
                        continue;
                    }

                    consecutive_failures = consecutive_failures.saturating_add(1);
                    if !woke_from_sleep && consecutive_failures < 2 {
                        continue;
                    }
                }

                if !probe::check_internet_alive().await {
                    consecutive_failures = 1;
                    continue;
                }

                if core.autotest.running.load(Ordering::SeqCst)
                    || core.force_exit.load(Ordering::SeqCst)
                {
                    continue;
                }

                let _op = core.process_op_lock.lock().await;
                if core.force_exit.load(Ordering::SeqCst)
                    || core.autotest.running.load(Ordering::SeqCst)
                {
                    continue;
                }
                let (still_enabled, proc_state_now, current_strat_opt, saved_results) = {
                    let cfg = core.config.lock().unwrap();
                    let st = core.process.lock().unwrap().status().state;
                    (
                        cfg.auto_recover_bypass,
                        st,
                        cfg.last_strategy.clone(),
                        cfg.last_autotest_results.clone(),
                    )
                };
                if !still_enabled
                    || (proc_state_now != "running" && !(crashed_after_running && proc_state_now == "error"))
                {
                    continue;
                }

                let Some(dir) = core.current_effective_dir() else {
                    continue;
                };
                let Some(current_strat) = current_strat_opt else {
                    continue;
                };

                let strategies = scan_strategies(&dir).unwrap_or_default();
                let available_files: Vec<String> =
                    strategies.iter().map(|s| s.file_name.clone()).collect();

                let (target, switched) = if crashed_after_running || !restarted_same_once {
                    restarted_same_once = true;
                    (current_strat.clone(), false)
                } else {
                    tried_fallbacks.insert(current_strat.clone());
                    if let Some(fallback) = select_fallback_strategy(
                        &current_strat,
                        &saved_results,
                        &available_files,
                        &tried_fallbacks,
                    ) {
                        {
                            let mut cfg = core.config.lock().unwrap();
                            cfg.last_strategy = Some(fallback.clone());
                            let _ = save_config(&core.config_path, &cfg);
                        }
                        last_observed_strategy = Some(fallback.clone());
                        restarted_same_once = false;
                        (fallback, true)
                    } else {
                        // Все альтернативы исчерпаны — не пинг-понгить между ними.
                        tried_fallbacks.clear();
                        (current_strat.clone(), false)
                    }
                };

                let status = core.start_selected_strategy(&dir, target.clone()).await;
                last_recovery_at = Some(Instant::now());
                consecutive_failures = 0;
                was_running_last_tick = status.state == "running";

                let display_name = strategies
                    .iter()
                    .find(|s| s.file_name == target)
                    .map(|s| s.display_name.clone())
                    .unwrap_or_else(|| target.clone());

                let message = if status.state == "error" {
                    "Автовосстановление не удалось — проверьте стратегию".to_string()
                } else if switched {
                    format!("Автовосстановление: переключено на {display_name}")
                } else if crashed_after_running {
                    "Обход перезапущен после сбоя процесса".to_string()
                } else if woke_from_sleep {
                    "Обход перезапущен после выхода из сна".to_string()
                } else {
                    "Обход автоматически перезапущен после обрыва связи".to_string()
                };

                let is_err = status.state == "error";
                let refresh_services = status.state == "running";
                core.notify_if_hidden("Zapret UI — автовосстановление", &message, is_err);
                core.emit(UiEvent::AutoRecoveryNotice {
                    message,
                    status,
                    selected_strategy: Some(target),
                    refresh_services,
                });
            }
        });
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
            if core.autotest.running.load(Ordering::SeqCst) {
                return;
            }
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
            if self.cancel_autotest() {
                self.emit(UiEvent::AutotestCancelling);
            }
            return;
        }
        let core = Arc::clone(self);
        if let Err(err) = core.start_autotest(AutotestMode::Full) {
            core.notify_if_hidden("Zapret UI — автоподбор", &err, true);
            core.emit_toast(err, true);
        }
    }

    pub fn spawn_check_services(self: &Arc<Self>, seq: u64) {
        let core = Arc::clone(self);
        self.rt.spawn(async move {
            let result = probe::check_services().await;
            core.emit(UiEvent::ServicesChecked { seq, result });
        });
    }

    pub fn spawn_toggle_zapret(self: &Arc<Self>, enable: bool, show_window_on_error: bool) {
        let core = Arc::clone(self);
        self.rt.spawn(async move {
            if core.autotest.running.load(Ordering::SeqCst) {
                let st = core.process.lock().unwrap().status();
                core.emit(UiEvent::ProcessChanged {
                    status: st,
                    refresh_services: false,
                });
                return;
            }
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
                        started_at: None,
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
                        started_at: None,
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
            if core.autotest.running.load(Ordering::SeqCst) {
                core.emit(UiEvent::DirPickerCancelled);
                return;
            }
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
            if core.autotest.running.load(Ordering::SeqCst) {
                core.emit(UiEvent::DirPickerCancelled);
                return;
            }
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

    pub fn start_autotest(self: &Arc<Self>, mode: AutotestMode) -> Result<(usize, String), String> {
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
        let all_strategies = scan_strategies(&zapret_dir)?;
        if all_strategies.is_empty() {
            return Err("Не найдено ни одной стратегии для проверки.".to_string());
        }

        let (include_user_sites, saved_results, current_strat) = {
            let cfg = self.config.lock().unwrap();
            (
                cfg.autotest_include_user_sites,
                cfg.last_autotest_results.clone(),
                cfg.last_strategy.clone(),
            )
        };
        let (strategies, merge_results) = match mode {
            AutotestMode::Full => (all_strategies, false),
            AutotestMode::FastTop5 => (
                select_fast_top_strategies(
                    &all_strategies,
                    &saved_results,
                    current_strat.as_deref(),
                    5,
                ),
                true,
            ),
        };
        let extra_domains = if include_user_sites {
            read_probeable_user_domains(&zapret_dir, 4)
        } else {
            Vec::new()
        };

        let op_guard = self
            .process_op_lock
            .clone()
            .try_lock_owned()
            .map_err(|_| "Дождитесь завершения текущей операции с обходом.".to_string())?;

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
        let first_name = strategies
            .first()
            .map(|s| s.display_name.clone())
            .unwrap_or_default();
        // Сразу переключаем иконку трея в голубое состояние Testing.
        self.sync_tray();

        let core_prog = Arc::clone(self);
        let on_progress = Arc::new(move |p: AutotestProgress| {
            core_prog.emit(UiEvent::AutotestProgress(p));
        });

        let core_fin = Arc::clone(self);
        let on_finished = Arc::new(move |fin: AutotestFinished| {
            // Всегда синхронизируем системный трей после завершения автоподбора!
            if !fin.cancelled {
                core_fin.notify_if_hidden("Zapret UI — автоподбор завершён", &fin.message, !fin.applied);
            }
            core_fin.sync_tray();
            core_fin.emit(UiEvent::AutotestFinished(fin));
        });

        let exit_cb = self.make_exit_callback();

        spawn_autotest(
            self.rt.handle().clone(),
            zapret_dir,
            strategies,
            extra_domains,
            merge_results,
            self.config_path.clone(),
            Arc::clone(&self.config),
            Arc::clone(&self.process),
            Arc::clone(&self.autotest.running),
            Arc::clone(&self.autotest.cancel),
            on_progress,
            on_finished,
            Some(exit_cb),
            op_guard,
        );

        Ok((total, first_name))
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
            if core.autotest.running.load(Ordering::SeqCst) {
                core.emit(UiEvent::FilterUpdated(Err(
                    "Дождитесь завершения автоподбора стратегий.".to_string(),
                )));
                return;
            }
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
            if core.autotest.running.load(Ordering::SeqCst) {
                core.emit(UiEvent::FilterUpdated(Err(
                    "Дождитесь завершения автоподбора стратегий.".to_string(),
                )));
                return;
            }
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
            if core.autotest.running.load(Ordering::SeqCst) {
                core.emit(UiEvent::FilterUpdated(Err(
                    "Дождитесь завершения автоподбора стратегий.".to_string(),
                )));
                return;
            }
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
            if core.autotest.running.load(Ordering::SeqCst) {
                core.emit(UiEvent::FilterUpdated(Err(
                    "Дождитесь завершения автоподбора стратегий.".to_string(),
                )));
                return;
            }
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
            if core.autotest.running.load(Ordering::SeqCst) {
                core.emit(UiEvent::UserListSaved {
                    result: Err("Дождитесь завершения автоподбора стратегий.".to_string()),
                    process: None,
                    restarted: false,
                });
                return;
            }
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
            if core.autotest.running.load(Ordering::SeqCst) {
                core.emit(UiEvent::UserListEntryAdded {
                    result: Err("Дождитесь завершения автоподбора стратегий.".to_string()),
                    process: None,
                    restarted: false,
                });
                return;
            }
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

    pub fn spawn_add_user_list_preset(
        self: &Arc<Self>,
        kind: String,
        preset_label: String,
        domains: Vec<String>,
    ) {
        let core = Arc::clone(self);
        self.rt.spawn(async move {
            if core.autotest.running.load(Ordering::SeqCst) {
                core.emit(UiEvent::UserListBatchAdded {
                    result: Err("Дождитесь завершения автоподбора стратегий.".to_string()),
                    process: None,
                    restarted: false,
                });
                return;
            }
            let _op = core.process_op_lock.lock().await;
            if core.autotest.running.load(Ordering::SeqCst) {
                core.emit(UiEvent::UserListBatchAdded {
                    result: Err("Дождитесь завершения автоподбора стратегий.".to_string()),
                    process: None,
                    restarted: false,
                });
                return;
            }
            let res = core
                .current_effective_dir()
                .ok_or_else(|| "Папка zapret не найдена.".to_string())
                .and_then(|dir| {
                    let refs: Vec<&str> = domains.iter().map(String::as_str).collect();
                    add_user_list_entries_batch(&dir, &kind, &preset_label, &refs)
                });
            let (process, restarted) = match &res {
                Ok(out) if out.added_count > 0 => {
                    let (st, r) = core.restart_if_running().await;
                    (Some(st), r)
                }
                _ => (None, false),
            };
            core.emit(UiEvent::UserListBatchAdded {
                result: res,
                process,
                restarted,
            });
        });
    }

    pub fn spawn_check_custom_site(self: &Arc<Self>, raw_input: String) {
        let core = Arc::clone(self);
        self.rt.spawn(async move {
            let res = probe::check_custom_site(&raw_input).await;
            core.emit(UiEvent::CustomSiteChecked(res));
        });
    }

    pub fn spawn_apply_diagnostic_fix(self: &Arc<Self>, action: String) {
        let core = Arc::clone(self);
        let is_admin = self.is_admin;
        let is_reset_wd = action.trim() == "reset_windivert";
        let rerun_diagnostics = !matches!(
            action.trim(),
            "open_proxy_settings" | "open_network_settings"
        );
        self.rt.spawn(async move {
            let _op_guard = if is_reset_wd {
                let guard = core.process_op_lock.lock().await;
                let was_running = core.process.lock().unwrap().status().state == "running";
                if was_running {
                    let proc_arc = Arc::clone(&core.process);
                    let st = tokio::task::spawn_blocking(move || proc_arc.lock().unwrap().stop())
                        .await
                        .unwrap_or_default();
                    core.sync_tray();
                    core.emit(UiEvent::ProcessChanged {
                        status: st,
                        refresh_services: false,
                    });
                }
                Some(guard)
            } else {
                None
            };

            let res = tokio::task::spawn_blocking(move || apply_diagnostic_fix(&action, is_admin))
                .await
                .map_err(|e| format!("Ошибка выполнения исправления: {e}"))
                .and_then(|r| r);
            drop(_op_guard);
            core.emit(UiEvent::DiagnosticFixApplied {
                result: res,
                rerun_diagnostics,
            });
        });
    }

    pub fn spawn_run_diagnostics(self: &Arc<Self>) {
        let core = Arc::clone(self);
        self.rt.spawn(async move {
            let dir = core.current_effective_dir();
            let is_admin = core.is_admin;
            let own_running = core.process.lock().unwrap().status().state == "running";
            let is_bundled = dir
                .as_deref()
                .map(|d| core.is_using_bundled_mode(d))
                .unwrap_or(false);
            let store_path = hash_store_path_from_config(&core.config_path);
            let (local_res, dns_item, voice_item) = tokio::join!(
                tokio::task::spawn_blocking(move || {
                    run_diagnostics(
                        dir.as_deref(),
                        is_admin,
                        is_bundled,
                        Some(&store_path),
                        own_running,
                    )
                }),
                probe::check_dns_spoofing(),
                probe::check_discord_voice_diagnostic(),
            );
            let res = local_res
                .map_err(|e| format!("Ошибка запуска диагностики: {e}"))
                .map(|mut rep| {
                    crate::tools::append_diagnostic_items(&mut rep, vec![dns_item, voice_item]);
                    rep
                });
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

    pub fn spawn_check_zapret_update(self: &Arc<Self>, silent: bool) {
        let core = Arc::clone(self);
        self.rt.spawn(async move {
            let res = match core.current_effective_dir() {
                None => Err("Папка zapret не найдена.".to_string()),
                Some(dir) => check_zapret_update(&dir).await,
            };
            if silent {
                if let Ok(ref upd) = res {
                    if upd.update_available {
                        core.notify_if_hidden(
                            "Zapret UI — обновление стратегий",
                            &format!("Доступен пакет Flowseal v{}", upd.latest_version),
                            false,
                        );
                    }
                }
            }
            core.emit(UiEvent::ZapretUpdateChecked {
                silent,
                result: res,
            });
        });
    }

    pub fn spawn_update_zapret(self: &Arc<Self>) {
        let core = Arc::clone(self);
        self.rt.spawn(async move {
            if core.autotest.running.load(Ordering::SeqCst) {
                core.emit(UiEvent::ZapretUpdated {
                    result: Err("Дождитесь завершения автоподбора стратегий.".to_string()),
                    snapshot: None,
                    filters: None,
                });
                return;
            }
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
            if core.autotest.running.load(Ordering::SeqCst) {
                core.emit(UiEvent::IpsetUpdated {
                    result: Err("Дождитесь завершения автоподбора стратегий.".to_string()),
                    process: None,
                    filters: None,
                    restarted: false,
                });
                return;
            }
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
            if silent {
                if let Ok(ref upd) = res {
                    if upd.update_available {
                        core.notify_if_hidden(
                            "Zapret UI — обновление приложения",
                            &format!("Доступна новая версия v{}", upd.latest_version),
                            false,
                        );
                    }
                }
            }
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

pub(crate) fn select_fallback_strategy(
    current: &str,
    results: &BTreeMap<String, StrategyAutotestScore>,
    available_files: &[String],
    excluded: &HashSet<String>,
) -> Option<String> {
    results
        .iter()
        .filter(|(name, score)| {
            score.tier >= 2
                && name.as_str() != current
                && !excluded.contains(name.as_str())
                && available_files.iter().any(|f| f == *name)
        })
        .max_by(|(a_name, a_score), (b_name, b_score)| {
            a_score
                .tier
                .cmp(&b_score.tier)
                .then_with(|| b_score.latency_ms.cmp(&a_score.latency_ms))
                .then_with(|| b_name.cmp(a_name))
        })
        .map(|(name, _)| name.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_best_fallback_strategy_skipping_current_and_missing() {
        let mut results = BTreeMap::new();
        results.insert(
            "current.bat".to_string(),
            StrategyAutotestScore {
                tier: 3,
                latency_ms: 40,
            },
        );
        results.insert(
            "missing.bat".to_string(),
            StrategyAutotestScore {
                tier: 3,
                latency_ms: 30,
            },
        );
        results.insert(
            "partial.bat".to_string(),
            StrategyAutotestScore {
                tier: 1,
                latency_ms: 20,
            },
        );
        results.insert(
            "slow_t3.bat".to_string(),
            StrategyAutotestScore {
                tier: 3,
                latency_ms: 150,
            },
        );
        results.insert(
            "fast_t3.bat".to_string(),
            StrategyAutotestScore {
                tier: 3,
                latency_ms: 85,
            },
        );
        results.insert(
            "fast_t2.bat".to_string(),
            StrategyAutotestScore {
                tier: 2,
                latency_ms: 50,
            },
        );

        let available = vec![
            "current.bat".to_string(),
            "partial.bat".to_string(),
            "slow_t3.bat".to_string(),
            "fast_t3.bat".to_string(),
            "fast_t2.bat".to_string(),
        ];

        let mut excluded = HashSet::new();
        assert_eq!(
            select_fallback_strategy("current.bat", &results, &available, &excluded).as_deref(),
            Some("fast_t3.bat")
        );
        excluded.insert("fast_t3.bat".to_string());
        assert_eq!(
            select_fallback_strategy("current.bat", &results, &available, &excluded).as_deref(),
            Some("slow_t3.bat")
        );
        assert_eq!(
            select_fallback_strategy(
                "current.bat",
                &results,
                &["partial.bat".to_string()],
                &excluded
            ),
            None
        );
    }
}
