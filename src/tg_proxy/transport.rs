//! Транспортный слой Telegram Proxy: пул WebSocket, балансировщик Cloudflare-доменов,
//! CF HTTP/2 мост для медиа, Cloudflare Worker fallback, Direct TCP fallback и двусторонние мосты.

use crate::tg_proxy::crypto::{
    encode_mtproto_reply, strip_secure_padding, ClientToTgCipher, CryptoCtx, MsgSplitter,
    TgToClientCipher, PROTO_TAG_ABRIDGED,
};
use crate::tg_proxy::ws::{RawWebSocket, WsConnectError, WsReadEvent};
use crate::tg_proxy::{format_bytes, TgProxyStats};
use rand_core::{OsRng, RngCore};
use std::collections::{HashMap, VecDeque};
use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, Semaphore};

const WS_PATH: &str = "/apiws";
const WS_PATH_TEST: &str = "/apiws_test";
const WS_POOL_MAX_PER_BUCKET: usize = 3;
const WS_POOL_MAX_AGE: Duration = Duration::from_secs(95);
const CF_TIMEOUT_COOLDOWN: Duration = Duration::from_secs(30);
const TCP_BACKOFF_INITIAL: Duration = Duration::from_secs(30);
const TCP_BACKOFF_MAX: Duration = Duration::from_secs(3600);
const CFPROXY_DOMAINS_URL: &str =
    "https://raw.githubusercontent.com/Flowseal/tg-ws-proxy/main/.github/cfproxy-domains.txt";

const CFPROXY_ENC: &[&str] = &[
    "virkgj.com",
    "vmmzovy.com",
    "mkuosckvso.com",
    "zaewayzmplad.com",
    "twdmbzcm.com",
    "awzwsldi.com",
    "clngqrflngqin.com",
    "tjacxbqtj.com",
    "bxaxtxmrw.com",
    "dmohrsgmohcrwb.com",
    "vwbmtmoi.com",
    "khgrre.com",
    "ulihssf.com",
    "tmhqsdqmfpmk.com",
    "xwuwoqbm.com",
    "orgcnunpj.com",
    "zhkuldz.com",
    "zypoljnslxa.com",
    "efabnxaowuzs.com",
    "zaftuzsftqdq.com",
];

pub fn default_dc_ip(dc: u16, is_test_dc: bool) -> Option<&'static str> {
    if is_test_dc {
        match dc {
            1 => Some("149.154.175.10"),
            2 => Some("149.154.167.40"),
            3 => Some("149.154.175.117"),
            _ => None,
        }
    } else {
        match dc {
            1 => Some("149.154.175.50"),
            2 => Some("149.154.167.51"),
            3 => Some("149.154.175.100"),
            4 => Some("149.154.167.91"),
            5 => Some("149.154.171.5"),
            203 => Some("91.105.192.100"),
            _ => None,
        }
    }
}

pub fn ws_domains(dc: u16, is_media: bool) -> Vec<String> {
    let eff = if dc == 203 { 2 } else { dc };
    if is_media {
        vec![
            format!("kws{eff}-1.web.telegram.org"),
            format!("kws{eff}.web.telegram.org"),
        ]
    } else {
        vec![format!("kws{eff}.web.telegram.org")]
    }
}

pub fn decode_cfproxy_domain(s: &str) -> String {
    let Some(prefix) = s.strip_suffix(".com") else {
        return s.to_string();
    };
    let n = prefix.chars().filter(|c| c.is_ascii_alphabetic()).count() as i32;
    let mut out = String::with_capacity(prefix.len() + 6);
    for ch in prefix.chars() {
        if ch.is_ascii_alphabetic() {
            let base = if ch.is_ascii_lowercase() { b'a' } else { b'A' } as i32;
            let shifted = (ch as i32 - base - n).rem_euclid(26) + base;
            out.push(shifted as u8 as char);
        } else {
            out.push(ch);
        }
    }
    out.push_str(".co.uk");
    out
}

pub fn default_cfproxy_domains() -> Vec<String> {
    CFPROXY_ENC.iter().map(|s| decode_cfproxy_domain(s)).collect()
}

