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
use tokio::sync::{mpsc, watch, Semaphore};

/// Ожидает сигнала остановки сервера (`*stop_rx == true`) или закрытия канала.
pub async fn wait_for_stop(stop_rx: &mut watch::Receiver<bool>) {
    if *stop_rx.borrow() {
        return;
    }
    while stop_rx.changed().await.is_ok() {
        if *stop_rx.borrow() {
            return;
        }
    }
}

const WS_PATH: &str = "/apiws";
const WS_PATH_TEST: &str = "/apiws_test";
const WS_POOL_MAX_PER_BUCKET: usize = 3;
const WS_POOL_MAX_AGE: Duration = Duration::from_secs(95);
const WS_FAIL_BACKOFF_INITIAL: Duration = Duration::from_secs(15);
const WS_FAIL_BACKOFF_MAX: Duration = Duration::from_secs(120);
const CF_TIMEOUT_COOLDOWN: Duration = Duration::from_secs(30);
const TCP_BACKOFF_INITIAL: Duration = Duration::from_secs(30);
const TCP_BACKOFF_MAX: Duration = Duration::from_secs(3600);
const CFPROXY_DOMAINS_URL: &str =
    "https://raw.githubusercontent.com/Flowseal/tg-ws-proxy/main/.github/cfproxy-domains.txt";

/// Готовый JS-код Cloudflare Worker (MIT, на базе Flowseal/tg-ws-proxy) с ограничением
/// назначения официальными IPv4-префиксами Telegram DC (защита от использования как open relay).
pub const CF_WORKER_JS: &str = r#"import { connect } from "cloudflare:sockets";

function isTelegramDcIp(ip) {
  if (typeof ip !== "string") return false;
  const parts = ip.split(".");
  if (
    parts.length !== 4 ||
    !parts.every(
      (p) => /^(0|[1-9]\d{0,2})$/.test(p) && Number(p) <= 255
    )
  ) {
    return false;
  }
  return (
    ip.startsWith("149.154.") ||
    ip.startsWith("91.105.192.") ||
    ip.startsWith("91.108.")
  );
}

function toBytes(data) {
  if (data instanceof ArrayBuffer) {
    return new Uint8Array(data);
  }
  if (typeof data === "string") {
    return new TextEncoder().encode(data);
  }
  if (data && typeof data.arrayBuffer === "function") {
    return data.arrayBuffer().then((ab) => new Uint8Array(ab));
  }
  return new Uint8Array();
}

export default {
  async fetch(request) {
    const up = (request.headers.get("Upgrade") || "").toLowerCase();
    if (up !== "websocket") {
      return new Response("Expected websocket", { status: 426 });
    }
    const url = new URL(request.url);
    if (url.pathname !== "/apiws") {
      return new Response("Not found", { status: 404 });
    }
    const dst = url.searchParams.get("dst") || "";
    if (!isTelegramDcIp(dst)) {
      return new Response("Forbidden destination", { status: 403 });
    }
    const pair = new WebSocketPair();
    const client = pair[0];
    const server = pair[1];
    server.accept();

    const socket = connect({ hostname: dst, port: 443 });
    const tcpReader = socket.readable.getReader();
    const tcpWriter = socket.writable.getWriter();

    server.addEventListener("message", async (event) => {
      try {
        await tcpWriter.write(await toBytes(event.data));
      } catch {
        try { server.close(1011, "tcp write failed"); } catch {}
      }
    });

    server.addEventListener("close", async () => {
      try { await tcpWriter.close(); } catch {}
      try { socket.close(); } catch {}
    });

    (async () => {
      try {
        while (true) {
          const { value, done } = await tcpReader.read();
          if (done) break;
          if (value) server.send(value);
        }
      } catch {
      } finally {
        try { server.close(); } catch {}
        try { tcpReader.releaseLock(); } catch {}
        try { socket.close(); } catch {}
      }
    })();

    return new Response(null, { status: 101, webSocket: client });
  },
};"#;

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

pub fn parse_domain_list_strict(raw: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for token in raw.split([',', ';', ' ', '\n', '\r', '\t']) {
        let trimmed = token.trim();
        if trimmed.is_empty() {
            continue;
        }
        let clean = trimmed
            .trim_start_matches("https://")
            .trim_start_matches("http://")
            .split('/')
            .next()
            .unwrap_or("")
            .trim()
            .to_lowercase();
        if !is_valid_domain(&clean) {
            return Err(format!("Некорректный домен: «{trimmed}»"));
        }
        if !out.contains(&clean) {
            out.push(clean);
        }
    }
    Ok(out)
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
    let url = format!("{CFPROXY_DOMAINS_URL}?{:08x}", OsRng.next_u32());
    let text = client
        .get(&url)
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .text()
        .await
        .ok()?;
    let mut decoded = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let d = decode_cfproxy_domain(trimmed);
        if is_valid_domain(&d) && !decoded.contains(&d) {
            decoded.push(d);
        }
    }
    if decoded.len() >= 3 {
        Some(decoded)
    } else {
        None
    }
}

