//! Встроенный локальный MTProto → WebSocket / Cloudflare Proxy / HTTP/2 / Worker / TCP
//! прокси для Telegram Desktop (нативная Rust-реализация по протоколу MIT-проекта Flowseal/tg-ws-proxy).

pub mod crypto;
pub mod transport;
pub mod ws;

use crate::tg_proxy::crypto::{
    decode_secret_hex, generate_relay_init, parse_client_handshake, CryptoCtx, MsgSplitter,
    HANDSHAKE_LEN,
};
use crate::tg_proxy::transport::{
    bridge_tcp_reencrypt, bridge_ws_reencrypt, default_cfproxy_domains, default_dc_ip,
    fetch_remote_cfproxy_domains, normalize_domain_list, parse_dc_redirects, try_bridge_cf_h2,
    CfConnector, DcBalancer, TcpBackoff, WsPool,
};
use rand_core::{OsRng, RngCore};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::task::JoinHandle;

const DEFAULT_PORT: u16 = 1443;
const MAX_LOG_LINES: usize = 200;

fn default_port() -> u16 {
    DEFAULT_PORT
}

fn default_true() -> bool {
    true
}

fn default_dc_redirects() -> Vec<String> {
    vec![
        "2:149.154.167.220".to_string(),
        "4:149.154.167.220".to_string(),
    ]
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TgProxyConfig {
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default)]
    pub secret: String,
    #[serde(default)]
    pub auto_start: bool,
    #[serde(default = "default_dc_redirects")]
    pub dc_redirects: Vec<String>,
    #[serde(default = "default_true")]
    pub enable_cf_proxy: bool,
    #[serde(default = "default_true")]
    pub enable_h2_media: bool,
    #[serde(default)]
    pub cf_user_domains: Vec<String>,
    #[serde(default)]
    pub cf_worker_domains: Vec<String>,
}

impl Default for TgProxyConfig {
    fn default() -> Self {
        Self {
            port: default_port(),
            secret: String::new(),
            auto_start: false,
            dc_redirects: default_dc_redirects(),
            enable_cf_proxy: true,
            enable_h2_media: true,
            cf_user_domains: Vec::new(),
            cf_worker_domains: Vec::new(),
        }
    }
}

impl TgProxyConfig {
    /// Гарантирует, что `secret` — валидные 32 hex-символа.
    /// Возвращает `true`, если секрет был сгенерирован заново.
    pub fn ensure_secret(&mut self) -> bool {
        if decode_secret_hex(&self.secret).is_ok() && self.secret.len() == 32 {
            return false;
        }
        self.secret = generate_random_secret_hex();
        true
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.port < 1024 {
            return Err("Порт должен быть в диапазоне 1024–65535.".to_string());
        }
        decode_secret_hex(&self.secret)?;
        parse_dc_redirects(&self.dc_redirects)?;
        Ok(())
    }
}