pub fn is_valid_domain(raw: &str) -> bool {
    let s = raw.trim().to_lowercase();
    if s.is_empty() || s.len() > 253 || s.ends_with('.') || !s.contains('.') {
        return false;
    }
    let labels: Vec<&str> = s.split('.').collect();
    if labels.len() < 2 {
        return false;
    }
    for label in &labels {
        if label.is_empty()
            || label.len() > 63
            || label.starts_with('-')
            || label.ends_with('-')
            || !label
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return false;
        }
    }
    let tld = labels[labels.len() - 1];
    tld.len() >= 2 && tld.bytes().any(|b| b.is_ascii_lowercase())
}

pub fn normalize_domain_list(entries: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for raw in entries {
        for part in raw.split([',', ';', ' ', '\n', '\r']) {
            let clean = part
                .trim()
                .trim_start_matches("https://")
                .trim_start_matches("http://")
                .split('/')
                .next()
                .unwrap_or("")
                .trim()
                .to_lowercase();
            if is_valid_domain(&clean) && !out.contains(&clean) {
                out.push(clean);
            }
        }
    }
    out
}

pub fn parse_dc_redirects(entries: &[String]) -> Result<HashMap<u16, String>, String> {
    let mut map = HashMap::new();
    for raw in entries {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some((dc_s, ip_s)) = trimmed.split_once(':') else {
            return Err(format!("Некорректный формат DC:IP: «{trimmed}»"));
        };
        let dc: u16 = dc_s
            .trim()
            .parse()
            .map_err(|_| format!("Некорректный номер DC в «{trimmed}»"))?;
        if dc == 0 || dc > 500 {
            return Err(format!("Номер DC вне диапазона: {dc}"));
        }
        let ip_clean = ip_s.trim();
        let _: Ipv4Addr = ip_clean
            .parse()
            .map_err(|_| format!("Некорректный IPv4 в «{trimmed}»"))?;
        map.insert(dc, ip_clean.to_string());
    }
    Ok(map)
}

fn shuffle_slice<T>(slice: &mut [T]) {
    for i in (1..slice.len()).rev() {
        let j = (OsRng.next_u64() as usize) % (i + 1);
        slice.swap(i, j);
    }
}

/// Балансировщик доменов Cloudflare Proxy с запоминанием рабочего домена на каждый DC.
pub struct DcBalancer {
    inner: Mutex<BalancerInner>,
}

struct BalancerInner {
    domains: Vec<String>,
    dc_to_domain: HashMap<u16, String>,
}

impl DcBalancer {
    pub fn new(initial_domains: Vec<String>) -> Self {
        let domains = if initial_domains.is_empty() {
            default_cfproxy_domains()
        } else {
            initial_domains
        };
        let mut dc_to_domain = HashMap::new();
        for dc in [1u16, 2, 3, 4, 5, 203] {
            if !domains.is_empty() {
                let idx = (OsRng.next_u64() as usize) % domains.len();
                dc_to_domain.insert(dc, domains[idx].clone());
            }
        }
        Self {
            inner: Mutex::new(BalancerInner {
                domains,
                dc_to_domain,
            }),
        }
    }

    pub fn update_domains(&self, new_domains: Vec<String>) {
        if new_domains.is_empty() {
            return;
        }
        let mut inner = self.inner.lock().unwrap();
        inner.domains = new_domains;
        inner.dc_to_domain.clear();
        for dc in [1u16, 2, 3, 4, 5, 203] {
            let idx = (OsRng.next_u64() as usize) % inner.domains.len();
            let chosen = inner.domains[idx].clone();
            inner.dc_to_domain.insert(dc, chosen);
        }
    }

    pub fn set_active_domain(&self, dc: u16, domain: &str) {
        let mut inner = self.inner.lock().unwrap();
        inner.dc_to_domain.insert(dc, domain.to_string());
    }

    pub fn candidates_for_dc(&self, dc: u16) -> Vec<String> {
        let inner = self.inner.lock().unwrap();
        let current = inner.dc_to_domain.get(&dc).cloned();
        let mut rest: Vec<String> = inner
            .domains
            .iter()
            .filter(|d| current.as_deref() != Some(d.as_str()))
            .cloned()
            .collect();
        shuffle_slice(&mut rest);
        let mut out = Vec::with_capacity(rest.len() + 1);
        if let Some(c) = current {
            out.push(c);
        }
        out.extend(rest);
        out
    }
}