/// Пул предпрогретых прямых WebSocket-соединений к Telegram DC.
pub struct WsPool {
    idle: Mutex<HashMap<(u16, bool, bool), VecDeque<(RawWebSocket, Instant)>>>,
    in_flight: Arc<Mutex<HashMap<(u16, bool, bool), usize>>>,
    fail_backoff: Mutex<HashMap<(u16, bool, bool), (u32, Instant)>>,
    try_fronting_first: AtomicBool,
}

struct InFlightGuard {
    map: Arc<Mutex<HashMap<(u16, bool, bool), usize>>>,
    key: (u16, bool, bool),
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        let mut map = self.map.lock().unwrap();
        if let Some(count) = map.get_mut(&self.key) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                map.remove(&self.key);
            }
        }
    }
}

impl Default for WsPool {
    fn default() -> Self {
        Self {
            idle: Mutex::new(HashMap::new()),
            in_flight: Arc::new(Mutex::new(HashMap::new())),
            fail_backoff: Mutex::new(HashMap::new()),
            try_fronting_first: AtomicBool::new(false),
        }
    }
}

impl WsPool {
    pub fn clear(&self) {
        let drained: Vec<RawWebSocket> = {
            let mut map = self.idle.lock().unwrap();
            let list = map
                .drain()
                .flat_map(|(_, q)| q.into_iter().map(|(ws, _)| ws))
                .collect();
            self.fail_backoff.lock().unwrap().clear();
            self.try_fronting_first.store(false, Ordering::Relaxed);
            list
        };
        for ws in drained {
            tokio::spawn(async move {
                ws.close().await;
            });
        }
    }

    fn is_in_backoff(&self, key: (u16, bool, bool)) -> bool {
        let mut map = self.fail_backoff.lock().unwrap();
        if let Some(&(_, until)) = map.get(&key) {
            if Instant::now() < until {
                return true;
            }
            map.remove(&key);
        }
        false
    }

    fn record_connect_ok(&self, key: (u16, bool, bool)) {
        self.fail_backoff.lock().unwrap().remove(&key);
    }

    fn record_connect_fail(&self, key: (u16, bool, bool)) {
        let mut map = self.fail_backoff.lock().unwrap();
        let fails = map.get(&key).map(|(f, _)| *f + 1).unwrap_or(1);
        let mult = 1u64 << (fails - 1).min(4);
        let delay = Duration::from_secs(
            (WS_FAIL_BACKOFF_INITIAL.as_secs() * mult).min(WS_FAIL_BACKOFF_MAX.as_secs()),
        );
        map.insert(key, (fails, Instant::now() + delay));
    }

    pub async fn get(
        self: &Arc<Self>,
        dc: u16,
        is_media: bool,
        is_test_dc: bool,
        dc_redirects: &HashMap<u16, String>,
        stop_rx: watch::Receiver<bool>,
    ) -> Option<RawWebSocket> {
        if *stop_rx.borrow() {
            return None;
        }
        let target_ip = dc_redirects.get(&dc)?.clone();
        let key = (dc, is_media, is_test_dc);
        loop {
            if *stop_rx.borrow() {
                return None;
            }
            let candidate = {
                let mut map = self.idle.lock().unwrap();
                map.get_mut(&key).and_then(|q| q.pop_front())
            };
            let Some((ws, created)) = candidate else {
                break;
            };
            if *stop_rx.borrow() {
                ws.close().await;
                return None;
            }
            if created.elapsed() < WS_POOL_MAX_AGE && ws.is_alive().await {
                let pool_bg = Arc::clone(self);
                let ip_bg = target_ip.clone();
                let stop_bg = stop_rx.clone();
                tokio::spawn(async move {
                    pool_bg
                        .refill_one(dc, is_media, is_test_dc, ip_bg, stop_bg)
                        .await;
                });
                return Some(ws);
            }
            tokio::spawn(async move {
                ws.close().await;
            });
        }

        if *stop_rx.borrow() || self.is_in_backoff(key) {
            return None;
        }
        // Если в пуле пусто — открываем напрямую и параллельно ставим прогрев в фон.
        let mut stop_rx_conn = stop_rx.clone();
        let ws = tokio::select! {
            biased;
            _ = wait_for_stop(&mut stop_rx_conn) => None,
            res = self.connect_one(dc, is_media, is_test_dc, &target_ip, stop_rx.clone()) => res,
        };
        if let Some(socket) = ws {
            self.record_connect_ok(key);
            if *stop_rx.borrow() {
                socket.close().await;
                return None;
            }
            let pool_bg = Arc::clone(self);
            let ip_bg = target_ip;
            let stop_bg = stop_rx;
            tokio::spawn(async move {
                pool_bg
                    .refill_one(dc, is_media, is_test_dc, ip_bg, stop_bg)
                    .await;
            });
            return Some(socket);
        }
        if !*stop_rx.borrow() {
            self.record_connect_fail(key);
        }
        None
    }