pub fn generate_random_secret_hex() -> String {
    let mut bytes = [0u8; 16];
    OsRng.fill_bytes(&mut bytes);
    let mut s = String::with_capacity(32);
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

pub fn build_tg_proxy_link(port: u16, secret_hex: &str) -> String {
    let clean = secret_hex.trim().to_lowercase();
    let clean = clean
        .strip_prefix("dd")
        .filter(|s| s.len() == 32)
        .unwrap_or(&clean);
    format!("tg://proxy?server=127.0.0.1&port={port}&secret=dd{clean}")
}

pub fn open_tg_proxy_link(link: &str) -> Result<(), String> {
    let trimmed = link.trim();
    if !trimmed.starts_with("tg://proxy?") {
        return Err("Недопустимая ссылка прокси Telegram.".to_string());
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        let verb: Vec<u16> = "open\0".encode_utf16().collect();
        let target: Vec<u16> = std::ffi::OsStr::new(trimmed)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();

        let res = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                target.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        if (res as isize) <= 32 {
            return Err("Не удалось открыть Telegram. Убедитесь, что Telegram Desktop установлен."
                .to_string());
        }
        return Ok(());
    }
    #[cfg(not(windows))]
    {
        Err("Открытие tg:// ссылок поддерживается только на Windows.".to_string())
    }
}

pub fn format_bytes(n: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let f = n as f64;
    if f < KB {
        format!("{n} Б")
    } else if f < MB {
        format!("{:.1} КБ", f / KB)
    } else if f < GB {
        format!("{:.1} МБ", f / MB)
    } else {
        format!("{:.2} ГБ", f / GB)
    }
}

#[derive(Default)]
pub struct TgProxyStats {
    pub active_connections: AtomicU64,
    pub total_connections: AtomicU64,
    pub ws_connections: AtomicU64,
    pub cf_connections: AtomicU64,
    pub h2_requests: AtomicU64,
    pub tcp_fallbacks: AtomicU64,
    pub bytes_up: AtomicU64,
    pub bytes_down: AtomicU64,
}

impl TgProxyStats {
    pub fn reset(&self) {
        self.active_connections.store(0, Ordering::Relaxed);
        self.total_connections.store(0, Ordering::Relaxed);
        self.ws_connections.store(0, Ordering::Relaxed);
        self.cf_connections.store(0, Ordering::Relaxed);
        self.h2_requests.store(0, Ordering::Relaxed);
        self.tcp_fallbacks.store(0, Ordering::Relaxed);
        self.bytes_up.store(0, Ordering::Relaxed);
        self.bytes_down.store(0, Ordering::Relaxed);
    }
}

#[derive(Debug, Clone)]
pub struct TgProxyStatus {
    pub state: String, // "stopped" | "starting" | "running" | "error"
    pub port: u16,
    pub link: String,
    pub error: Option<String>,
    pub active_connections: u64,
    pub total_connections: u64,
    pub ws_connections: u64,
    pub cf_connections: u64,
    pub h2_requests: u64,
    pub tcp_fallbacks: u64,
    pub bytes_up: u64,
    pub bytes_down: u64,
}

impl Default for TgProxyStatus {
    fn default() -> Self {
        Self {
            state: "stopped".to_string(),
            port: DEFAULT_PORT,
            link: String::new(),
            error: None,
            active_connections: 0,
            total_connections: 0,
            ws_connections: 0,
            cf_connections: 0,
            h2_requests: 0,
            tcp_fallbacks: 0,
            bytes_up: 0,
            bytes_down: 0,
        }
    }
}

struct ActiveServer {
    stop_tx: watch::Sender<bool>,
    task: JoinHandle<()>,
}

pub struct TgProxyManager {
    state: Mutex<(String, u16, String, Option<String>)>,
    server: Mutex<Option<ActiveServer>>,
    stats: Arc<TgProxyStats>,
    logs: Arc<Mutex<VecDeque<String>>>,
}

impl Default for TgProxyManager {
    fn default() -> Self {
        Self {
            state: Mutex::new(("stopped".to_string(), DEFAULT_PORT, String::new(), None)),
            server: Mutex::new(None),
            stats: Arc::new(TgProxyStats::default()),
            logs: Arc::new(Mutex::new(VecDeque::with_capacity(MAX_LOG_LINES))),
        }
    }
}

impl TgProxyManager {
    pub fn is_running(&self) -> bool {
        self.state.lock().unwrap().0 == "running"
    }

    pub fn status(&self) -> TgProxyStatus {
        let (state, port, link, error) = self.state.lock().unwrap().clone();
        TgProxyStatus {
            state,
            port,
            link,
            error,
            active_connections: self.stats.active_connections.load(Ordering::Relaxed),
            total_connections: self.stats.total_connections.load(Ordering::Relaxed),
            ws_connections: self.stats.ws_connections.load(Ordering::Relaxed),
            cf_connections: self.stats.cf_connections.load(Ordering::Relaxed),
            h2_requests: self.stats.h2_requests.load(Ordering::Relaxed),
            tcp_fallbacks: self.stats.tcp_fallbacks.load(Ordering::Relaxed),
            bytes_up: self.stats.bytes_up.load(Ordering::Relaxed),
            bytes_down: self.stats.bytes_down.load(Ordering::Relaxed),
        }
    }

    pub fn recent_logs(&self) -> String {
        let guard = self.logs.lock().unwrap();
        let mut out = String::new();
        for (i, line) in guard.iter().enumerate() {
            if i > 0 {
                out.push('\n');
            }
            out.push_str(line);
        }
        out
    }

    pub fn clear_logs(&self) {
        self.logs.lock().unwrap().clear();
    }

    fn append_log_to(logs: &Arc<Mutex<VecDeque<String>>>, msg: String) {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() % 86400)
            .unwrap_or(0);
        let h = secs / 3600;
        let m = (secs % 3600) / 60;
        let s = secs % 60;
        let entry = format!("[{h:02}:{m:02}:{s:02}] {msg}");
        let mut guard = logs.lock().unwrap();
        if guard.len() >= MAX_LOG_LINES {
            guard.pop_front();
        }
        guard.push_back(entry);
    }

    pub async fn start_async(
        &self,
        mut cfg: TgProxyConfig,
    ) -> TgProxyStatus {
        self.stop_async().await;

        cfg.ensure_secret();
        if let Err(err) = cfg.validate() {
            let link = build_tg_proxy_link(cfg.port, &cfg.secret);
            *self.state.lock().unwrap() = ("error".to_string(), cfg.port, link, Some(err));
            return self.status();
        }

        let secret = match decode_secret_hex(&cfg.secret) {
            Ok(s) => s,
            Err(err) => {
                let link = build_tg_proxy_link(cfg.port, &cfg.secret);
                *self.state.lock().unwrap() = ("error".to_string(), cfg.port, link, Some(err));
                return self.status();
            }
        };
        let dc_redirects = match parse_dc_redirects(&cfg.dc_redirects) {
            Ok(m) => Arc::new(m),
            Err(err) => {
                let link = build_tg_proxy_link(cfg.port, &cfg.secret);
                *self.state.lock().unwrap() = ("error".to_string(), cfg.port, link, Some(err));
                return self.status();
            }
        };

        let link = build_tg_proxy_link(cfg.port, &cfg.secret);
        let addr = format!("127.0.0.1:{}", cfg.port);
        let listener = match TcpListener::bind(&addr).await {
            Ok(l) => l,
            Err(err) => {
                let msg = format!(
                    "Не удалось занять порт {}: {err}. Возможно, порт занят другой программой.",
                    cfg.port
                );
                Self::append_log_to(&self.logs, msg.clone());
                *self.state.lock().unwrap() = ("error".to_string(), cfg.port, link, Some(msg));
                return self.status();
            }
        };

        self.stats.reset();
        let (stop_tx, mut stop_rx) = watch::channel(false);

        let user_domains = normalize_domain_list(&cfg.cf_user_domains);
        let worker_domains = Arc::new(normalize_domain_list(&cfg.cf_worker_domains));
        let has_user_cf = !user_domains.is_empty();
        let balancer = Arc::new(DcBalancer::new(if has_user_cf {
            user_domains
        } else {
            default_cfproxy_domains()
        }));
        let ws_pool = Arc::new(WsPool::default());
        let cf_conn = Arc::new(CfConnector::default());
        let tcp_backoff = Arc::new(TcpBackoff::default());
        let enable_cf = cfg.enable_cf_proxy;
        let enable_h2 = cfg.enable_h2_media;
        let stats = Arc::clone(&self.stats);
        let logs = Arc::clone(&self.logs);

        let log_fn: Arc<dyn Fn(String) + Send + Sync> = {
            let logs_c = Arc::clone(&logs);
            Arc::new(move |msg: String| {
                Self::append_log_to(&logs_c, msg);
            })
        };

        log_fn(format!(
            "TG Proxy запущен на {addr} (CF={}, H2={}, Workers={})",
            if enable_cf { "вкл" } else { "выкл" },
            if enable_h2 { "вкл" } else { "выкл" },
            worker_domains.len()
        ));

        // Предпрогрев WS-пула и автообновление пула CF-доменов в фоне.
        if !dc_redirects.is_empty() {
            let pool_warm = Arc::clone(&ws_pool);
            let redirects_warm = Arc::clone(&dc_redirects);
            tokio::spawn(async move {
                pool_warm.warmup(&redirects_warm).await;
            });
        }

        if enable_cf && !has_user_cf {
            let bal_bg = Arc::clone(&balancer);
            let mut stop_cf = stop_rx.clone();
            let log_cf = Arc::clone(&log_fn);
            tokio::spawn(async move {
                loop {
                    if let Some(remote) = fetch_remote_cfproxy_domains().await {
                        let count = remote.len();
                        bal_bg.update_domains(remote);
                        log_cf(format!("Пул CF-доменов обновлён ({count} шт.)"));
                    }
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_secs(3600)) => {}
                        _ = stop_cf.changed() => break,
                    }
                }
            });
        }

        let task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = stop_rx.changed() => {
                        if *stop_rx.borrow() {
                            break;
                        }
                    }
                    accept_res = listener.accept() => {
                        let Ok((stream, _peer)) = accept_res else {
                            continue;
                        };
                        let _ = stream.set_nodelay(true);
                        let ws_pool_c = Arc::clone(&ws_pool);
                        let cf_c = Arc::clone(&cf_conn);
                        let bal_c = Arc::clone(&balancer);
                        let tcp_c = Arc::clone(&tcp_backoff);
                        let redirects_c = Arc::clone(&dc_redirects);
                        let workers_c = Arc::clone(&worker_domains);
                        let stats_c = Arc::clone(&stats);
                        let log_c = Arc::clone(&log_fn);
                        tokio::spawn(async move {
                            handle_client(
                                stream,
                                secret,
                                enable_cf,
                                enable_h2,
                                redirects_c,
                                workers_c,
                                ws_pool_c,
                                cf_c,
                                bal_c,
                                tcp_c,
                                stats_c,
                                log_c,
                            )
                            .await;
                        });
                    }
                }
            }
            ws_pool.clear();
            cf_conn.reset();
            tcp_backoff.reset();
            log_fn("TG Proxy остановлен".to_string());
        });

        *self.server.lock().unwrap() = Some(ActiveServer { stop_tx, task });
        *self.state.lock().unwrap() = ("running".to_string(), cfg.port, link, None);
        self.status()
    }

    pub async fn stop_async(&self) -> TgProxyStatus {
        let active = self.server.lock().unwrap().take();
        if let Some(srv) = active {
            let _ = srv.stop_tx.send(true);
            let _ = tokio::time::timeout(Duration::from_secs(2), srv.task).await;
        }
        let mut st = self.state.lock().unwrap();
        st.0 = "stopped".to_string();
        st.3 = None;
        self.stats.active_connections.store(0, Ordering::Relaxed);
        drop(st);
        self.status()
    }

    pub fn stop_sync(&self) {
        let active = self.server.lock().unwrap().take();
        if let Some(srv) = active {
            let _ = srv.stop_tx.send(true);
            srv.task.abort();
        }
        let mut st = self.state.lock().unwrap();
        st.0 = "stopped".to_string();
        st.3 = None;
        self.stats.active_connections.store(0, Ordering::Relaxed);
    }
}

