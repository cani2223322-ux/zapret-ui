pub mod home;
pub mod tabs;
pub mod telegram;
pub mod theme;

use crate::autotest::AutotestMode;
use crate::backend::{AppCore, InitialSnapshot, UiEvent};
use crate::config::StrategyAutotestScore;
use crate::filters::FiltersState;
use crate::lists::format_entries_count;
use crate::probe::CustomSiteCheck;
use crate::process::ProcessStatus;
use crate::single_instance::SingleInstanceGuard;
use crate::strategy::StrategyItem;
use crate::tg_proxy::{
    transport::{parse_domain_list_strict, TgRouteProbeReport},
    TgProxyConfig, TgProxyStatus,
};
use crate::tools::{AppUpdateCheck, DiagnosticItem};
use crate::ui::theme::{
    install_fonts_and_style, nav_tab_button, paint_ambient_backdrop, paint_power_icon, pill_badge,
    titlebar_icon_button, TabIcon, TitleBtnIcon, ACCENT_ACTIVE_BRIGHT, ACCENT_ERROR, ACCENT_IDLE,
    ACCENT_MINT, ACCENT_ROSE, ACCENT_SKY, ACCENT_TESTING, ACCENT_WARN, BG_TABS, BG_TITLEBAR,
    CARD_BORDER, TEXT_PRIMARY, TEXT_SECONDARY,
};
use egui::{Color32, CornerRadius, Frame, Margin, RichText, Sense, Stroke, StrokeKind, Vec2};
use std::collections::BTreeMap;
use std::sync::atomic::Ordering;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTab {
    Home,
    Telegram,
    Filters,
    Lists,
    Tools,
}

#[derive(Debug, Clone)]
pub struct ServiceUiState {
    pub status: String, // "checking" | "online" | "offline"
    pub label: String,
    pub latency_ms: Option<u64>,
}