    pub async fn warmup(
        self: &Arc<Self>,
        dc_redirects: &HashMap<u16, String>,
        stop_rx: watch::Receiver<bool>,
    ) {
        if *stop_rx.borrow() {
            return;
        }
        for (&dc, ip) in dc_redirects {
            for is_media in [false, true] {
                let pool = Arc::clone(self);
                let ip_clone = ip.clone();
                let stop_clone = stop_rx.clone();
                tokio::spawn(async move {
                    pool.refill_one(dc, is_media, false, ip_clone, stop_clone)
                        .await;
                });
            }
        }
    }

    async fn refill_one(
        &self,
        dc: u16,
        is_media: bool,
        is_test_dc: bool,
        target_ip: String,
        stop_rx: watch::Receiver<bool>,
    ) {
        let key = (dc, is_media, is_test_dc);
        if *stop_rx.borrow() || self.is_in_backoff(key) {
            return;
        }
        let _guard = {
            let idle_len = self
                .idle
                .lock()
                .unwrap()
                .get(&key)
                .map(VecDeque::len)
                .unwrap_or(0);
            let mut inflight = self.in_flight.lock().unwrap();
            let inflight_len = inflight.get(&key).copied().unwrap_or(0);
            if idle_len + inflight_len >= WS_POOL_MAX_PER_BUCKET {
                return;
            }
            *inflight.entry(key).or_insert(0) += 1;
            InFlightGuard {
                map: Arc::clone(&self.in_flight),
                key,
            }
        };

        let mut stop_rx_conn = stop_rx.clone();
        let ws = tokio::select! {
            biased;
            _ = wait_for_stop(&mut stop_rx_conn) => None,
            res = self.connect_one(dc, is_media, is_test_dc, &target_ip, stop_rx.clone()) => res,
        };
        if let Some(ws) = ws {
            self.record_connect_ok(key);
            if *stop_rx.borrow() {
                ws.close().await;
                return;
            }
            let overflow_ws = {
                let mut map = self.idle.lock().unwrap();
                let q = map.entry(key).or_default();
                if q.len() < WS_POOL_MAX_PER_BUCKET {
                    q.push_back((ws, Instant::now()));
                    None
                } else {
                    Some(ws)
                }
            };
            if let Some(extra) = overflow_ws {
                extra.close().await;
            }
        } else if !*stop_rx.borrow() {
            self.record_connect_fail(key);
        }
    }

    async fn connect_one(
        &self,
        dc: u16,
        is_media: bool,
        is_test_dc: bool,
        target_ip: &str,
        mut stop_rx: watch::Receiver<bool>,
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
                if *stop_rx.borrow() {
                    return None;
                }
                let sni = if fronted { Some("sprinthost.ru") } else { None };
                let timeout = if fronted {
                    Duration::from_secs(7)
                } else {
                    Duration::from_secs(8)
                };
                let conn_res = tokio::select! {
                    biased;
                    _ = wait_for_stop(&mut stop_rx) => return None,
                    res = RawWebSocket::connect(target_ip, domain, path, sni, true, timeout) => res,
                };
                if let Ok(ws) = conn_res {
                    self.try_fronting_first.store(fronted, Ordering::Relaxed);
                    return Some(ws);
                }
            }
        }
        None
    }
}

/// Управление таймаутами/выбором TLS vs HTTP для CF Proxy WebSocket и общим HTTP/2-клиентом.
pub struct CfConnector {
    cooldowns: Mutex<HashMap<(String, bool), Instant>>,
    h2_failed_until: Mutex<HashMap<String, Instant>>,
    h2_client: reqwest::Client,
    tls_ok: AtomicU64,
    no_tls_ok: AtomicU64,
}

impl Default for CfConnector {
    fn default() -> Self {
        let h2_client = reqwest::Client::builder()
            .timeout(Duration::from_secs(65))
            .connect_timeout(Duration::from_secs(8))
            .build()
            .expect("failed to build shared HTTP/2 client");
        Self {
            cooldowns: Mutex::new(HashMap::new()),
            h2_failed_until: Mutex::new(HashMap::new()),
            h2_client,
            tls_ok: AtomicU64::new(0),
            no_tls_ok: AtomicU64::new(0),
        }
    }
}

impl CfConnector {
    pub fn reset(&self) {
        self.cooldowns.lock().unwrap().clear();
        self.h2_failed_until.lock().unwrap().clear();
        self.tls_ok.store(0, Ordering::Relaxed);
        self.no_tls_ok.store(0, Ordering::Relaxed);
    }

    pub fn h2_client(&self) -> &reqwest::Client {
        &self.h2_client
    }