#[allow(clippy::too_many_arguments)]
async fn handle_client(
    stream: TcpStream,
    secret: [u8; 16],
    enable_cf: bool,
    enable_h2: bool,
    dc_redirects: Arc<std::collections::HashMap<u16, String>>,
    worker_domains: Arc<Vec<String>>,
    ws_pool: Arc<WsPool>,
    cf_conn: Arc<CfConnector>,
    balancer: Arc<DcBalancer>,
    tcp_backoff: Arc<TcpBackoff>,
    stats: Arc<TgProxyStats>,
    log_fn: Arc<dyn Fn(String) + Send + Sync>,
) {
    stats.total_connections.fetch_add(1, Ordering::Relaxed);
    stats.active_connections.fetch_add(1, Ordering::Relaxed);
    let _active_guard = ActiveConnGuard(Arc::clone(&stats));

    let (mut clt_reader, mut clt_writer) = stream.into_split();
    let mut handshake = [0u8; HANDSHAKE_LEN];
    if tokio::time::timeout(Duration::from_secs(10), clt_reader.read_exact(&mut handshake))
        .await
        .is_err()
    {
        return;
    }

    let Some(parsed) = parse_client_handshake(&handshake, &secret) else {
        log_fn("Отклонено подключение: неверный secret или протокол".to_string());
        let _ = clt_writer.shutdown().await;
        return;
    };

    let relay_init = generate_relay_init(parsed.proto_tag, parsed.dc_idx());
    let mut ctx = CryptoCtx::new(&parsed.dec_prekey_iv, &secret, &relay_init);
    let dc = parsed.dc;
    let is_media = parsed.is_media;
    let is_test_dc = parsed.is_test_dc;

    // 1. Основной маршрут: прямой WS-пул (через dc_redirects).
    if let Some(mut ws) = ws_pool.get(dc, is_media, is_test_dc, &dc_redirects).await {
        if ws.send_init(&relay_init).await.is_ok() {
            stats.ws_connections.fetch_add(1, Ordering::Relaxed);
            bridge_ws_reencrypt(
                clt_reader,
                clt_writer,
                ws,
                dc,
                is_media,
                ctx,
                Some(MsgSplitter::new(parsed.proto_tag)),
                stats,
                "WS",
                log_fn,
            )
            .await;
            return;
        }
        ws.close().await;
    }

    let fallback_ip = default_dc_ip(dc, is_test_dc);

    // 2. Пользовательский Cloudflare Worker (если задан).
    if !worker_domains.is_empty() {
        if let Some(ip) = fallback_ip {
            if let Some((mut ws, worker)) = cf_conn.connect_cf_worker(&worker_domains, ip, dc).await
            {
                if ws.send_init(&relay_init).await.is_ok() {
                    stats.cf_connections.fetch_add(1, Ordering::Relaxed);
                    log_fn(format!(
                        "DC{dc}{} -> CF Worker ({worker})",
                        if is_media { "m" } else { "" }
                    ));
                    bridge_ws_reencrypt(
                        clt_reader,
                        clt_writer,
                        ws,
                        dc,
                        is_media,
                        ctx,
                        None,
                        stats,
                        "CF Worker",
                        log_fn,
                    )
                    .await;
                    return;
                }
                ws.close().await;
            }
        }
    }

    // 3. Cloudflare Proxy (HTTP/2 для медиа, затем WS fallback).
    if enable_cf && !is_test_dc {
        if is_media && enable_h2 && cf_conn.prefers_tls() {
            if let Ok(true) = try_bridge_cf_h2(
                &mut clt_reader,
                &mut clt_writer,
                dc,
                parsed.proto_tag,
                &mut ctx,
                &balancer,
                &stats,
                log_fn.as_ref(),
            )
            .await
            {
                return;
            }
        }
        if let Some((mut ws, domain)) = cf_conn.connect_cf_ws(dc, &balancer).await {
            if ws.send_init(&relay_init).await.is_ok() {
                stats.cf_connections.fetch_add(1, Ordering::Relaxed);
                log_fn(format!(
                    "DC{dc}{} -> CF WS ({domain})",
                    if is_media { "m" } else { "" }
                ));
                bridge_ws_reencrypt(
                    clt_reader,
                    clt_writer,
                    ws,
                    dc,
                    is_media,
                    ctx,
                    Some(MsgSplitter::new(parsed.proto_tag)),
                    stats,
                    "CF WS",
                    log_fn,
                )
                .await;
                return;
            }
            ws.close().await;
        }
    }

    // 4. Резерв: прямой TCP к DC:443 с backoff.
    if let Some(ip) = fallback_ip {
        if tcp_backoff.can_try(ip, 443) {
            if let Ok(Ok(mut remote)) =
                tokio::time::timeout(Duration::from_secs(8), TcpStream::connect((ip, 443))).await
            {
                let _ = remote.set_nodelay(true);
                if remote.write_all(&relay_init).await.is_ok() {
                    tcp_backoff.record_ok(ip, 443);
                    stats.tcp_fallbacks.fetch_add(1, Ordering::Relaxed);
                    log_fn(format!(
                        "DC{dc}{} -> Direct TCP ({ip}:443)",
                        if is_media { "m" } else { "" }
                    ));
                    bridge_tcp_reencrypt(clt_reader, clt_writer, remote, ctx, stats).await;
                    return;
                }
            }
            tcp_backoff.record_fail(ip, 443);
        }
    }

    let _ = clt_writer.shutdown().await;
}

struct ActiveConnGuard(Arc<TgProxyStats>);

impl Drop for ActiveConnGuard {
    fn drop(&mut self) {
        self.0.active_connections.fetch_sub(1, Ordering::Relaxed);
    }
}