impl ServiceUiState {
    pub fn checking() -> Self {
        Self {
            status: "checking".to_string(),
            label: "Проверка...".to_string(),
            latency_ms: None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct AutotestUiState {
    pub active: bool,
    pub cancelling: bool,
    pub current_index: usize,
    pub total: usize,
    pub current_name: String,
    pub passed_count: usize,
    pub best_name: Option<String>,
    pub best_latency_ms: Option<u64>,
    pub last_message: Option<String>,
}

struct ToastState {
    message: String,
    is_error: bool,
    expires_at: Instant,
}

pub struct ZapretApp {
    pub core: Arc<AppCore>,
    ui_rx: mpsc::Receiver<UiEvent>,
    _instance_guard: SingleInstanceGuard,

    pub active_tab: ActiveTab,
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
    pub autostart_busy: bool,
    pub autotest_results: BTreeMap<String, StrategyAutotestScore>,
    pub strategies: Vec<StrategyItem>,
    pub selected_strategy: Option<String>,
    pub process: ProcessStatus,
    pub dir_error: Option<String>,

    pub busy: bool,
    pub picking_dir: bool,
    pub checking_services: bool,
    services_check_seq: u64,
    pub discord_state: ServiceUiState,
    pub discord_voice_state: ServiceUiState,
    pub discord_voice_detail: Option<String>,
    pub youtube_state: ServiceUiState,
    pub autotest: AutotestUiState,
    pub strategy_popup_was_open: bool,

    // Вкладка Фильтры
    pub filters: Option<FiltersState>,
    pub filter_busy: bool,

    // Вкладка Списки
    pub current_list_kind: String,
    pub list_file_name: String,
    pub list_editor_text: String,
    pub list_saved_text: String,
    pub list_loaded_once: bool,
    pub list_busy: bool,
    pub quick_add_input: String,
    pub checking_custom_site: bool,
    pub custom_site_result: Option<CustomSiteCheck>,
    pub pending_list_switch: Option<String>,
    pending_list_after_save: Option<String>,

    // Вкладка Сервис
    pub app_update_info: Option<AppUpdateCheck>,
    pub app_update_status: Option<String>,
    pub checking_app_update: bool,
    pub installing_app_update: bool,

    pub zapret_update_available: bool,
    pub zapret_update_status: Option<String>,
    pub checking_zapret_update: bool,
    pub updating_zapret: bool,
    pub updating_ipset: bool,

    pub diag_items: Vec<DiagnosticItem>,
    pub last_diag_report: String,
    pub running_diag: bool,
    pub fixing_diag_id: Option<String>,

    pub engine_log_expanded: bool,
    pub engine_log_text: String,
    pub engine_log_last_refresh: Instant,

    pub confirm_clear_discord_until: Option<f64>,
    pub clearing_discord: bool,
    pub backup_busy: bool,

    // Вкладка Telegram
    pub tg_proxy_config: TgProxyConfig,
    pub tg_proxy_status: TgProxyStatus,
    pub tg_proxy_busy: bool,
    pub tg_auto_start: bool,
    pub tg_allow_lan: bool,
    pub tg_port_input: String,
    pub tg_secret_input: String,
    pub tg_dc_mode: String,
    pub tg_cf_proxy: bool,
    pub tg_h2_media: bool,
    pub tg_worker_input: String,
    pub tg_user_domains_input: String,
    pub tg_log_expanded: bool,
    pub tg_log_text: String,
    pub tg_status_last_refresh: Instant,
    pub tg_show_qr_modal: bool,
    pub tg_show_worker_modal: bool,
    pub tg_cached_lan_ip: Option<String>,
    pub tg_qr_cache: Option<(String, usize, Vec<bool>)>,
    pub tg_firewall_busy: bool,
    pub tg_probing_routes: bool,
    pub tg_route_report: Option<TgRouteProbeReport>,

    // Модалка и toast
    pub show_about: bool,
    toast: Option<ToastState>,

    // Автопроверка обновлений при старте (один раз через 2 секунды)
    started_at: Instant,
    startup_update_checked: bool,
}

impl ZapretApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        core: Arc<AppCore>,
        snap: InitialSnapshot,
        ui_rx: mpsc::Receiver<UiEvent>,
        instance_guard: SingleInstanceGuard,
    ) -> Self {
        install_fonts_and_style(&cc.egui_ctx);
        core.bind_egui_ctx(cc.egui_ctx.clone());

        let mut app = Self {
            core,
            ui_rx,
            _instance_guard: instance_guard,
            active_tab: ActiveTab::Home,
            app_version: snap.app_version,
            is_admin: snap.is_admin,
            zapret_dir: snap.zapret_dir,
            using_bundled: snap.using_bundled,
            bundled_available: snap.bundled_available,
            bundled_version: snap.bundled_version,
            local_version: snap.local_version,
            minimize_to_tray: snap.minimize_to_tray,
            auto_start_bypass: snap.auto_start_bypass,
            start_minimized: snap.start_minimized,
            auto_recover_bypass: snap.auto_recover_bypass,
            tray_notifications: snap.tray_notifications,
            autotest_include_user_sites: snap.autotest_include_user_sites,
            autostart_with_windows: snap.autostart_with_windows,
            autostart_busy: false,
            autotest_results: snap.autotest_results,
            strategies: snap.strategies,
            selected_strategy: snap.selected_strategy,
            process: snap.process,
            dir_error: snap.dir_error,
            busy: false,
            picking_dir: false,
            checking_services: false,
            services_check_seq: 0,
            discord_state: ServiceUiState::checking(),
            discord_voice_state: ServiceUiState::checking(),
            discord_voice_detail: None,
            youtube_state: ServiceUiState::checking(),
            autotest: AutotestUiState::default(),
            strategy_popup_was_open: false,
            filters: None,
            filter_busy: false,
            current_list_kind: "general".to_string(),
            list_file_name: "list-general-user.txt".to_string(),
            list_editor_text: String::new(),
            list_saved_text: String::new(),
            list_loaded_once: false,
            list_busy: false,
            quick_add_input: String::new(),
            checking_custom_site: false,
            custom_site_result: None,
            pending_list_switch: None,
            pending_list_after_save: None,
            app_update_info: None,
            app_update_status: None,
            checking_app_update: false,
            installing_app_update: false,
            zapret_update_available: false,
            zapret_update_status: None,
            checking_zapret_update: false,
            updating_zapret: false,
            updating_ipset: false,
            diag_items: Vec::new(),
            last_diag_report: String::new(),
            running_diag: false,
            fixing_diag_id: None,
            engine_log_expanded: false,
            engine_log_text: String::new(),
            engine_log_last_refresh: Instant::now(),
            confirm_clear_discord_until: None,
            clearing_discord: false,
            backup_busy: false,
            tg_proxy_config: snap.tg_proxy_config.clone(),
            tg_proxy_status: snap.tg_proxy_status,
            tg_proxy_busy: false,
            tg_auto_start: snap.tg_proxy_config.auto_start,
            tg_allow_lan: snap.tg_proxy_config.allow_lan,
            tg_port_input: snap.tg_proxy_config.port.to_string(),
            tg_secret_input: snap.tg_proxy_config.secret.clone(),
            tg_dc_mode: telegram::dc_mode_from_redirects(&snap.tg_proxy_config.dc_redirects)
                .to_string(),
            tg_cf_proxy: snap.tg_proxy_config.enable_cf_proxy,
            tg_h2_media: snap.tg_proxy_config.enable_h2_media,
            tg_worker_input: snap.tg_proxy_config.cf_worker_domains.join(", "),
            tg_user_domains_input: snap.tg_proxy_config.cf_user_domains.join(", "),
            tg_log_expanded: false,
            tg_log_text: String::new(),
            tg_status_last_refresh: Instant::now(),
            tg_show_qr_modal: false,
            tg_show_worker_modal: false,
            tg_cached_lan_ip: None,
            tg_qr_cache: None,
            tg_firewall_busy: false,
            tg_probing_routes: false,
            tg_route_report: None,
            show_about: false,
            toast: None,
            started_at: Instant::now(),
            startup_update_checked: false,
        };

        app.core.spawn_load_filters();

        // Опциональный CLI-флаг `--tab=<home|filters|lists|tools|about>` для быстрой визуальной отладки
        let mut has_tab_arg = false;
        for arg in std::env::args().skip(1) {
            if let Some(tab) = arg.strip_prefix("--tab=") {
                has_tab_arg = true;
                match tab {
                    "telegram" => app.switch_tab(ActiveTab::Telegram),
                    "filters" => app.switch_tab(ActiveTab::Filters),
                    "lists" => app.switch_tab(ActiveTab::Lists),
                    "tools" => {
                        app.switch_tab(ActiveTab::Tools);
                        app.running_diag = true;
                        app.core.spawn_run_diagnostics();
                    }
                    "about" => app.show_about = true,
                    _ => {}
                }
            }
        }

        // Автовключение обхода при старте (если включено в настройках и есть права админа).
        let will_auto_start = !has_tab_arg
            && app.auto_start_bypass
            && app.is_admin
            && app.selected_strategy.is_some();
        if will_auto_start {
            app.toggle_power();
        } else {
            app.trigger_refresh_services();
        }

        // Автовключение локального Telegram Proxy (не требует прав администратора).
        if !has_tab_arg && app.tg_proxy_config.auto_start {
            app.toggle_tg_proxy();
        }
        app
    }

    pub fn selected_strategy_obj(&self) -> Option<&StrategyItem> {
        let sel = self.selected_strategy.as_deref()?;
        self.strategies.iter().find(|s| s.file_name == sel)
    }

    pub fn is_list_dirty(&self) -> bool {
        self.list_loaded_once && self.list_editor_text != self.list_saved_text
    }

    pub fn is_tg_form_dirty(&self) -> bool {
        let port_changed = self.tg_port_input.trim() != self.tg_proxy_config.port.to_string();
        let raw_secret = self.tg_secret_input.trim().to_lowercase();
        let norm_secret = raw_secret
            .strip_prefix("dd")
            .filter(|s| s.len() == 32)
            .unwrap_or(&raw_secret);
        let secret_changed = !norm_secret.eq_ignore_ascii_case(&self.tg_proxy_config.secret);
        let auto_changed = self.tg_auto_start != self.tg_proxy_config.auto_start;
        let allow_lan_changed = self.tg_allow_lan != self.tg_proxy_config.allow_lan;
        let dc_changed =
            self.tg_dc_mode != telegram::dc_mode_from_redirects(&self.tg_proxy_config.dc_redirects);
        let cf_changed = self.tg_cf_proxy != self.tg_proxy_config.enable_cf_proxy;
        let h2_changed = self.tg_h2_media != self.tg_proxy_config.enable_h2_media;
        let worker_changed = match parse_domain_list_strict(&self.tg_worker_input) {
            Ok(list) => list != self.tg_proxy_config.cf_worker_domains,
            Err(_) => true,
        };
        let domains_changed = match parse_domain_list_strict(&self.tg_user_domains_input) {
            Ok(list) => list != self.tg_proxy_config.cf_user_domains,
            Err(_) => true,
        };
        port_changed
            || secret_changed
            || auto_changed
            || allow_lan_changed
            || dc_changed
            || cf_changed
            || h2_changed
            || worker_changed
            || domains_changed
    }

    pub fn toggle_tg_proxy(&mut self) {
        if self.tg_proxy_busy {
            return;
        }
        let enable = self.tg_proxy_status.state != "running";
        self.tg_proxy_busy = true;
        if enable {
            self.tg_proxy_status.state = "starting".to_string();
            self.tg_proxy_status.error = None;
        }
        self.core.spawn_toggle_tg_proxy(enable);
    }

    pub fn show_toast(&mut self, msg: impl Into<String>, is_error: bool) {
        self.toast = Some(ToastState {
            message: msg.into(),
            is_error,
            expires_at: Instant::now() + Duration::from_millis(2800),
        });
    }

    pub fn switch_tab(&mut self, tab: ActiveTab) {
        self.active_tab = tab;
        match tab {
            ActiveTab::Filters => {
                if !self.filter_busy {
                    self.core.spawn_load_filters();
                }
            }
            ActiveTab::Lists => {
                // Не перетираем несохранённый черновик пользователя при возврате во вкладку!
                if !self.list_loaded_once && !self.list_busy {
                    self.list_busy = true;
                    self.core
                        .spawn_load_user_list(self.current_list_kind.clone());
                }
            }
            _ => {}
        }
    }

    pub fn switch_list_kind(&mut self, kind: String) {
        self.current_list_kind = kind.clone();
        self.pending_list_switch = None;
        self.list_busy = true;
        self.core.spawn_load_user_list(kind);
    }

    pub fn save_current_list(&mut self, switch_after: Option<String>) {
        self.list_busy = true;
        self.pending_list_switch = None;
        self.pending_list_after_save = switch_after;
        self.core.spawn_save_user_list(
            self.current_list_kind.clone(),
            self.list_editor_text.clone(),
        );
    }

    pub fn trigger_refresh_services(&mut self) {
        self.services_check_seq = self.services_check_seq.wrapping_add(1);
        self.checking_services = true;
        self.discord_state = ServiceUiState::checking();
        self.discord_voice_state = ServiceUiState::checking();
        self.discord_voice_detail = None;
        self.youtube_state = ServiceUiState::checking();
        self.core.spawn_check_services(self.services_check_seq);
    }

    fn refresh_engine_log_if_open(&mut self) {
        if self.engine_log_expanded {
            self.engine_log_text = self.core.engine_logs_snapshot();
            self.engine_log_last_refresh = Instant::now();
        }
    }

    pub fn toggle_power(&mut self) {
        if self.busy || self.autotest.active {
            return;
        }
        self.autotest.last_message = None;
        let enable = self.process.state != "running";
        self.busy = true;
        if enable {
            self.process.state = "starting".to_string();
            self.process.error = None;
        }
        self.core.spawn_toggle_zapret(enable, false);
    }

    pub fn select_strategy(&mut self, file_name: String) {
        if self.busy || self.autotest.active || self.selected_strategy.as_deref() == Some(&file_name)
        {
            return;
        }
        self.autotest.last_message = None;
        let was_running = self.process.state == "running";
        self.selected_strategy = Some(file_name.clone());
        self.busy = true;
        if was_running {
            self.process.state = "starting".to_string();
            self.process.error = None;
        }
        self.core.spawn_select_strategy(file_name, false);
    }

    pub fn toggle_autotest(&mut self, mode: AutotestMode) {
        if self.autotest.active {
            if self.autotest.cancelling {
                return;
            }
            self.autotest.cancelling = true;
            if !self.core.cancel_autotest() {
                self.autotest.cancelling = false;
            }
            return;
        }

        if self.busy || self.strategies.is_empty() {
            return;
        }

        self.autotest.last_message = None;
        match self.core.start_autotest(mode) {
            Ok((total, first_name)) => {
                self.autotest = AutotestUiState {
                    active: true,
                    cancelling: false,
                    current_index: 1,
                    total: total.max(1),
                    current_name: first_name,
                    passed_count: 0,
                    best_name: None,
                    best_latency_ms: None,
                    last_message: None,
                };
            }
            Err(err) => {
                self.show_toast(err, true);
            }
        }
    }

    pub fn trigger_check_app_update(&mut self, silent: bool) {
        if self.checking_app_update {
            return;
        }
        self.checking_app_update = true;
        if !silent {
            self.app_update_status = Some("Проверяем обновления Zapret UI на GitHub...".to_string());
        }
        self.core.spawn_check_app_update(silent);
    }

    pub fn trigger_check_zapret_update(&mut self, silent: bool) {
        if self.checking_zapret_update || self.updating_zapret || self.updating_ipset {
            return;
        }
        self.checking_zapret_update = true;
        if !silent {
            self.zapret_update_status =
                Some("Проверяем релизы Flowseal на GitHub...".to_string());
        }
        self.core.spawn_check_zapret_update(silent);
    }

    fn apply_snapshot(&mut self, snap: InitialSnapshot, reset_tg_form: bool) {
        self.app_version = snap.app_version;
        self.is_admin = snap.is_admin;
        self.zapret_dir = snap.zapret_dir;
        self.using_bundled = snap.using_bundled;
        self.bundled_available = snap.bundled_available;
        self.bundled_version = snap.bundled_version;
        self.local_version = snap.local_version;
        self.minimize_to_tray = snap.minimize_to_tray;
        self.auto_start_bypass = snap.auto_start_bypass;
        self.start_minimized = snap.start_minimized;
        self.auto_recover_bypass = snap.auto_recover_bypass;
        self.tray_notifications = snap.tray_notifications;
        self.autotest_include_user_sites = snap.autotest_include_user_sites;
        self.autostart_with_windows = snap.autostart_with_windows;
        self.autotest_results = snap.autotest_results;
        self.strategies = snap.strategies;
        self.selected_strategy = snap.selected_strategy;
        self.process = snap.process;
        self.dir_error = snap.dir_error;
        if reset_tg_form {
            self.tg_auto_start = snap.tg_proxy_config.auto_start;
            self.tg_allow_lan = snap.tg_proxy_config.allow_lan;
            self.tg_port_input = snap.tg_proxy_config.port.to_string();
            self.tg_secret_input = snap.tg_proxy_config.secret.clone();
            self.tg_dc_mode =
                telegram::dc_mode_from_redirects(&snap.tg_proxy_config.dc_redirects).to_string();
            self.tg_cf_proxy = snap.tg_proxy_config.enable_cf_proxy;
            self.tg_h2_media = snap.tg_proxy_config.enable_h2_media;
            self.tg_worker_input = snap.tg_proxy_config.cf_worker_domains.join(", ");
            self.tg_user_domains_input = snap.tg_proxy_config.cf_user_domains.join(", ");
        }
        self.tg_proxy_config = snap.tg_proxy_config;
        self.tg_proxy_status = snap.tg_proxy_status;
    }

    fn drain_events(&mut self, ctx: &egui::Context) {
        while let Ok(ev) = self.ui_rx.try_recv() {
            match ev {
                UiEvent::ProcessChanged {
                    status,
                    refresh_services,
                } => {
                    self.busy = false;
                    if status.state == "stopped" {
                        self.autotest.last_message = None;
                    }
                    self.process = status;
                    self.refresh_engine_log_if_open();
                    if refresh_services {
                        self.trigger_refresh_services();
                    }
                }
                UiEvent::StrategySelected {
                    file_name,
                    status,
                    refresh_services,
                } => {
                    self.busy = false;
                    self.autotest.last_message = None;
                    self.selected_strategy = Some(file_name);
                    self.process = status;
                    self.refresh_engine_log_if_open();
                    if refresh_services {
                        self.trigger_refresh_services();
                    }
                }
                UiEvent::DirPickerCancelled => {
                    self.picking_dir = false;
                }
                UiEvent::DirChanged(res) => {
                    self.picking_dir = false;
                    match res {
                        Ok(snap) => {
                            let msg = if snap.using_bundled {
                                "Включены встроенные стратегии"
                            } else {
                                "Папка zapret подключена"
                            };
                            self.zapret_dir = Some(snap.zapret_dir);
                            self.using_bundled = snap.using_bundled;
                            self.local_version = snap.local_version;
                            self.strategies = snap.strategies;
                            self.selected_strategy = snap.selected_strategy;
                            self.process = snap.process;
                            self.filters = Some(snap.filters);
                            self.dir_error = None;
                            self.autotest.last_message = None;
                            self.autotest_results.clear();
                            self.zapret_update_available = false;
                            self.zapret_update_status = None;
                            // Перезагружаем списки из новой папки
                            self.list_loaded_once = false;
                            self.list_editor_text.clear();
                            self.list_saved_text.clear();
                            self.pending_list_switch = None;
                            self.pending_list_after_save = None;
                            self.custom_site_result = None;
                            if self.active_tab == ActiveTab::Lists {
                                self.list_busy = true;
                                self.core
                                    .spawn_load_user_list(self.current_list_kind.clone());
                            }
                            self.show_toast(msg, false);
                        }
                        Err(err) => self.show_toast(err, true),
                    }
                }
                UiEvent::ServicesChecked { seq, result: res } => {
                    if seq != self.services_check_seq {
                        continue;
                    }
                    self.checking_services = false;
                    self.discord_state = ServiceUiState {
                        status: res.discord.status.clone(),
                        label: if res.discord.status == "online" {
                            "Онлайн".to_string()
                        } else {
                            res.discord
                                .error
                                .unwrap_or_else(|| "Недоступен".to_string())
                        },
                        latency_ms: res.discord.latency_ms,
                    };
                    self.discord_voice_state = match res.discord_voice.status.as_str() {
                        "online" => ServiceUiState {
                            status: "online".to_string(),
                            label: "Голос".to_string(),
                            latency_ms: res.discord_voice.latency_ms,
                        },
                        "degraded" => ServiceUiState {
                            status: "degraded".to_string(),
                            label: "Голос ~".to_string(),
                            latency_ms: res.discord_voice.latency_ms,
                        },
                        _ => ServiceUiState {
                            status: "offline".to_string(),
                            label: "Голос: нет".to_string(),
                            latency_ms: None,
                        },
                    };
                    self.discord_voice_detail = Some(res.discord_voice.detail);
                    self.youtube_state = ServiceUiState {
                        status: res.youtube.status.clone(),
                        label: if res.youtube.status == "online" {
                            "Онлайн".to_string()
                        } else {
                            res.youtube
                                .error
                                .unwrap_or_else(|| "Недоступен".to_string())
                        },
                        latency_ms: res.youtube.latency_ms,
                    };
                }
                UiEvent::AutotestProgress(p) => {
                    self.autotest.active = true;
                    self.autotest.current_index = p.current_index;
                    self.autotest.total = p.total;
                    self.autotest.current_name = p.current_name;
                    self.autotest.passed_count = p.passed_count;
                    self.autotest.best_name = p.best_name;
                    self.autotest.best_latency_ms = p.best_latency_ms;
                }
                UiEvent::AutotestCancelling => {
                    self.autotest.cancelling = true;
                }
                UiEvent::AutotestFinished(fin) => {
                    self.autotest.active = false;
                    self.autotest.cancelling = false;
                    if let Some(best) = fin.best_file {
                        if fin.applied {
                            self.selected_strategy = Some(best);
                        }
                    }
                    self.process = fin.process;
                    self.autotest_results = fin.results;
                    self.autotest.last_message = Some(fin.message);
                    self.refresh_engine_log_if_open();
                    self.trigger_refresh_services();
                }
                UiEvent::FiltersLoaded(res) => match res {
                    Ok(f) => self.filters = Some(f),
                    Err(err) => self.show_toast(err, true),
                },
                UiEvent::FilterUpdated(res) => {
                    self.filter_busy = false;
                    match res {
                        Ok(out) => {
                            self.filters = Some(out.filters);
                            self.process = out.process;
                            self.refresh_engine_log_if_open();
                            let msg = if out.restarted {
                                format!("{} (обход перезапущен)", out.label)
                            } else {
                                out.label
                            };
                            self.show_toast(msg, false);
                        }
                        Err(err) => self.show_toast(err, true),
                    }
                }
                UiEvent::UserListLoaded(res) => {
                    self.list_busy = false;
                    match res {
                        Ok(data) => {
                            self.current_list_kind = data.kind;
                            self.list_file_name = data.file_name;
                            self.list_editor_text = data.content.clone();
                            self.list_saved_text = data.content;
                            self.list_loaded_once = true;
                        }
                        Err(err) => self.show_toast(err, true),
                    }
                }
                UiEvent::UserListSaved {
                    result,
                    process,
                    restarted,
                } => {
                    self.list_busy = false;
                    if let Some(proc_st) = process {
                        self.process = proc_st;
                        self.refresh_engine_log_if_open();
                    }
                    match result {
                        Ok(data) => {
                            self.list_file_name = data.file_name;
                            self.list_editor_text = data.content.clone();
                            self.list_saved_text = data.content;
                            self.list_loaded_once = true;
                            let msg = if restarted {
                                "Список сохранён (обход перезапущен)"
                            } else {
                                "Список сохранён"
                            };
                            self.show_toast(msg, false);
                            if let Some(next_kind) = self.pending_list_after_save.take() {
                                self.switch_list_kind(next_kind);
                            }
                        }
                        Err(err) => {
                            self.pending_list_after_save = None;
                            self.show_toast(err, true);
                        }
                    }
                }
                UiEvent::UserListEntryAdded {
                    result,
                    process,
                    restarted,
                } => {
                    self.list_busy = false;
                    if let Some(proc_st) = process {
                        self.process = proc_st;
                        self.refresh_engine_log_if_open();
                    }
                    match result {
                        Ok(out) => {
                            self.list_file_name = out.data.file_name;
                            self.list_editor_text = out.data.content.clone();
                            self.list_saved_text = out.data.content;
                            self.list_loaded_once = true;
                            self.quick_add_input.clear();
                            if out.already_existed {
                                self.show_toast(
                                    format!("Уже есть в списке: {}", out.normalized_entry),
                                    false,
                                );
                            } else if restarted {
                                self.show_toast(
                                    format!(
                                        "Добавлено: {} (обход перезапущен)",
                                        out.normalized_entry
                                    ),
                                    false,
                                );
                            } else {
                                self.show_toast(
                                    format!("Добавлено: {}", out.normalized_entry),
                                    false,
                                );
                            }
                        }
                        Err(err) => self.show_toast(err, true),
                    }
                }
                UiEvent::UserListBatchAdded {
                    result,
                    process,
                    restarted,
                } => {
                    self.list_busy = false;
                    if let Some(proc_st) = process {
                        self.process = proc_st;
                        self.refresh_engine_log_if_open();
                    }
                    match result {
                        Ok(out) => {
                            self.list_file_name = out.data.file_name;
                            self.list_editor_text = out.data.content.clone();
                            self.list_saved_text = out.data.content;
                            self.list_loaded_once = true;
                            if out.added_count == 0 {
                                self.show_toast(
                                    format!("Все домены «{}» уже есть в списке", out.preset_label),
                                    false,
                                );
                            } else if restarted {
                                self.show_toast(
                                    format!(
                                        "{}: добавлено {} (обход перезапущен)",
                                        out.preset_label,
                                        format_entries_count(out.added_count)
                                    ),
                                    false,
                                );
                            } else {
                                self.show_toast(
                                    format!(
                                        "{}: добавлено {}",
                                        out.preset_label,
                                        format_entries_count(out.added_count)
                                    ),
                                    false,
                                );
                            }
                        }
                        Err(err) => self.show_toast(err, true),
                    }
                }
                UiEvent::CustomSiteChecked(res) => {
                    self.checking_custom_site = false;
                    match res {
                        Ok(check) => self.custom_site_result = Some(check),
                        Err(err) => self.show_toast(err, true),
                    }
                }
                UiEvent::DiagnosticsReady(res) => {
                    self.running_diag = false;
                    match res {
                        Ok(rep) => {
                            self.diag_items = rep.items;
                            self.last_diag_report = rep.text_report;
                        }
                        Err(err) => self.show_toast(err, true),
                    }
                }
                UiEvent::DiagnosticFixApplied {
                    result,
                    rerun_diagnostics,
                } => {
                    self.fixing_diag_id = None;
                    match result {
                        Ok(r) => {
                            self.show_toast(r.message, false);
                            if rerun_diagnostics && !self.running_diag {
                                self.running_diag = true;
                                self.core.spawn_run_diagnostics();
                            }
                        }
                        Err(err) => self.show_toast(err, true),
                    }
                }
                UiEvent::AutoRecoveryNotice {
                    message,
                    status,
                    selected_strategy,
                    refresh_services,
                } => {
                    let is_err = status.state == "error";
                    self.autotest.last_message = None;
                    self.process = status;
                    if let Some(s) = selected_strategy {
                        self.selected_strategy = Some(s);
                    }
                    self.refresh_engine_log_if_open();
                    self.show_toast(message, is_err);
                    if refresh_services {
                        self.trigger_refresh_services();
                    }
                }
                UiEvent::DiscordCacheCleared(res) => {
                    self.clearing_discord = false;
                    match res {
                        Ok(r) => self.show_toast(r.message, false),
                        Err(err) => self.show_toast(err, true),
                    }
                }
                UiEvent::ZapretUpdateChecked { silent, result } => {
                    self.checking_zapret_update = false;
                    match result {
                        Ok(r) => {
                            self.zapret_update_available = r.update_available;
                            if r.update_available {
                                self.zapret_update_status = Some(format!(
                                    "Доступна новая версия v{} (у вас v{})",
                                    r.latest_version, r.local_version
                                ));
                                if !silent {
                                    self.show_toast(
                                        format!("Доступно обновление стратегий v{}", r.latest_version),
                                        false,
                                    );
                                }
                            } else if !silent {
                                self.zapret_update_status = Some(format!(
                                    "Установлена актуальная версия v{}",
                                    r.local_version
                                ));
                            }
                        }
                        Err(err) => {
                            if !silent {
                                self.zapret_update_status = Some(err);
                            }
                        }
                    }
                }
                UiEvent::ZapretUpdated {
                    result,
                    snapshot,
                    filters,
                } => {
                    self.updating_zapret = false;
                    if let Some(snap) = snapshot {
                        self.apply_snapshot(snap, false);
                    }
                    if let Some(f) = filters {
                        self.filters = Some(f);
                    }
                    self.refresh_engine_log_if_open();
                    match result {
                        Ok(r) => {
                            self.zapret_update_available = false;
                            self.zapret_update_status = Some(r.message);
                            self.show_toast("Пакет zapret обновлён", false);
                            self.trigger_refresh_services();
                        }
                        Err(err) => {
                            self.zapret_update_status = Some(err.clone());
                            self.show_toast(err, true);
                        }
                    }
                }
                UiEvent::IpsetUpdated {
                    result,
                    process,
                    filters,
                    restarted,
                } => {
                    self.updating_ipset = false;
                    if let Some(proc_st) = process {
                        self.process = proc_st;
                        self.refresh_engine_log_if_open();
                    }
                    if let Some(f) = filters {
                        self.filters = Some(f);
                    }
                    match result {
                        Ok(r) => {
                            self.zapret_update_status = Some(r.message);
                            self.show_toast(
                                if restarted {
                                    "Список IPSet обновлён (обход перезапущен)"
                                } else {
                                    "Список IPSet обновлён"
                                },
                                false,
                            );
                        }
                        Err(err) => {
                            self.zapret_update_status = Some(err.clone());
                            self.show_toast(err, true);
                        }
                    }
                }
                UiEvent::AppUpdateChecked { silent, result } => {
                    self.checking_app_update = false;
                    match result {
                        Ok(res) => {
                            if res.update_available {
                                let note = res
                                    .release_notes
                                    .as_deref()
                                    .and_then(|s| s.lines().next())
                                    .map(|line| format!(" — {line}"))
                                    .unwrap_or_default();
                                let extra = if res.installer_url.is_none() || !res.signature_present
                                {
                                    " (нет подписи .sig — доступна ручная установка с GitHub)"
                                } else {
                                    ""
                                };
                                self.app_update_status = Some(format!(
                                    "Доступна новая версия v{}{}{}",
                                    res.latest_version, note, extra
                                ));
                                if !silent {
                                    self.show_toast(
                                        format!("Найдено обновление v{}", res.latest_version),
                                        false,
                                    );
                                }
                            } else if !silent {
                                self.app_update_status = Some(format!(
                                    "Установлена последняя версия Zapret UI v{}",
                                    res.current_version
                                ));
                            }
                            self.app_update_info = Some(res);
                        }
                        Err(err) => {
                            if !silent {
                                self.app_update_status = Some(err);
                            }
                        }
                    }
                }
                UiEvent::AppUpdateInstallResult(res) => match res {
                    Ok(r) => {
                        self.app_update_status = Some(r.message);
                        self.show_toast("Подпись проверена, запуск установщика...", false);
                    }
                    Err(err) => {
                        self.installing_app_update = false;
                        self.app_update_status = Some(err.clone());
                        self.show_toast(err, true);
                    }
                },
                UiEvent::AutostartUpdated(res) => {
                    self.autostart_busy = false;
                    match res {
                        Ok(enabled) => {
                            self.autostart_with_windows = enabled;
                            self.show_toast(
                                if enabled {
                                    "Автозапуск с Windows включён (без UAC)"
                                } else {
                                    "Автозапуск с Windows отключён"
                                },
                                false,
                            );
                        }
                        Err(err) => self.show_toast(err, true),
                    }
                }
                UiEvent::TgProxyChanged(status) => {
                    self.tg_proxy_busy = false;
                    let err_msg = status.error.clone();
                    self.tg_proxy_status = status;
                    self.tg_status_last_refresh = Instant::now();
                    if self.tg_log_expanded {
                        self.tg_log_text = self.core.tg_proxy_logs_snapshot();
                    }
                    if let Some(err) = err_msg {
                        self.show_toast(err, true);
                    }
                }
                UiEvent::TgProxyConfigSaved(res) => {
                    self.tg_proxy_busy = false;
                    match res {
                        Ok((cfg, status)) => {
                            let was_running = status.state == "running";
                            let err_msg = status.error.clone();
                            self.tg_auto_start = cfg.auto_start;
                            self.tg_allow_lan = cfg.allow_lan;
                            self.tg_port_input = cfg.port.to_string();
                            self.tg_secret_input = cfg.secret.clone();
                            self.tg_dc_mode =
                                telegram::dc_mode_from_redirects(&cfg.dc_redirects).to_string();
                            self.tg_cf_proxy = cfg.enable_cf_proxy;
                            self.tg_h2_media = cfg.enable_h2_media;
                            self.tg_worker_input = cfg.cf_worker_domains.join(", ");
                            self.tg_user_domains_input = cfg.cf_user_domains.join(", ");
                            self.tg_proxy_config = cfg;
                            self.tg_proxy_status = status;
                            self.tg_status_last_refresh = Instant::now();
                            if self.tg_log_expanded {
                                self.tg_log_text = self.core.tg_proxy_logs_snapshot();
                            }
                            if let Some(err) = err_msg {
                                self.show_toast(err, true);
                            } else {
                                self.show_toast(
                                    if was_running {
                                        "Настройки TG Proxy сохранены (перезапущен)"
                                    } else {
                                        "Настройки TG Proxy сохранены"
                                    },
                                    false,
                                );
                            }
                        }
                        Err(err) => self.show_toast(err, true),
                    }
                }
                UiEvent::TgRoutesProbed(report) => {
                    self.tg_probing_routes = false;
                    self.tg_route_report = Some(report);
                }
                UiEvent::TgFirewallUpdated(res) => {
                    self.tg_firewall_busy = false;
                    match res {
                        Ok(msg) => self.show_toast(msg, false),
                        Err(err) => self.show_toast(err, true),
                    }
                }
                UiEvent::BackupExported(res) => {
                    self.backup_busy = false;
                    match res {
                        Ok(msg) => self.show_toast(msg, false),
                        Err(err) if !err.is_empty() => self.show_toast(err, true),
                        Err(_) => {}
                    }
                }
                UiEvent::BackupImported(res) => {
                    self.backup_busy = false;
                    match res {
                        Ok((msg, snap)) => {
                            self.apply_snapshot(snap, true);
                            self.list_loaded_once = false;
                            self.list_editor_text.clear();
                            self.list_saved_text.clear();
                            self.pending_list_switch = None;
                            self.pending_list_after_save = None;
                            self.custom_site_result = None;
                            self.zapret_update_available = false;
                            self.zapret_update_status = None;
                            self.core.spawn_load_filters();
                            if self.active_tab == ActiveTab::Lists {
                                self.list_busy = true;
                                self.core
                                    .spawn_load_user_list(self.current_list_kind.clone());
                            }
                            self.show_toast(msg, false);
                        }
                        Err(err) if !err.is_empty() => self.show_toast(err, true),
                        Err(_) => {}
                    }
                }
                UiEvent::Toast { message, is_error } => {
                    self.show_toast(message, is_error);
                }
                UiEvent::RequestShowWindow => {
                    self.core.wake_window_show();
                }
                UiEvent::RequestExit => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
    }

    fn render_titlebar(&mut self, ui: &mut egui::Ui) {
        let bar_h = 42.0;
        let rect = egui::Rect::from_min_size(ui.cursor().min, Vec2::new(ui.available_width(), bar_h));
        ui.painter().rect_filled(rect, 0.0, BG_TITLEBAR);
        ui.painter().line_segment(
            [
                egui::Pos2::new(rect.left(), rect.bottom()),
                egui::Pos2::new(rect.right(), rect.bottom()),
            ],
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 16)),
        );

        let mut pill_rect: Option<egui::Rect> = None;
        let mut right_controls_left: f32 = rect.right();

        ui.scope_builder(
            egui::UiBuilder::new().max_rect(rect.shrink2(Vec2::new(12.0, 0.0))),
            |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.horizontal_centered(|ui| {
                    // Логотип-значок
                    let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::hover());
                    ui.painter().rect_filled(
                        icon_rect,
                        CornerRadius::same(7),
                        Color32::from_rgba_unmultiplied(16, 185, 129, 36),
                    );
                    ui.painter().rect_stroke(
                        icon_rect,
                        CornerRadius::same(7),
                        Stroke::new(1.0, Color32::from_rgba_unmultiplied(16, 185, 129, 76)),
                        StrokeKind::Inside,
                    );
                    paint_power_icon(
                        ui.painter(),
                        icon_rect.center(),
                        6.0,
                        1.8,
                        ACCENT_ACTIVE_BRIGHT,
                    );

                    ui.label(
                        RichText::new("Zapret UI")
                            .size(13.0)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );

                    let engine = self
                        .process
                        .engine
                        .as_deref()
                        .or_else(|| self.selected_strategy_obj().map(|s| s.engine.as_str()));
                    if let Some(eng) = engine {
                        pill_badge(
                            ui,
                            eng,
                            Color32::from_rgba_unmultiplied(255, 255, 255, 15),
                            CARD_BORDER,
                            TEXT_SECONDARY,
                        );
                    }

                    // Компактный кликабельный индикатор обхода в шапке на всех вкладках, кроме «Главной»
                    if self.active_tab != ActiveTab::Home {
                        let st_key = if self.autotest.active {
                            "testing"
                        } else {
                            self.process.state.as_str()
                        };
                        let (dot_c, label, bg, border, fg, enabled, tip) = match st_key {
                            "running" => (
                                ACCENT_ACTIVE_BRIGHT,
                                "Активно",
                                Color32::from_rgba_unmultiplied(16, 185, 129, 36),
                                Color32::from_rgba_unmultiplied(16, 185, 129, 105),
                                ACCENT_MINT,
                                !self.busy,
                                "Нажмите, чтобы отключить обход",
                            ),
                            "starting" => (
                                ACCENT_WARN,
                                "Запуск...",
                                Color32::from_rgba_unmultiplied(245, 158, 11, 32),
                                Color32::from_rgba_unmultiplied(245, 158, 11, 95),
                                Color32::from_rgb(252, 211, 77),
                                false,
                                "Запускаем процесс обхода...",
                            ),
                            "testing" => (
                                ACCENT_TESTING,
                                "Подбор...",
                                Color32::from_rgba_unmultiplied(56, 189, 248, 32),
                                Color32::from_rgba_unmultiplied(56, 189, 248, 95),
                                ACCENT_SKY,
                                true,
                                "Перейти к прогрессу автоподбора",
                            ),
                            "error" => (
                                ACCENT_ERROR,
                                "Ошибка",
                                Color32::from_rgba_unmultiplied(239, 68, 68, 34),
                                Color32::from_rgba_unmultiplied(239, 68, 68, 100),
                                ACCENT_ROSE,
                                true,
                                "Перейти на Главную, чтобы посмотреть ошибку",
                            ),
                            _ => (
                                ACCENT_IDLE,
                                "Выкл",
                                Color32::from_rgba_unmultiplied(100, 116, 139, 30),
                                Color32::from_rgba_unmultiplied(100, 116, 139, 85),
                                TEXT_SECONDARY,
                                !self.busy,
                                "Нажмите, чтобы включить обход",
                            ),
                        };

                        let text_g = ui.painter().layout_no_wrap(
                            label.to_string(),
                            egui::FontId::proportional(10.5),
                            fg,
                        );
                        let pill_size = Vec2::new(text_g.size().x + 24.0, 20.0);
                        let (p_rect, p_resp) = ui.allocate_exact_size(
                            pill_size,
                            if enabled { Sense::click() } else { Sense::hover() },
                        );
                        if enabled && p_resp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        let painter = ui.painter();
                        let fill_c = if enabled && p_resp.hovered() {
                            Color32::from_rgba_unmultiplied(bg.r(), bg.g(), bg.b(), bg.a().saturating_add(24))
                        } else {
                            bg
                        };
                        painter.rect_filled(p_rect, CornerRadius::same(10), fill_c);
                        painter.rect_stroke(
                            p_rect,
                            CornerRadius::same(10),
                            Stroke::new(1.0, border),
                            StrokeKind::Inside,
                        );
                        painter.circle_filled(
                            egui::Pos2::new(p_rect.left() + 8.5, p_rect.center().y),
                            3.0,
                            dot_c,
                        );
                        painter.galley(
                            egui::Pos2::new(
                                p_rect.left() + 15.5,
                                p_rect.center().y - text_g.size().y * 0.5,
                            ),
                            text_g,
                            fg,
                        );

                        if p_resp.on_hover_text(tip).clicked() && enabled {
                            match st_key {
                                "testing" | "error" => self.switch_tab(ActiveTab::Home),
                                _ => self.toggle_power(),
                            }
                        }
                        pill_rect = Some(p_rect);
                    }

                    // Правая группа кнопок заголовка
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 3.0;

                        let close_tip = if self.minimize_to_tray {
                            "Свернуть в трей"
                        } else {
                            "Закрыть"
                        };
                        let close_resp =
                            titlebar_icon_button(ui, TitleBtnIcon::Close, close_tip, true);
                        right_controls_left = right_controls_left.min(close_resp.rect.left());
                        if close_resp.clicked() {
                            if self.minimize_to_tray {
                                self.core.hide_window_to_tray();
                            } else {
                                self.core.request_graceful_exit();
                            }
                        }

                        let min_resp =
                            titlebar_icon_button(ui, TitleBtnIcon::Minimize, "Свернуть", false);
                        right_controls_left = right_controls_left.min(min_resp.rect.left());
                        if min_resp.clicked() {
                            ui.ctx()
                                .send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                        }

                        let info_resp =
                            titlebar_icon_button(ui, TitleBtnIcon::Info, "О разработчике", false);
                        right_controls_left = right_controls_left.min(info_resp.rect.left());
                        if info_resp.clicked() {
                            self.tg_show_qr_modal = false;
                            self.tg_show_worker_modal = false;
                            self.show_about = true;
                        }

                        if let Some(ref upd) = self.app_update_info {
                            if upd.update_available {
                                let pill_btn = egui::Button::new(
                                    RichText::new(format!("v{}", upd.latest_version))
                                        .size(10.5)
                                        .strong()
                                        .color(ACCENT_MINT),
                                )
                                .fill(Color32::from_rgba_unmultiplied(16, 185, 129, 46))
                                .stroke(Stroke::new(
                                    1.0,
                                    Color32::from_rgba_unmultiplied(16, 185, 129, 130),
                                ))
                                .corner_radius(CornerRadius::same(99))
                                .min_size(Vec2::new(0.0, 22.0));
                                let upd_resp = ui
                                    .add(pill_btn)
                                    .on_hover_text("Доступна новая версия Zapret UI");
                                right_controls_left = right_controls_left.min(upd_resp.rect.left());
                                if upd_resp.clicked() {
                                    self.switch_tab(ActiveTab::Tools);
                                }
                            }
                        }
                    });
                });
            },
        );

        let right_limit = (right_controls_left - 4.0).min(rect.right());
        if let Some(p_rect) = pill_rect {
            let left_drag_right = (p_rect.left() - 2.0).min(right_limit);
            if left_drag_right - rect.left() > 8.0 {
                let left_drag_rect = egui::Rect::from_min_max(
                    rect.min,
                    egui::Pos2::new(left_drag_right, rect.bottom()),
                );
                let drag_resp = ui.interact(
                    left_drag_rect,
                    ui.scope_id().with("titlebar_drag"),
                    Sense::click_and_drag(),
                );
                if drag_resp.drag_started_by(egui::PointerButton::Primary) {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }
            }
            let right_drag_left = p_rect.right() + 2.0;
            if right_limit - right_drag_left > 8.0 {
                let right_drag_rect = egui::Rect::from_min_max(
                    egui::Pos2::new(right_drag_left, rect.top()),
                    egui::Pos2::new(right_limit, rect.bottom()),
                );
                let right_drag_resp = ui.interact(
                    right_drag_rect,
                    ui.scope_id().with("titlebar_drag_right"),
                    Sense::click_and_drag(),
                );
                if right_drag_resp.drag_started_by(egui::PointerButton::Primary) {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }
            }
        } else if right_limit - rect.left() > 8.0 {
            let drag_rect = egui::Rect::from_min_max(
                rect.min,
                egui::Pos2::new(right_limit, rect.bottom()),
            );
            let drag_resp = ui.interact(
                drag_rect,
                ui.scope_id().with("titlebar_drag"),
                Sense::click_and_drag(),
            );
            if drag_resp.drag_started_by(egui::PointerButton::Primary) {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
            }
        }
        ui.advance_cursor_after_rect(rect);
    }

    fn render_nav_tabs(&mut self, ui: &mut egui::Ui) {
        let lists_badge = if self.is_list_dirty() {
            Some(ACCENT_WARN)
        } else {
            None
        };
        let has_any_update = self
            .app_update_info
            .as_ref()
            .map(|u| u.update_available)
            .unwrap_or(false)
            || self.zapret_update_available;
        let tools_badge = if has_any_update {
            Some(ACCENT_ACTIVE_BRIGHT)
        } else {
            None
        };

        let tg_badge = if self.tg_proxy_status.state == "error" {
            Some(ACCENT_ERROR)
        } else if self.is_tg_form_dirty() {
            Some(ACCENT_WARN)
        } else if self.tg_proxy_status.state == "running" {
            Some(ACCENT_ACTIVE_BRIGHT)
        } else {
            None
        };

        let tabs = [
            (ActiveTab::Home, TabIcon::Home, "Главная", None),
            (ActiveTab::Telegram, TabIcon::Telegram, "Telegram", tg_badge),
            (ActiveTab::Filters, TabIcon::Filters, "Фильтры", None),
            (ActiveTab::Lists, TabIcon::Lists, "Списки", lists_badge),
            (ActiveTab::Tools, TabIcon::Tools, "Сервис", tools_badge),
        ];

        Frame::new()
            .fill(BG_TABS)
            .inner_margin(Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let item_w = ((ui.available_width() - 16.0) / 5.0).max(58.0);

                    for (tab, icon, title, badge) in tabs {
                        let active = self.active_tab == tab;
                        if nav_tab_button(ui, icon, title, active, item_w, badge).clicked()
                            && !active
                        {
                            self.switch_tab(tab);
                        }
                    }
                });
            });

        let y = ui.cursor().top();
        ui.painter().line_segment(
            [
                egui::Pos2::new(0.0, y),
                egui::Pos2::new(ui.ctx().content_rect().width(), y),
            ],
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 15)),
        );
    }

    fn render_toast(&mut self, ctx: &egui::Context) {
        let Some(ref toast) = self.toast else {
            return;
        };
        let now = Instant::now();
        if now >= toast.expires_at {
            self.toast = None;
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(120));

        let border = if toast.is_error {
            Color32::from_rgba_unmultiplied(239, 68, 68, 150)
        } else {
            Color32::from_rgba_unmultiplied(16, 185, 129, 130)
        };
        let text_c = if toast.is_error {
            ACCENT_ROSE
        } else {
            TEXT_PRIMARY
        };

        egui::Area::new(egui::Id::unique("toast_overlay"))
            .order(egui::Order::Tooltip)
            .anchor(egui::Align2::CENTER_BOTTOM, Vec2::new(0.0, -14.0))
            .interactable(false)
            .show(ctx, |ui| {
                Frame::new()
                    .fill(Color32::from_rgba_unmultiplied(16, 23, 36, 246))
                    .stroke(Stroke::new(1.0, border))
                    .corner_radius(CornerRadius::same(14))
                    .inner_margin(Margin::symmetric(14, 8))
                    .show(ui, |ui| {
                        ui.set_max_width(400.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(&toast.message).size(12.0).color(text_c),
                            )
                            .wrap(),
                        );
                    });
            });
    }
}