pub async fn fetch_remote_cfproxy_domains() -> Option<Vec<String>> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .connect_timeout(Duration::from_secs(5))
        .user_agent(concat!("ZapretUI/", env!("CARGO_PKG_VERSION")))
        .build()
        .ok()?;
    let text = client
        .get(CFPROXY_DOMAINS_URL)
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .text()
        .await
        .ok()?;
    let decoded: Vec<String> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(decode_cfproxy_domain)
        .filter(|d| is_valid_domain(d))
        .collect();
    if decoded.len() >= 3 {
        Some(decoded)
    } else {
        None
    }
}

/// Пул предпрогретых прямых WebSocket-соединений к Telegram DC.
pub struct WsPool {
    idle: Mutex<HashMap<(u16, bool, bool), VecDeque<(RawWebSocket, Instant)>>>,
    try_fronting_first: AtomicBool,
}

impl Default for WsPool {
    fn default() -> Self {
        Self {
            idle: Mutex::new(HashMap::new()),
            try_fronting_first: AtomicBool::new(false),
        }
    }
}

impl WsPool {
    pub fn clear(&self) {
        let mut map = self.idle.lock().unwrap();
        map.clear();
        self.try_fronting_first.store(false, Ordering::Relaxed);
    }

    pub async fn get(
        self: &Arc<Self>,
        dc: u16,
        is_media: bool,
        is_test_dc: bool,
        dc_redirects: &HashMap<u16, String>,
    ) -> Option<RawWebSocket> {
        let target_ip = dc_redirects.get(&dc)?.clone();
        let key = (dc, is_media, is_test_dc);
        loop {
            let candidate = {
                let mut map = self.idle.lock().unwrap();
                map.get_mut(&key).and_then(|q| q.pop_front())
            };
            let Some((ws, created)) = candidate else {
                break;
            };
            if created.elapsed() < WS_POOL_MAX_AGE {
                let pool_bg = Arc::clone(self);
                let ip_bg = target_ip.clone();
                tokio::spawn(async move {
                    pool_bg.refill_one(dc, is_media, is_test_dc, ip_bg).await;
                });
                return Some(ws);
            }
            tokio::spawn(async move {
                ws.close().await;
            });
        }

        // Если в пуле пусто — открываем напрямую и параллельно ставим прогрев в фон.
        let ws = self.connect_one(dc, is_media, is_test_dc, &target_ip).await;
        if ws.is_some() {
            let pool_bg = Arc::clone(self);
            let ip_bg = target_ip;
            tokio::spawn(async move {
                pool_bg.refill_one(dc, is_media, is_test_dc, ip_bg).await;
            });
        }
        ws
    }

    pub async fn warmup(self: &Arc<Self>, dc_redirects: &HashMap<u16, String>) {
        for (&dc, ip) in dc_redirects {
            for is_media in [false, true] {
                let pool = Arc::clone(self);
                let ip_clone = ip.clone();
                tokio::spawn(async move {
                    pool.refill_one(dc, is_media, false, ip_clone).await;
                });
            }
        }
    }

    async fn refill_one(&self, dc: u16, is_media: bool, is_test_dc: bool, target_ip: String) {
        let key = (dc, is_media, is_test_dc);
        {
            let map = self.idle.lock().unwrap();
            if map
                .get(&key)
                .map(|q| q.len() >= WS_POOL_MAX_PER_BUCKET)
                .unwrap_or(false)
            {
                return;
            }
        }
        if let Some(ws) = self.connect_one(dc, is_media, is_test_dc, &target_ip).await {
            let mut map = self.idle.lock().unwrap();
            let q = map.entry(key).or_default();
            if q.len() < WS_POOL_MAX_PER_BUCKET {
                q.push_back((ws, Instant::now()));
            }
        }
    }