    pub fn is_tls_in_cooldown(&self, base_domain: &str) -> bool {
        let map = self.cooldowns.lock().unwrap();
        map.get(&(base_domain.to_string(), true))
            .map(|&until| Instant::now() < until)
            .unwrap_or(false)
    }

    pub fn is_h2_in_cooldown(&self, host: &str) -> bool {
        let mut map = self.h2_failed_until.lock().unwrap();
        if let Some(&until) = map.get(host) {
            if Instant::now() < until {
                return true;
            }
            map.remove(host);
        }
        false
    }

    pub fn mark_h2_failed(&self, host: &str) {
        let now = Instant::now();
        let mut map = self.h2_failed_until.lock().unwrap();
        map.retain(|_, &mut until| until > now);
        map.insert(host.to_string(), now + CF_TIMEOUT_COOLDOWN);
    }

    pub fn prefers_tls(&self) -> bool {
        self.tls_ok.load(Ordering::Relaxed) >= self.no_tls_ok.load(Ordering::Relaxed)
    }

    pub async fn connect_cf_ws(
        &self,
        dc: u16,
        balancer: &DcBalancer,
        mut stop_rx: watch::Receiver<bool>,
    ) -> Option<(RawWebSocket, String)> {
        if *stop_rx.borrow() {
            return None;
        }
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
            if *stop_rx.borrow() {
                return None;
            }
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
            let conn_res = tokio::select! {
                biased;
                _ = wait_for_stop(&mut stop_rx) => return None,
                res = RawWebSocket::connect(&host, &host, WS_PATH, None, use_tls, attempt_timeout) => res,
            };
            match conn_res {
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
                    let now = Instant::now();
                    let mut map = self.cooldowns.lock().unwrap();
                    map.retain(|_, &mut until| until > now);
                    map.insert(key, now + CF_TIMEOUT_COOLDOWN);
                    drop(map);
                    timeouts += 1;
                    if timeouts >= timeout_steps.len() {
                        break;
                    }
                }
                Err(_) => {
                    if single && !use_tls {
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
        mut stop_rx: watch::Receiver<bool>,
    ) -> Option<(RawWebSocket, String)> {
        if *stop_rx.borrow() {
            return None;
        }
        let mut domains = worker_domains.to_vec();
        if domains.is_empty() {
            return None;
        }
        shuffle_slice(&mut domains);
        let path = format!("/apiws?dst={fallback_dst}&dc={dc}");
        for domain in domains {
            for secure in [true, false] {
                if *stop_rx.borrow() {
                    return None;
                }
                let conn_res = tokio::select! {
                    biased;
                    _ = wait_for_stop(&mut stop_rx) => return None,
                    res = RawWebSocket::connect(
                        &domain,
                        &domain,
                        &path,
                        None,
                        secure,
                        Duration::from_secs(8),
                    ) => res,
                };
                match conn_res {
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

enum H2Reply {
    Data(Vec<u8>),
    TransportError(i32),
    FatalUpstream,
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
    cf_conn: &Arc<CfConnector>,
    balancer: &DcBalancer,
    stats: &Arc<TgProxyStats>,
    log_fn: &(dyn Fn(String) + Send + Sync),
    mut stop_rx: watch::Receiver<bool>,
) -> Result<bool, String> {
    if default_dc_ip(dc, false).is_none() || *stop_rx.borrow() {
        return Ok(false);
    }

    let client = cf_conn.h2_client().clone();
    let candidates = balancer.candidates_for_dc(dc);
    let mut selected_host: Option<(String, String, String)> = None;
    for base in candidates.into_iter().take(4) {
        if *stop_rx.borrow() {
            return Ok(false);
        }
        if cf_conn.is_tls_in_cooldown(&base) {
            continue;
        }
        let host = format!("kws{dc}.{base}");
        if cf_conn.is_h2_in_cooldown(&host) {
            continue;
        }
        let url = format!("https://{host}/api");
        let resp = tokio::select! {
            biased;
            _ = wait_for_stop(&mut stop_rx) => return Ok(false),
            res = tokio::time::timeout(Duration::from_secs(4), client.head(&url).send()) => res,
        };
        if let Ok(Ok(r)) = resp {
            let code = r.status().as_u16();
            if r.version() == reqwest::Version::HTTP_2
                && ((200..300).contains(&code) || code == 405 || code == 501)
            {
                selected_host = Some((base, host, url));
                break;
            }
        }
        cf_conn.mark_h2_failed(&host);
    }

    let Some((base_domain, host, api_url)) = selected_host else {
        return Ok(false);
    };

    balancer.set_active_domain(dc, &base_domain);
    stats.cf_connections.fetch_add(1, Ordering::Relaxed);
    log_fn(format!("DC{dc}m -> CF HTTP/2 ({base_domain})"));

    let (tx_reply, mut rx_reply) = mpsc::channel::<H2Reply>(16);
    let (cancel_tx, mut cancel_rx_up) = watch::channel(false);
    let (up_done_tx, mut up_done_rx) = watch::channel(false);
    let sem = Arc::new(Semaphore::new(8));
    let clt_dec = &mut ctx.clt_dec;
    let clt_enc = &mut ctx.clt_enc;
    let stats_up = Arc::clone(stats);
    let stats_down = Arc::clone(stats);
    let mut stop_rx_up = stop_rx.clone();
    let mut stop_rx_down = stop_rx;

    let upload_loop = async {
        loop {
            let pkt = tokio::select! {
                biased;
                _ = wait_for_stop(&mut stop_rx_up) => {
                    let _ = cancel_tx.send(true);
                    break;
                }
                _ = wait_for_stop(&mut cancel_rx_up) => break,
                res = read_native_mtproto_packet(clt_reader, clt_dec, proto_tag) => match res {
                    Ok(p) => p,
                    // При EOF/ошибке чтения клиента НЕ отменяем уже отправленные POST-запросы,
                    // чтобы download_loop успел дочитать и доставить все ответы.
                    Err(_) => break,
                },
            };
            stats_up
                .bytes_up
                .fetch_add(pkt.len() as u64, Ordering::Relaxed);
            let permit = tokio::select! {
                biased;
                _ = wait_for_stop(&mut stop_rx_up) => {
                    let _ = cancel_tx.send(true);
                    break;
                }
                _ = wait_for_stop(&mut cancel_rx_up) => break,
                res = Arc::clone(&sem).acquire_owned() => match res {
                    Ok(p) => p,
                    Err(_) => break,
                },
            };
            let client_c = client.clone();
            let url_c = api_url.clone();
            let host_c = host.clone();
            let cf_c = Arc::clone(cf_conn);
            let tx_c = tx_reply.clone();
            let stats_c = Arc::clone(&stats_down);
            let mut cancel_rx_t = cancel_tx.subscribe();
            tokio::spawn(async move {
                let _permit = permit;
                stats_c.h2_requests.fetch_add(1, Ordering::Relaxed);
                let resp = tokio::select! {
                    biased;
                    _ = wait_for_stop(&mut cancel_rx_t) => return,
                    res = client_c
                        .post(&url_c)
                        .header("content-type", "application/octet-stream")
                        .header("accept-encoding", "identity")
                        .body(pkt)
                        .send() => res,
                };
                let Ok(r) = resp else {
                    cf_c.mark_h2_failed(&host_c);
                    let _ = tx_c.send(H2Reply::FatalUpstream).await;
                    return;
                };
                let code = r.status().as_u16();
                if r.version() != reqwest::Version::HTTP_2 {
                    cf_c.mark_h2_failed(&host_c);
                    let _ = tx_c.send(H2Reply::FatalUpstream).await;
                    return;
                }
                if matches!(code, 403 | 404 | 429 | 444) {
                    let _ = tx_c.send(H2Reply::TransportError(-(code as i32))).await;
                    return;
                }
                if code != 200 {
                    cf_c.mark_h2_failed(&host_c);
                    let _ = tx_c.send(H2Reply::FatalUpstream).await;
                    return;
                }
                if r.headers()
                    .get("content-type")
                    .and_then(|v| v.to_str().ok())
                    .map(|ct| ct.to_lowercase().contains("text/html"))
                    .unwrap_or(false)
                {
                    cf_c.mark_h2_failed(&host_c);
                    let _ = tx_c.send(H2Reply::FatalUpstream).await;
                    return;
                }
                let bytes_res = tokio::select! {
                    biased;
                    _ = wait_for_stop(&mut cancel_rx_t) => return,
                    res = r.bytes() => res,
                };
                let Ok(bytes) = bytes_res else {
                    cf_c.mark_h2_failed(&host_c);
                    let _ = tx_c.send(H2Reply::FatalUpstream).await;
                    return;
                };
                if bytes.is_empty() {
                    // Пустой 200 OK — штатный ответ MTProto /api (например, на msgs_ack).
                    return;
                }
                if bytes.len() % 4 != 0 || bytes.len() > crate::tg_proxy::crypto::MAX_H2_PACKET {
                    cf_c.mark_h2_failed(&host_c);
                    let _ = tx_c.send(H2Reply::FatalUpstream).await;
                    return;
                }
                if bytes.len() == 4 {
                    let err_code = i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
                    if err_code < 0 {
                        let _ = tx_c.send(H2Reply::TransportError(err_code)).await;
                        return;
                    }
                }
                stats_c
                    .bytes_down
                    .fetch_add(bytes.len() as u64, Ordering::Relaxed);
                let _ = tx_c.send(H2Reply::Data(bytes.to_vec())).await;
            });
        }
        let _ = up_done_tx.send(true);
        drop(tx_reply);
    };

    let download_loop = async {
        let mut drain_deadline: Option<tokio::time::Instant> = None;
        loop {
            let item = match drain_deadline {
                None => tokio::select! {
                    biased;
                    _ = wait_for_stop(&mut stop_rx_down) => {
                        let _ = cancel_tx.send(true);
                        break;
                    }
                    _ = wait_for_stop(&mut up_done_rx) => {
                        drain_deadline = Some(tokio::time::Instant::now() + Duration::from_secs(5));
                        continue;
                    }
                    maybe_item = rx_reply.recv() => match maybe_item {
                        Some(v) => v,
                        None => break,
                    },
                },
                Some(deadline) => tokio::select! {
                    biased;
                    _ = wait_for_stop(&mut stop_rx_down) => {
                        let _ = cancel_tx.send(true);
                        break;
                    }
                    _ = tokio::time::sleep_until(deadline) => {
                        let _ = cancel_tx.send(true);
                        break;
                    }
                    maybe_item = rx_reply.recv() => match maybe_item {
                        Some(v) => v,
                        None => break,
                    },
                },
            };
            match item {
                H2Reply::Data(body) => {
                    if let Ok(mut encoded) = encode_mtproto_reply(&body, proto_tag) {
                        use ctr::cipher::StreamCipher;
                        clt_enc.apply_keystream(&mut encoded);
                        if clt_writer.write_all(&encoded).await.is_err() {
                            let _ = cancel_tx.send(true);
                            break;
                        }
                    }
                }
                H2Reply::TransportError(code) => {
                    if let Ok(mut encoded) = encode_mtproto_reply(&code.to_le_bytes(), proto_tag) {
                        use ctr::cipher::StreamCipher;
                        clt_enc.apply_keystream(&mut encoded);
                        let _ = clt_writer.write_all(&encoded).await;
                        stats_down.bytes_down.fetch_add(4, Ordering::Relaxed);
                    }
                    let _ = cancel_tx.send(true);
                    break;
                }
                H2Reply::FatalUpstream => {
                    let _ = cancel_tx.send(true);
                    break;
                }
            }
        }
    };

    tokio::join!(upload_loop, download_loop);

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
    mut stop_rx: watch::Receiver<bool>,
) {
    let started = Instant::now();
    let (mut ws_reader, mut ws_writer) = ws.into_split();
    let (mut up_cipher, mut down_cipher): (ClientToTgCipher, TgToClientCipher) = ctx.into_halves();
    let (pong_tx, mut pong_rx) = mpsc::channel::<Vec<u8>>(4);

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
                read_res = clt_reader.read(&mut buf) => {
                    match read_res {
                        Ok(0) => {
                            if let Some(ref mut sp) = splitter {
                                if let Some(tail) = sp.flush() {
                                    let _ = ws_writer.send_binary(&tail).await;
                                }
                            }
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
        let mut close_code: Option<Vec<u8>> = None;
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
                    close_code = Some(code);
                    break;
                }
                Ok(None) | Err(_) => break,
            }
        }
        close_code
    };

    let mut peer_close_code: Option<Vec<u8>> = None;
    tokio::select! {
        _ = tcp_to_ws => {}
        code = ws_to_tcp => {
            peer_close_code = code;
        }
        _ = wait_for_stop(&mut stop_rx) => {}
    }

    ws_writer
        .close_gracefully(peer_close_code.as_deref().unwrap_or(&[]))
        .await;
    let _ = clt_writer.shutdown().await;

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
    mut stop_rx: watch::Receiver<bool>,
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
    };

    tokio::select! {
        _ = up_task => {}
        _ = down_task => {}
        _ = wait_for_stop(&mut stop_rx) => {}
    }

    let _ = clt_writer.shutdown().await;
}

#[derive(Debug, Clone)]
pub struct TgRouteProbeItem {
    pub name: String,
    pub detail: String,
    pub status: String, // "ok" | "fail" | "skipped"
    pub latency_ms: Option<u64>,
    pub note: Option<String>,
}

#[derive(Debug, Clone)]
pub struct TgRouteProbeReport {
    pub items: Vec<TgRouteProbeItem>,
    pub summary: String,
}

/// Быстро проверяет доступность и задержку всех 4 маршрутов Telegram Proxy у текущего провайдера.
pub async fn probe_tg_routes(cfg: crate::tg_proxy::TgProxyConfig) -> TgRouteProbeReport {
    let redirects = parse_dc_redirects(&cfg.dc_redirects).unwrap_or_default();
    let first_redirect = redirects
        .get(&4)
        .map(|ip| (4u16, ip.clone()))
        .or_else(|| redirects.get(&2).map(|ip| (2u16, ip.clone())))
        .or_else(|| redirects.iter().next().map(|(&dc, ip)| (dc, ip.clone())));

    let direct_target = first_redirect.clone();
    let fronting_target = first_redirect;

    let direct_fut = async move {
        let Some((dc, ip)) = direct_target else {
            return TgRouteProbeItem {
                name: "Direct WS".to_string(),
                detail: "Редирект выключен".to_string(),
                status: "skipped".to_string(),
                latency_ms: None,
                note: None,
            };
        };
        let host = format!("kws{dc}.web.telegram.org");
        let started = Instant::now();
        match RawWebSocket::connect(&ip, &host, WS_PATH, None, true, Duration::from_secs(5)).await {
            Ok(ws) => {
                let ms = started.elapsed().as_millis().max(1) as u64;
                ws.close().await;
                TgRouteProbeItem {
                    name: "Direct WS".to_string(),
                    detail: format!("DC{dc} ({ip})"),
                    status: "ok".to_string(),
                    latency_ms: Some(ms),
                    note: None,
                }
            }
            Err(err) => TgRouteProbeItem {
                name: "Direct WS".to_string(),
                detail: format!("DC{dc} ({ip})"),
                status: "fail".to_string(),
                latency_ms: None,
                note: Some(err.to_string()),
            },
        }
    };

    let fronting_fut = async move {
        let Some((dc, ip)) = fronting_target else {
            return TgRouteProbeItem {
                name: "Domain Fronting".to_string(),
                detail: "Редирект выключен".to_string(),
                status: "skipped".to_string(),
                latency_ms: None,
                note: None,
            };
        };
        let host = format!("kws{dc}.web.telegram.org");
        let started = Instant::now();
        match RawWebSocket::connect(
            &ip,
            &host,
            WS_PATH,
            Some("sprinthost.ru"),
            true,
            Duration::from_secs(5),
        )
        .await
        {
            Ok(ws) => {
                let ms = started.elapsed().as_millis().max(1) as u64;
                ws.close().await;
                TgRouteProbeItem {
                    name: "Domain Fronting".to_string(),
                    detail: format!("DC{dc} • SNI sprinthost.ru"),
                    status: "ok".to_string(),
                    latency_ms: Some(ms),
                    note: None,
                }
            }
            Err(err) => TgRouteProbeItem {
                name: "Domain Fronting".to_string(),
                detail: format!("DC{dc} • SNI sprinthost.ru"),
                status: "fail".to_string(),
                latency_ms: None,
                note: Some(err.to_string()),
            },
        }
    };

    let cf_enabled = cfg.enable_cf_proxy;
    let h2_enabled = cfg.enable_h2_media;
    let cf_user = normalize_domain_list(&cfg.cf_user_domains);
    let cf_fut = async move {
        if !cf_enabled {
            return TgRouteProbeItem {
                name: "CF Proxy".to_string(),
                detail: "Отключён".to_string(),
                status: "skipped".to_string(),
                latency_ms: None,
                note: None,
            };
        }
        let mut domains = if !cf_user.is_empty() {
            cf_user
        } else {
            let mut list = default_cfproxy_domains();
            shuffle_slice(&mut list);
            list
        };
        domains.truncate(3);

        let h2_client = if h2_enabled {
            reqwest::Client::builder()
                .timeout(Duration::from_secs(4))
                .connect_timeout(Duration::from_secs(3))
                .build()
                .ok()
        } else {
            None
        };

        let mut last_err: Option<String> = None;
        for base in domains {
            let host = format!("kws2.{base}");
            if let Some(ref client) = h2_client {
                let url = format!("https://{host}/api");
                let started = Instant::now();
                if let Ok(Ok(resp)) =
                    tokio::time::timeout(Duration::from_secs(4), client.head(&url).send()).await
                {
                    let code = resp.status().as_u16();
                    if resp.version() == reqwest::Version::HTTP_2
                        && ((200..300).contains(&code) || code == 405 || code == 501)
                    {
                        let ms = started.elapsed().as_millis().max(1) as u64;
                        return TgRouteProbeItem {
                            name: "CF Proxy".to_string(),
                            detail: format!("HTTP/2 • {base}"),
                            status: "ok".to_string(),
                            latency_ms: Some(ms),
                            note: None,
                        };
                    }
                }
            }

            for (secure, timeout_s, mode_label) in [(true, 4u64, "WS"), (false, 3u64, "WS (HTTP)")] {
                let started = Instant::now();
                match RawWebSocket::connect(
                    &host,
                    &host,
                    WS_PATH,
                    None,
                    secure,
                    Duration::from_secs(timeout_s),
                )
                .await
                {
                    Ok(ws) => {
                        let ms = started.elapsed().as_millis().max(1) as u64;
                        ws.close().await;
                        return TgRouteProbeItem {
                            name: "CF Proxy".to_string(),
                            detail: format!("{mode_label} • {base}"),
                            status: "ok".to_string(),
                            latency_ms: Some(ms),
                            note: None,
                        };
                    }
                    Err(err) => {
                        last_err = Some(err.to_string());
                    }
                }
            }
        }

        TgRouteProbeItem {
            name: "CF Proxy".to_string(),
            detail: if h2_enabled {
                "HTTP/2 и WS недоступны".to_string()
            } else {
                "WS недоступен".to_string()
            },
            status: "fail".to_string(),
            latency_ms: None,
            note: last_err,
        }
    };

    let worker_domains = normalize_domain_list(&cfg.cf_worker_domains);
    let worker_fut = async move {
        let Some(domain) = worker_domains.into_iter().next() else {
            return TgRouteProbeItem {
                name: "CF Worker".to_string(),
                detail: "Не задан".to_string(),
                status: "skipped".to_string(),
                latency_ms: None,
                note: None,
            };
        };
        let path = "/apiws?dst=149.154.167.51&dc=2";
        let mut last_err: Option<String> = None;
        for (secure, timeout_s, suffix) in [(true, 5u64, ""), (false, 3u64, " (HTTP)")] {
            let started = Instant::now();
            match RawWebSocket::connect(
                &domain,
                &domain,
                path,
                None,
                secure,
                Duration::from_secs(timeout_s),
            )
            .await
            {
                Ok(ws) => {
                    let ms = started.elapsed().as_millis().max(1) as u64;
                    ws.close().await;
                    return TgRouteProbeItem {
                        name: "CF Worker".to_string(),
                        detail: format!("{domain}{suffix}"),
                        status: "ok".to_string(),
                        latency_ms: Some(ms),
                        note: None,
                    };
                }
                Err(err) => {
                    last_err = Some(err.to_string());
                }
            }
        }
        TgRouteProbeItem {
            name: "CF Worker".to_string(),
            detail: domain,
            status: "fail".to_string(),
            latency_ms: None,
            note: last_err,
        }
    };

    let (direct, fronting, cf, worker) = tokio::join!(direct_fut, fronting_fut, cf_fut, worker_fut);
    let items = vec![direct, fronting, cf, worker];

    let ok_items: Vec<&TgRouteProbeItem> = items.iter().filter(|i| i.status == "ok").collect();
    let summary = if ok_items.is_empty() {
        "Рабочих маршрутов не найдено — проверьте сеть или добавьте CF Worker.".to_string()
    } else if let Some(best) = ok_items
        .iter()
        .min_by_key(|i| i.latency_ms.unwrap_or(u64::MAX))
    {
        let ms = best.latency_ms.unwrap_or(0);
        format!(
            "Доступно: {} из {} • быстрый: {} ({ms} мс)",
            ok_items.len(),
            items.iter().filter(|i| i.status != "skipped").count(),
            best.name
        )
    } else {
        format!("Доступно маршрутов: {}", ok_items.len())
    };

    TgRouteProbeReport { items, summary }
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

    #[test]
    fn encodes_h2_transport_error_with_mtproto_framing() {
        use crate::tg_proxy::crypto::{PROTO_TAG_INTERMEDIATE, PROTO_TAG_SECURE};

        let err_payload = (-404i32).to_le_bytes();

        let abr = encode_mtproto_reply(&err_payload, PROTO_TAG_ABRIDGED).unwrap();
        assert_eq!(abr.len(), 5);
        assert_eq!(abr[0], 1);
        assert_eq!(&abr[1..5], &err_payload);

        let inter = encode_mtproto_reply(&err_payload, PROTO_TAG_INTERMEDIATE).unwrap();
        assert_eq!(inter.len(), 8);
        assert_eq!(u32::from_le_bytes([inter[0], inter[1], inter[2], inter[3]]), 4);
        assert_eq!(&inter[4..8], &err_payload);

        let sec = encode_mtproto_reply(&err_payload, PROTO_TAG_SECURE).unwrap();
        let total = u32::from_le_bytes([sec[0], sec[1], sec[2], sec[3]]) as usize;
        assert_eq!(sec.len(), 4 + total);
        assert!((4..=7).contains(&total));
        assert_eq!(&sec[4..8], &err_payload);
    }

    #[test]
    fn parse_domain_list_strict_validates_and_rejects_invalid() {
        let ok = parse_domain_list_strict(
            "https://Example.COM/path, my-worker.workers.dev; example.com\n",
        )
        .unwrap();
        assert_eq!(ok, vec!["example.com", "my-worker.workers.dev"]);
        assert!(parse_domain_list_strict("   ").unwrap().is_empty());
        assert!(parse_domain_list_strict("localhost").is_err());
        assert!(parse_domain_list_strict("example.com, bad_domain.com").is_err());
    }

    #[test]
    fn cf_worker_script_contains_required_guard_and_handlers() {
        assert!(CF_WORKER_JS.contains("/apiws"));
        assert!(CF_WORKER_JS.contains("cloudflare:sockets"));
        assert!(CF_WORKER_JS.contains("WebSocketPair"));
        assert!(CF_WORKER_JS.contains("parts.length !== 4"));
        assert!(CF_WORKER_JS.contains("<= 255"));
        assert!(CF_WORKER_JS.contains("149.154."));
        assert!(CF_WORKER_JS.contains("91.105.192."));
        assert!(CF_WORKER_JS.contains("91.108."));
    }
}