impl eframe::App for ZapretApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_events(ctx);

        let is_minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        self.core
            .window_minimized
            .store(is_minimized, Ordering::SeqCst);

        // Одноразовая тихая проверка обновлений UI и стратегий Flowseal через 2 секунды после старта
        if !self.startup_update_checked && self.started_at.elapsed() >= Duration::from_secs(2) {
            self.startup_update_checked = true;
            self.trigger_check_app_update(true);
            self.trigger_check_zapret_update(true);
        } else if !self.startup_update_checked {
            ctx.request_repaint_after(Duration::from_millis(500));
        }

        // Перехватываем закрытие окна: сворачиваем в трей, если включено и нет force_exit
        if ctx.input(|i| i.viewport().close_requested()) {
            let force = self.core.force_exit.load(Ordering::SeqCst);
            if !force && self.minimize_to_tray {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.core.hide_window_to_tray();
            } else {
                self.core.autotest.cancel.store(true, Ordering::SeqCst);
                if let Ok(mut guard) = self.core.process.lock() {
                    guard.stop();
                }
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let full_rect = ui.max_rect();
        let visual_state = if self.autotest.active {
            "testing"
        } else {
            self.process.state.as_str()
        };
        paint_ambient_backdrop(ui.painter(), full_rect, visual_state);

        ui.spacing_mut().item_spacing = Vec2::ZERO;
        self.render_titlebar(ui);
        self.render_nav_tabs(ui);

        Frame::new()
            .fill(Color32::TRANSPARENT)
            .inner_margin(Margin::symmetric(14, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.set_height(ui.available_height());
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);

                match self.active_tab {
                    ActiveTab::Home => home::render_home_tab(self, ui),
                    ActiveTab::Telegram => telegram::render_telegram_tab(self, ui),
                    ActiveTab::Filters => tabs::render_filters_tab(self, ui),
                    ActiveTab::Lists => tabs::render_lists_tab(self, ui),
                    ActiveTab::Tools => tabs::render_tools_tab(self, ui),
                }
            });

        tabs::render_about_modal(self, &ctx);
        telegram::render_tg_qr_modal(self, &ctx);
        telegram::render_tg_worker_modal(self, &ctx);
        self.render_toast(&ctx);
    }

    fn on_exit(&mut self) {
        self.core.shutdown_on_exit();
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        theme::BG_DEEP.to_normalized_gamma_f32()
    }
}