    async fn connect_one(
        &self,
        dc: u16,
        is_media: bool,
        is_test_dc: bool,
        target_ip: &str,
    ) -> Option<RawWebSocket> {
        let domains = ws_domains(dc, is_media);
        let path = if is_test_dc { WS_PATH_TEST } else { WS_PATH };
        let front_first = self.try_fronting_first.load(Ordering::Relaxed);
        let modes = if front_first {
            [true, false]
        } else {
            [false, true]
        };

        for domain in &domains {
            for fronted in modes {
                let sni = if fronted { Some("sprinthost.ru") } else { None };
                let timeout = if fronted {
                    Duration::from_secs(7)
                } else {
                    Duration::from_secs(8)
                };
                if let Ok(ws) =
                    RawWebSocket::connect(target_ip, domain, path, sni, true, timeout).await
                {
                    self.try_fronting_first.store(fronted, Ordering::Relaxed);
                    return Some(ws);
                }
            }
        }
        None
    }
}

/// Управление таймаутами/выбором TLS vs HTTP для CF Proxy WebSocket.
pub struct CfConnector {
    cooldowns: Mutex<HashMap<(String, bool), Instant>>,
    tls_ok: AtomicU64,
    no_tls_ok: AtomicU64,
}

impl Default for CfConnector {
    fn default() -> Self {
        Self {
            cooldowns: Mutex::new(HashMap::new()),
            tls_ok: AtomicU64::new(0),
            no_tls_ok: AtomicU64::new(0),
        }
    }
}

impl CfConnector {
    pub fn reset(&self) {
        self.cooldowns.lock().unwrap().clear();
        self.tls_ok.store(0, Ordering::Relaxed);
        self.no_tls_ok.store(0, Ordering::Relaxed);
    }

    pub fn prefers_tls(&self) -> bool {
        self.tls_ok.load(Ordering::Relaxed) >= self.no_tls_ok.load(Ordering::Relaxed)
    }

    pub async fn connect_cf_ws(
        &self,
        dc: u16,
        balancer: &DcBalancer,
    ) -> Option<(RawWebSocket, String)> {
        let mut candidates = balancer.candidates_for_dc(dc);
        if candidates.is_empty() {
            return None;
        }
        let single = candidates.len() == 1;
        if single {
            candidates.push(candidates[0].clone());
        }

        let tls_first = self.prefers_tls();
        let mut timeouts = 0usize;
        let timeout_steps = [3u64, 3, 5, 5, 10];

        for (idx, base_domain) in candidates.iter().enumerate() {
            let mut use_tls = if timeouts % 2 == 0 {
                tls_first
            } else {
                !tls_first
            };
            if single && idx == 1 && timeouts == 0 {
                use_tls = !tls_first;
            }
            let key = (base_domain.clone(), use_tls);
            {
                let mut map = self.cooldowns.lock().unwrap();
                if let Some(&until) = map.get(&key) {
                    if Instant::now() < until {
                        continue;
                    }
                    map.remove(&key);
                }
            }

            let host = format!("kws{dc}.{base_domain}");
            let attempt_timeout = Duration::from_secs(timeout_steps[timeouts.min(4)]);
            match RawWebSocket::connect(&host, &host, WS_PATH, None, use_tls, attempt_timeout).await
            {
                Ok(ws) => {
                    if use_tls {
                        self.tls_ok.fetch_add(1, Ordering::Relaxed);
                    } else {
                        self.no_tls_ok.fetch_add(1, Ordering::Relaxed);
                    }
                    balancer.set_active_domain(dc, base_domain);
                    return Some((ws, base_domain.clone()));
                }
                Err(WsConnectError::Timeout) => {
                    self.cooldowns
                        .lock()
                        .unwrap()
                        .insert(key, Instant::now() + CF_TIMEOUT_COOLDOWN);
                    timeouts += 1;
                    if timeouts >= timeout_steps.len() {
                        break;
                    }
                }
                Err(_) => {
                    if single {
                        break;
                    }
                }
            }
        }
        None
    }

    pub async fn connect_cf_worker(
        &self,
        worker_domains: &[String],
        fallback_dst: &str,
        dc: u16,
    ) -> Option<(RawWebSocket, String)> {
        let mut domains = worker_domains.to_vec();
        if domains.is_empty() {
            return None;
        }
        shuffle_slice(&mut domains);
        let path = format!("/apiws?dst={fallback_dst}&dc={dc}");
        for domain in domains {
            for secure in [true, false] {
                match RawWebSocket::connect(
                    &domain,
                    &domain,
                    &path,
                    None,
                    secure,
                    Duration::from_secs(8),
                )
                .await
                {
                    Ok(ws) => return Some((ws, domain)),
                    Err(WsConnectError::Timeout) => continue,
                    Err(_) => break,
                }
            }
        }
        None
    }
}

/// Экспоненциальный backoff для Direct TCP fallback.
#[derive(Default)]
pub struct TcpBackoff {
    state: Mutex<HashMap<(String, u16), (u32, Instant)>>,
}

impl TcpBackoff {
    pub fn reset(&self) {
        self.state.lock().unwrap().clear();
    }

    pub fn can_try(&self, ip: &str, port: u16) -> bool {
        let map = self.state.lock().unwrap();
        map.get(&(ip.to_string(), port))
            .map(|(_, until)| Instant::now() >= *until)
            .unwrap_or(true)
    }

    pub fn record_ok(&self, ip: &str, port: u16) {
        self.state.lock().unwrap().remove(&(ip.to_string(), port));
    }

    pub fn record_fail(&self, ip: &str, port: u16) {
        let mut map = self.state.lock().unwrap();
        let key = (ip.to_string(), port);
        let fails = map.get(&key).map(|(f, _)| *f + 1).unwrap_or(1);
        let mult = 1u64 << (fails - 1).min(7);
        let delay = Duration::from_secs(
            (TCP_BACKOFF_INITIAL.as_secs() * mult).min(TCP_BACKOFF_MAX.as_secs()),
        );
        map.insert(key, (fails, Instant::now() + delay));
    }
}

/// HTTP/2 мост для загрузки медиа через Cloudflare Proxy (`/api`).
/// Возвращает `Ok(true)`, если соединение было обслужено через H2, иначе `Ok(false)` для fallback.
#[allow(clippy::too_many_arguments)]
pub async fn try_bridge_cf_h2(
    clt_reader: &mut OwnedReadHalf,
    clt_writer: &mut OwnedWriteHalf,
    dc: u16,
    proto_tag: [u8; 4],
    ctx: &mut CryptoCtx,
    balancer: &DcBalancer,
    stats: &Arc<TgProxyStats>,
    log_fn: &(dyn Fn(String) + Send + Sync),
) -> Result<bool, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(65))
        .connect_timeout(Duration::from_secs(8))
        .build()
        .map_err(|e| format!("H2 client: {e}"))?;

    let candidates = balancer.candidates_for_dc(dc);
    let mut selected_host: Option<(String, String)> = None;
    for base in candidates.into_iter().take(4) {
        let host = format!("kws{dc}.{base}");
        let url = format!("https://{host}/api");
        let Ok(resp) = tokio::time::timeout(Duration::from_secs(4), client.head(&url).send()).await
        else {
            continue;
        };
        if let Ok(r) = resp {
            let code = r.status().as_u16();
            if r.version() == reqwest::Version::HTTP_2
                && ((200..300).contains(&code) || code == 405 || code == 501)
            {
                selected_host = Some((base, url));
                break;
            }
        }
    }

    let Some((base_domain, api_url)) = selected_host else {
        return Ok(false);
    };

    balancer.set_active_domain(dc, &base_domain);
    stats.cf_connections.fetch_add(1, Ordering::Relaxed);
    log_fn(format!("DC{dc}m -> CF HTTP/2 ({base_domain})"));

    let (tx_reply, mut rx_reply) = mpsc::channel::<Result<Vec<u8>, i32>>(16);
    let sem = Arc::new(Semaphore::new(8));
    let mut clt_dec = std::mem::replace(
        &mut ctx.clt_dec,
        // Временный фиктивный cipher после передачи clt_dec в upload-задачу;
        // вызывается только при Ok(true), когда управление больше не возвращается к ctx.
        ctx.tg_dec.clone(),
    );
    let mut clt_enc = ctx.clt_enc.clone();
    let stats_up = Arc::clone(stats);
    let stats_down = Arc::clone(stats);

    let upload_loop = async {
        loop {
            let pkt = match read_native_mtproto_packet(clt_reader, &mut clt_dec, proto_tag).await {
                Ok(p) => p,
                Err(_) => break,
            };
            stats_up
                .bytes_up
                .fetch_add(pkt.len() as u64, Ordering::Relaxed);
            let Ok(permit) = Arc::clone(&sem).acquire_owned().await else {
                break;
            };
            let client_c = client.clone();
            let url_c = api_url.clone();
            let tx_c = tx_reply.clone();
            let stats_c = Arc::clone(&stats_down);
            tokio::spawn(async move {
                let _permit = permit;
                stats_c.h2_requests.fetch_add(1, Ordering::Relaxed);
                let resp = client_c
                    .post(&url_c)
                    .header("content-type", "application/octet-stream")
                    .header("accept-encoding", "identity")
                    .body(pkt)
                    .send()
                    .await;
                let Ok(r) = resp else {
                    return;
                };
                let code = r.status().as_u16();
                if matches!(code, 403 | 404 | 429 | 444) {
                    let _ = tx_c.send(Err(-(code as i32))).await;
                    return;
                }
                if code != 200 {
                    return;
                }
                if r.headers()
                    .get("content-type")
                    .and_then(|v| v.to_str().ok())
                    .map(|ct| ct.to_lowercase().contains("text/html"))
                    .unwrap_or(false)
                {
                    return;
                }
                let Ok(bytes) = r.bytes().await else {
                    return;
                };
                if bytes.is_empty() || bytes.len() % 4 != 0 {
                    return;
                }
                if bytes.len() == 4 {
                    let err_code = i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
                    if err_code < 0 {
                        let _ = tx_c.send(Err(err_code)).await;
                        return;
                    }
                }
                stats_c
                    .bytes_down
                    .fetch_add(bytes.len() as u64, Ordering::Relaxed);
                let _ = tx_c.send(Ok(bytes.to_vec())).await;
            });
        }
        drop(tx_reply);
    };

    let download_loop = async {
        while let Some(item) = rx_reply.recv().await {
            match item {
                Ok(body) => {
                    if let Ok(mut encoded) = encode_mtproto_reply(&body, proto_tag) {
                        use ctr::cipher::StreamCipher;
                        clt_enc.apply_keystream(&mut encoded);
                        if clt_writer.write_all(&encoded).await.is_err() {
                            break;
                        }
                    }
                }
                Err(code) => {
                    let mut err_buf = code.to_le_bytes().to_vec();
                    use ctr::cipher::StreamCipher;
                    clt_enc.apply_keystream(&mut err_buf);
                    let _ = clt_writer.write_all(&err_buf).await;
                    break;
                }
            }
        }
    };

    tokio::select! {
        _ = upload_loop => {}
        _ = download_loop => {}
    }

    let _ = clt_writer.shutdown().await;
    Ok(true)
}

async fn read_native_mtproto_packet(
    reader: &mut OwnedReadHalf,
    clt_dec: &mut impl ctr::cipher::StreamCipher,
    proto_tag: [u8; 4],
) -> Result<Vec<u8>, String> {
    let length = if proto_tag == PROTO_TAG_ABRIDGED {
        let mut first = [0u8; 1];
        reader
            .read_exact(&mut first)
            .await
            .map_err(|e| format!("H2 read len1: {e}"))?;
        clt_dec.apply_keystream(&mut first);
        let words = first[0] & 0x7F;
        let words_usize = if words == 0x7F {
            let mut ext = [0u8; 3];
            reader
                .read_exact(&mut ext)
                .await
                .map_err(|e| format!("H2 read len3: {e}"))?;
            clt_dec.apply_keystream(&mut ext);
            u32::from_le_bytes([ext[0], ext[1], ext[2], 0]) as usize
        } else {
            words as usize
        };
        words_usize * 4
    } else {
        let mut hdr = [0u8; 4];
        reader
            .read_exact(&mut hdr)
            .await
            .map_err(|e| format!("H2 read len4: {e}"))?;
        clt_dec.apply_keystream(&mut hdr);
        (u32::from_le_bytes(hdr) & 0x7FFF_FFFF) as usize
    };

    if !(24..=4 * 1024 * 1024 + 256).contains(&length) {
        return Err(format!("H2 недопустимая длина пакета: {length}"));
    }
    let mut body = vec![0u8; length];
    reader
        .read_exact(&mut body)
        .await
        .map_err(|e| format!("H2 read body: {e}"))?;
    clt_dec.apply_keystream(&mut body);
    strip_secure_padding(body, proto_tag)
}

/// Двусторонний перешифровывающий мост `TCP (Telegram Desktop) <-> WebSocket (Telegram / CF)`.
#[allow(clippy::too_many_arguments)]
pub async fn bridge_ws_reencrypt(
    mut clt_reader: OwnedReadHalf,
    mut clt_writer: OwnedWriteHalf,
    ws: RawWebSocket,
    dc: u16,
    is_media: bool,
    ctx: CryptoCtx,
    mut splitter: Option<MsgSplitter>,
    stats: Arc<TgProxyStats>,
    route_label: &'static str,
    log_fn: Arc<dyn Fn(String) + Send + Sync>,
) {
    let started = Instant::now();
    let (mut ws_reader, mut ws_writer) = ws.into_split();
    let (mut up_cipher, mut down_cipher): (ClientToTgCipher, TgToClientCipher) = ctx.into_halves();
    let (pong_tx, mut pong_rx) = mpsc::channel::<Vec<u8>>(4);
    let (close_tx, mut close_rx) = mpsc::channel::<Vec<u8>>(1);

    let stats_up = Arc::clone(&stats);
    let stats_down = Arc::clone(&stats);

    let up_bytes = Arc::new(AtomicU64::new(0));
    let down_bytes = Arc::new(AtomicU64::new(0));
    let up_b_c = Arc::clone(&up_bytes);
    let down_b_c = Arc::clone(&down_bytes);

    let tcp_to_ws = async {
        let mut buf = vec![0u8; 65536];
        loop {
            tokio::select! {
                Some(ping_data) = pong_rx.recv() => {
                    if ws_writer.send_pong(&ping_data).await.is_err() {
                        break;
                    }
                }
                Some(close_code) = close_rx.recv() => {
                    ws_writer.close_gracefully(&close_code).await;
                    break;
                }
                read_res = clt_reader.read(&mut buf) => {
                    match read_res {
                        Ok(0) => {
                            if let Some(ref mut sp) = splitter {
                                if let Some(tail) = sp.flush() {
                                    let _ = ws_writer.send_binary(&tail).await;
                                }
                            }
                            ws_writer.close_gracefully(&[]).await;
                            break;
                        }
                        Ok(n) => {
                            let plain = &mut buf[..n];
                            up_cipher.decrypt_client(plain);
                            let plain_copy = if splitter.is_some() {
                                Some(plain.to_vec())
                            } else {
                                None
                            };
                            up_cipher.encrypt_tg(plain);

                            stats_up.bytes_up.fetch_add(n as u64, Ordering::Relaxed);
                            up_b_c.fetch_add(n as u64, Ordering::Relaxed);

                            let send_res = if let (Some(ref mut sp), Some(ref p_copy)) = (&mut splitter, &plain_copy) {
                                let parts = sp.split(plain, p_copy);
                                if parts.is_empty() {
                                    Ok(())
                                } else if parts.len() == 1 {
                                    ws_writer.send_binary(&parts[0]).await
                                } else {
                                    ws_writer.send_batch(&parts).await
                                }
                            } else {
                                ws_writer.send_binary(plain).await
                            };
                            if send_res.is_err() {
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }
            }
        }
    };

    let ws_to_tcp = async {
        loop {
            match ws_reader.recv_event().await {
                Ok(Some(WsReadEvent::Binary(mut data))) => {
                    let n = data.len() as u64;
                    stats_down.bytes_down.fetch_add(n, Ordering::Relaxed);
                    down_b_c.fetch_add(n, Ordering::Relaxed);
                    down_cipher.decrypt_tg(&mut data);
                    down_cipher.encrypt_client(&mut data);
                    if clt_writer.write_all(&data).await.is_err() {
                        break;
                    }
                }
                Ok(Some(WsReadEvent::Ping(p))) => {
                    let _ = pong_tx.try_send(p);
                }
                Ok(Some(WsReadEvent::Close(code))) => {
                    let _ = close_tx.try_send(code);
                    break;
                }
                Ok(None) | Err(_) => break,
            }
        }
        let _ = clt_writer.shutdown().await;
    };

    tokio::select! {
        _ = tcp_to_ws => {}
        _ = ws_to_tcp => {}
    }

    let dc_tag = if is_media {
        format!("DC{dc}m")
    } else {
        format!("DC{dc}")
    };
    log_fn(format!(
        "{dc_tag} [{route_label}] закрыто: ^ {} / v {} ({:.1} с)",
        format_bytes(up_bytes.load(Ordering::Relaxed)),
        format_bytes(down_bytes.load(Ordering::Relaxed)),
        started.elapsed().as_secs_f32()
    ));
}

/// Двусторонний перешифровывающий мост `TCP (Telegram Desktop) <-> Direct TCP (Telegram DC)`.
pub async fn bridge_tcp_reencrypt(
    mut clt_reader: OwnedReadHalf,
    mut clt_writer: OwnedWriteHalf,
    remote: TcpStream,
    ctx: CryptoCtx,
    stats: Arc<TgProxyStats>,
) {
    let (mut rem_reader, mut rem_writer) = remote.into_split();
    let (mut up_cipher, mut down_cipher) = ctx.into_halves();
    let stats_up = Arc::clone(&stats);
    let stats_down = Arc::clone(&stats);

    let up_task = async {
        let mut buf = vec![0u8; 65536];
        loop {
            match clt_reader.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let slice = &mut buf[..n];
                    up_cipher.decrypt_client(slice);
                    up_cipher.encrypt_tg(slice);
                    stats_up.bytes_up.fetch_add(n as u64, Ordering::Relaxed);
                    if rem_writer.write_all(slice).await.is_err() {
                        break;
                    }
                }
            }
        }
        let _ = rem_writer.shutdown().await;
    };

    let down_task = async {
        let mut buf = vec![0u8; 65536];
        loop {
            match rem_reader.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let slice = &mut buf[..n];
                    down_cipher.decrypt_tg(slice);
                    down_cipher.encrypt_client(slice);
                    stats_down.bytes_down.fetch_add(n as u64, Ordering::Relaxed);
                    if clt_writer.write_all(slice).await.is_err() {
                        break;
                    }
                }
            }
        }
        let _ = clt_writer.shutdown().await;
    };

    tokio::select! {
        _ = up_task => {}
        _ = down_task => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_cfproxy_domains_and_validates_entries() {
        let domains = default_cfproxy_domains();
        assert_eq!(domains.len(), 20);
        for d in &domains {
            assert!(d.ends_with(".co.uk"), "unexpected domain: {d}");
            assert!(is_valid_domain(d), "invalid domain: {d}");
        }
        assert!(is_valid_domain("my-worker.user.workers.dev"));
        assert!(!is_valid_domain("localhost"));
        assert!(!is_valid_domain("-bad.com"));
        assert!(!is_valid_domain("bad-.com"));

        let normalized = normalize_domain_list(&[
            "https://Example.COM/path, my-worker.workers.dev; invalid".to_string(),
        ]);
        assert_eq!(normalized, vec!["example.com", "my-worker.workers.dev"]);
    }

    #[test]
    fn parses_dc_ip_redirects_valid_and_invalid() {
        let ok = parse_dc_redirects(&[
            "2:149.154.167.220".to_string(),
            "4:149.154.167.220".to_string(),
        ])
        .unwrap();
        assert_eq!(ok.get(&2).map(String::as_str), Some("149.154.167.220"));
        assert_eq!(ok.get(&4).map(String::as_str), Some("149.154.167.220"));

        assert!(parse_dc_redirects(&["bad".to_string()]).is_err());
        assert!(parse_dc_redirects(&["0:149.154.167.220".to_string()]).is_err());
        assert!(parse_dc_redirects(&["2:999.1.1.1".to_string()]).is_err());
    }
}
