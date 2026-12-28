use reqwest::redirect::Policy;
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize)]
pub struct ServiceCheck {
    pub status: String, // "online" | "offline"
    pub latency_ms: Option<u64>,
    pub http_code: Option<u16>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DiscordVoiceCheck {
    pub status: String, // "online" | "degraded" | "offline"
    pub latency_ms: Option<u64>,
    pub region: Option<String>,
    pub gateway_ok: bool,
    pub media_ok: bool,
    pub rtc_tcp_ok: bool,
    pub detail: String,
}

impl DiscordVoiceCheck {
    fn offline(detail: impl Into<String>) -> Self {
        Self {
            status: "offline".to_string(),
            latency_ms: None,
            region: None,
            gateway_ok: false,
            media_ok: false,
            rtc_tcp_ok: false,
            detail: detail.into(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct CustomSiteCheck {
    pub domain: String,
    pub status: String, // "online" | "offline"
    pub latency_ms: Option<u64>,
    pub http_code: Option<u16>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ServicesProbeResult {
    pub discord: ServiceCheck,
    pub youtube: ServiceCheck,
    pub discord_voice: DiscordVoiceCheck,
}

#[derive(Debug, Clone)]
pub struct DnsDomainCheck {
    pub domain: String,
    pub system_ips: Vec<Ipv4Addr>,
    pub system_bad_ipv6: Option<Ipv6Addr>,
    pub doh_ips: Vec<Ipv4Addr>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DnsSpoofVerdict {
    pub status: String, // "ok" | "warn" | "error"
    pub detail: String,
    pub suggest_dns_fix: bool,
}

#[derive(Deserialize)]
struct RtcRegion {
    region: String,
    #[serde(default)]
    ips: Vec<String>,
}

#[derive(Deserialize)]
struct DohResponse {
    #[serde(rename = "Status")]
    status: i32,
    #[serde(rename = "Answer", default)]
    answer: Vec<DohAnswer>,
}

#[derive(Deserialize)]
struct DohAnswer {
    #[serde(rename = "type")]
    record_type: u16,
    data: String,
}

#[derive(Debug, Clone)]
pub struct StrategyProbeResult {
    pub discord: ServiceCheck,
    pub youtube: ServiceCheck,
    pub ytimg_ok: bool,
    pub custom_sites_ok: usize,
    pub custom_sites_total: usize,
}

impl StrategyProbeResult {
    /// Чем выше tier, тем лучше стратегия:
    /// 3 = Discord + YouTube + YouTube Media (ytimg)
    /// 2 = Discord + YouTube
    /// 1 = только один из двух (Discord или YouTube)
    /// 0 = оба недоступны
    pub fn tier(&self) -> u8 {
        let d = self.discord.status == "online";
        let y = self.youtube.status == "online";
        match (d, y, self.ytimg_ok) {
            (true, true, true) => 3,
            (true, true, false) => 2,
            (true, false, _) | (false, true, _) => 1,
            _ => 0,
        }
    }

    pub fn avg_latency_ms(&self) -> Option<u64> {
        let mut sum = 0u64;
        let mut count = 0u64;
        if let Some(ms) = self.discord.latency_ms {
            if self.discord.status == "online" {
                sum += ms;
                count += 1;
            }
        }
        if let Some(ms) = self.youtube.latency_ms {
            if self.youtube.status == "online" {
                sum += ms;
                count += 1;
            }
        }
        if count > 0 {
            Some((sum / count).max(1))
        } else {
            None
        }
    }
}

fn build_client(timeout_secs: u64, connect_secs: u64) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(timeout_secs))
        .connect_timeout(Duration::from_secs(connect_secs))
        .redirect(Policy::none())
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) ZapretUI/0.1")
        .build()
        .map_err(|e| format!("Ошибка HTTP-клиента: {e}"))
}

/// Лёгкая проверка только HTTP-доступности Discord и YouTube (для фонового watchdog без WSS и RTC TCP-зондов).
pub async fn check_basic_services() -> (ServiceCheck, ServiceCheck) {
    let client = match build_client(4, 3) {
        Ok(c) => c,
        Err(err_msg) => {
            let failed = ServiceCheck {
                status: "offline".to_string(),
                latency_ms: None,
                http_code: None,
                error: Some(err_msg),
            };
            return (failed.clone(), failed);
        }
    };

    tokio::join!(
        probe_endpoint(&client, "https://discord.com/api/v10/gateway"),
        probe_endpoint(&client, "https://www.youtube.com/generate_204"),
    )
}

pub async fn check_services() -> ServicesProbeResult {
    let client = match build_client(4, 3) {
        Ok(c) => c,
        Err(err_msg) => {
            let failed = ServiceCheck {
                status: "offline".to_string(),
                latency_ms: None,
                http_code: None,
                error: Some(err_msg.clone()),
            };
            return ServicesProbeResult {
                discord: failed.clone(),
                youtube: failed,
                discord_voice: DiscordVoiceCheck::offline(err_msg),
            };
        }
    };

    let (discord, youtube, discord_voice) = tokio::join!(
        probe_endpoint(&client, "https://discord.com/api/v10/gateway"),
        probe_endpoint(&client, "https://www.youtube.com/generate_204"),
        check_discord_voice_with_client(&client),
    );

    ServicesProbeResult {
        discord,
        youtube,
        discord_voice,
    }
}

pub async fn check_discord_voice() -> DiscordVoiceCheck {
    let client = match build_client(4, 3) {
        Ok(c) => c,
        Err(err) => return DiscordVoiceCheck::offline(err),
    };
    check_discord_voice_with_client(&client).await
}

async fn check_discord_voice_with_client(client: &reqwest::Client) -> DiscordVoiceCheck {
    let gw_fut = async {
        let started = Instant::now();
        match crate::tg_proxy::ws::RawWebSocket::connect_with_protocol(
            "gateway.discord.gg",
            "gateway.discord.gg",
            "/?v=10&encoding=json",
            None,
            true,
            None,
            Duration::from_secs(4),
        )
        .await
        {
            Ok(ws) => {
                let elapsed = (started.elapsed().as_millis() as u64).max(1);
                ws.close().await;
                (true, Some(elapsed))
            }
            Err(_) => (false, None),
        }
    };

    let media_fut = async {
        let started = Instant::now();
        match client.get("https://latency.discord.media/rtc").send().await {
            Ok(resp) => {
                let media_ms = (started.elapsed().as_millis() as u64).max(1);
                let status = resp.status();
                if status.is_success() {
                    let body = resp.text().await.unwrap_or_default();
                    let regions = serde_json::from_str::<Vec<RtcRegion>>(&body).unwrap_or_default();
                    let candidates: Vec<(String, Ipv4Addr)> = regions
                        .iter()
                        .take(5)
                        .filter_map(|r| {
                            r.ips
                                .iter()
                                .find_map(|s| s.parse::<Ipv4Addr>().ok())
                                .map(|ip| (r.region.clone(), ip))
                        })
                        .collect();
                    if candidates.is_empty() {
                        // HTTP 2xx, но формат/список пуст — считаем media_ok без ложного срабатывания на RTC.
                        (true, Some(media_ms), true, None, None)
                    } else {
                        let first_region = candidates[0].0.clone();
                        let mut set = tokio::task::JoinSet::new();
                        for (region, ip) in candidates {
                            set.spawn(async move {
                                let t0 = Instant::now();
                                let res = tokio::time::timeout(
                                    Duration::from_millis(1500),
                                    tokio::net::TcpStream::connect((ip, 443)),
                                )
                                .await;
                                match res {
                                    Ok(Ok(stream)) => {
                                        drop(stream);
                                        Some((region, (t0.elapsed().as_millis() as u64).max(1)))
                                    }
                                    _ => None,
                                }
                            });
                        }
                        let mut rtc_hit: Option<(String, u64)> = None;
                        while let Some(res) = set.join_next().await {
                            if let Ok(Some(hit)) = res {
                                rtc_hit = Some(hit);
                                set.abort_all();
                                break;
                            }
                        }
                        if let Some((reg, rtc_ms)) = rtc_hit {
                            (true, Some(media_ms), true, Some(reg), Some(rtc_ms))
                        } else {
                            (true, Some(media_ms), false, Some(first_region), None)
                        }
                    }
                } else {
                    (false, None, false, None, None)
                }
            }
            Err(_) => (false, None, false, None, None),
        }
    };

    let ((gateway_ok, gateway_ms), (media_ok, media_ms, rtc_tcp_ok, region, rtc_ms)) =
        tokio::join!(gw_fut, media_fut);

    evaluate_discord_voice(
        gateway_ok,
        gateway_ms,
        media_ok,
        media_ms,
        rtc_tcp_ok,
        region,
        rtc_ms,
    )
}

fn evaluate_discord_voice(
    gateway_ok: bool,
    gateway_ms: Option<u64>,
    media_ok: bool,
    media_ms: Option<u64>,
    rtc_tcp_ok: bool,
    region: Option<String>,
    rtc_ms: Option<u64>,
) -> DiscordVoiceCheck {
    match (gateway_ok, media_ok, rtc_tcp_ok) {
        (true, true, true) => {
            let detail = match region.as_deref() {
                Some(reg) if !reg.is_empty() => {
                    format!("Gateway WSS, discord.media и RTC ({reg}) доступны")
                }
                _ => "Gateway WSS и discord.media доступны".to_string(),
            };
            DiscordVoiceCheck {
                status: "online".to_string(),
                latency_ms: rtc_ms.or(media_ms).or(gateway_ms),
                region,
                gateway_ok,
                media_ok,
                rtc_tcp_ok,
                detail,
            }
        }
        (true, true, false) => DiscordVoiceCheck {
            status: "degraded".to_string(),
            latency_ms: media_ms.or(gateway_ms),
            region,
            gateway_ok,
            media_ok,
            rtc_tcp_ok,
            detail: "Gateway WSS и discord.media доступны, но RTC-узлы не ответили на TCP:443 (проверьте Game Filter или стратегию)".to_string(),
        },
        (true, false, _) => DiscordVoiceCheck {
            status: "offline".to_string(),
            latency_ms: None,
            region,
            gateway_ok,
            media_ok,
            rtc_tcp_ok: false,
            detail: "Gateway WSS работает, но discord.media недоступен — голос не подключится"
                .to_string(),
        },
        (false, true, _) => DiscordVoiceCheck {
            status: "offline".to_string(),
            latency_ms: None,
            region,
            gateway_ok,
            media_ok,
            rtc_tcp_ok,
            detail: "discord.media доступен, но Gateway WSS (gateway.discord.gg) заблокирован"
                .to_string(),
        },
        (false, false, _) => DiscordVoiceCheck {
            status: "offline".to_string(),
            latency_ms: None,
            region,
            gateway_ok,
            media_ok,
            rtc_tcp_ok: false,
            detail: "Gateway WSS и discord.media недоступны — включите обход или смените стратегию"
                .to_string(),
        },
    }
}

pub async fn check_discord_voice_diagnostic() -> crate::tools::DiagnosticItem {
    let check = check_discord_voice().await;
    let status = if check.status == "online" {
        "ok"
    } else {
        "warn"
    };
    let detail = if check.status == "online" {
        if let Some(ms) = check.latency_ms {
            format!("{} • {ms} мс", check.detail)
        } else {
            check.detail
        }
    } else {
        check.detail
    };
    crate::tools::DiagnosticItem {
        id: "discord_voice".to_string(),
        title: "Discord Voice (голос)".to_string(),
        status: status.to_string(),
        detail,
        fix_action: None,
        fix_label: None,
    }
}

pub fn is_bogon_or_stub_ipv4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || o[0] == 0
        || (o[0] == 100 && (64..=127).contains(&o[1]))
}

pub fn is_bogon_or_stub_ipv6(ip: Ipv6Addr) -> bool {
    let s0 = ip.segments()[0];
    ip.is_loopback()
        || ip.is_unspecified()
        || (s0 & 0xfe00) == 0xfc00
        || (s0 & 0xffc0) == 0xfe80
}

pub fn is_known_cloudflare_discord_ipv4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    (o[0] == 162 && o[1] == 159)
        || (o[0] == 104 && (16..=31).contains(&o[1]))
        || (o[0] == 172 && (64..=71).contains(&o[1]))
}

fn shares_slash16(a: &[Ipv4Addr], b: &[Ipv4Addr]) -> bool {
    a.iter().any(|ip_a| {
        let oa = ip_a.octets();
        b.iter().any(|ip_b| {
            let ob = ip_b.octets();
            oa[0] == ob[0] && oa[1] == ob[1]
        })
    })
}

pub fn parse_doh_a_records(body: &str) -> Result<Vec<Ipv4Addr>, String> {
    let parsed: DohResponse =
        serde_json::from_str(body).map_err(|e| format!("Некорректный JSON DoH: {e}"))?;
    if parsed.status != 0 {
        return Err(format!("DoH вернул статус DNS {}", parsed.status));
    }
    let mut ips = Vec::new();
    for ans in parsed.answer {
        if ans.record_type == 1 {
            if let Ok(ip) = ans.data.trim().parse::<Ipv4Addr>() {
                if !ips.contains(&ip) {
                    ips.push(ip);
                }
            }
        }
    }
    Ok(ips)
}

pub fn evaluate_dns_check(
    discord: &DnsDomainCheck,
    youtube: &DnsDomainCheck,
    doh_provider: Option<&str>,
) -> DnsSpoofVerdict {
    // 1. Заглушки / приватные / loopback IP (включая IPv6 ::1 / ::)
    for check in [discord, youtube] {
        if let Some(bad_ip) = check.system_ips.iter().copied().find(|ip| is_bogon_or_stub_ipv4(*ip))
        {
            return DnsSpoofVerdict {
                status: "error".to_string(),
                detail: format!(
                    "Обнаружена DNS-заглушка для {}: системный DNS вернул {bad_ip}. Включите DoH (1.1.1.1 / 8.8.8.8) в Windows.",
                    check.domain
                ),
                suggest_dns_fix: true,
            };
        }
        if let Some(bad_v6) = check.system_bad_ipv6 {
            return DnsSpoofVerdict {
                status: "error".to_string(),
                detail: format!(
                    "Обнаружена IPv6 DNS-заглушка для {}: системный DNS вернул {bad_v6}. Включите DoH (1.1.1.1 / 8.8.8.8) в Windows.",
                    check.domain
                ),
                suggest_dns_fix: true,
            };
        }
    }

    // 2. Одинаковый IP у Discord (Cloudflare) и YouTube (Google) — классический редирект на блок-страницу
    if let Some(shared_ip) = discord
        .system_ips
        .iter()
        .copied()
        .find(|ip| youtube.system_ips.contains(ip))
    {
        return DnsSpoofVerdict {
            status: "error".to_string(),
            detail: format!(
                "Подмена DNS: {} и {} резолвятся в один адрес ({shared_ip}) — похоже на заглушку провайдера. Включите DoH (1.1.1.1 / 8.8.8.8).",
                discord.domain, youtube.domain
            ),
            suggest_dns_fix: true,
        };
    }

    // 3. Системный DNS не резолвит, но DoH работает
    for check in [discord, youtube] {
        if check.system_ips.is_empty() && !check.doh_ips.is_empty() {
            let prov = doh_provider.unwrap_or("DoH");
            return DnsSpoofVerdict {
                status: "warn".to_string(),
                detail: format!(
                    "Системный DNS не резолвит {}, но DoH ({prov}) отвечает — включите DoH в Windows/браузере.",
                    check.domain
                ),
                suggest_dns_fix: true,
            };
        }
    }

    // 4. Оффлайн / ни системный DNS, ни DoH не ответили
    if doh_provider.is_none() && discord.system_ips.is_empty() && youtube.system_ips.is_empty() {
        return DnsSpoofVerdict {
            status: "warn".to_string(),
            detail: "Не удалось проверить DNS (нет ответа от системного DNS и DoH).".to_string(),
            suggest_dns_fix: false,
        };
    }

    // 4b. DoH недоступен, но один из доменов не отрезолвился системным DNS
    if doh_provider.is_none() {
        for check in [discord, youtube] {
            if check.system_ips.is_empty() {
                return DnsSpoofVerdict {
                    status: "warn".to_string(),
                    detail: format!(
                        "Системный DNS не резолвит {}, а DoH-серверы не ответили — включите DoH в настройках сети.",
                        check.domain
                    ),
                    suggest_dns_fix: true,
                };
            }
        }
    }

    // 5. Сверка всех системных IP discord.com с DoH и подсетями Cloudflare
    if !discord.system_ips.is_empty() {
        if !discord.doh_ips.is_empty() {
            let doh_ip = discord.doh_ips[0];
            if let Some(bad_ip) = discord.system_ips.iter().copied().find(|sys_ip| {
                !shares_slash16(&[*sys_ip], &discord.doh_ips)
                    && !is_known_cloudflare_discord_ipv4(*sys_ip)
            }) {
                return DnsSpoofVerdict {
                    status: "warn".to_string(),
                    detail: format!(
                        "Возможна подмена DNS для {} (системный: {bad_ip}, DoH: {doh_ip}). Рекомендуется DoH 1.1.1.1 / 8.8.8.8.",
                        discord.domain
                    ),
                    suggest_dns_fix: true,
                };
            }
        } else if let Some(bad_ip) = discord
            .system_ips
            .iter()
            .copied()
            .find(|sys_ip| !is_known_cloudflare_discord_ipv4(*sys_ip))
        {
            return DnsSpoofVerdict {
                status: "warn".to_string(),
                detail: format!(
                    "Подозрительный IP для {}: {bad_ip} (не похоже на Cloudflare, DoH недоступен).",
                    discord.domain
                ),
                suggest_dns_fix: true,
            };
        }
    }

    // 6. Всё в порядке
    let sys_label = discord
        .system_ips
        .first()
        .map(ToString::to_string)
        .unwrap_or_else(|| "—".to_string());
    let detail = match doh_provider {
        Some(prov) => format!(
            "Подмены не обнаружено (системный DNS и DoH {prov} согласованы, {}: {sys_label})",
            discord.domain
        ),
        None => format!(
            "Заглушек не обнаружено (DoH недоступен, {}: {sys_label})",
            discord.domain
        ),
    };
    DnsSpoofVerdict {
        status: "ok".to_string(),
        detail,
        suggest_dns_fix: false,
    }
}

async fn resolve_system_dns(domain: &str) -> (Vec<Ipv4Addr>, Option<Ipv6Addr>) {
    let host = (domain, 443);
    let Ok(Ok(addrs)) = tokio::time::timeout(Duration::from_secs(3), tokio::net::lookup_host(host))
        .await
    else {
        return (Vec::new(), None);
    };
    let mut out_v4 = Vec::new();
    let mut bad_v6 = None;
    for addr in addrs {
        match addr.ip() {
            IpAddr::V4(v4) => {
                if !out_v4.contains(&v4) {
                    out_v4.push(v4);
                }
            }
            IpAddr::V6(v6) => {
                if bad_v6.is_none() && is_bogon_or_stub_ipv6(v6) {
                    bad_v6 = Some(v6);
                }
            }
        }
    }
    (out_v4, bad_v6)
}

async fn fetch_doh_endpoint(
    client: &reqwest::Client,
    label: &'static str,
    url: String,
    accept_dns_json: bool,
) -> Option<(&'static str, Vec<Ipv4Addr>)> {
    let mut req = client.get(&url);
    if accept_dns_json {
        req = req.header("Accept", "application/dns-json");
    }
    let resp = req.send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body = resp.text().await.ok()?;
    let ips = parse_doh_a_records(&body).ok()?;
    if ips.is_empty() {
        None
    } else {
        Some((label, ips))
    }
}

async fn query_doh_a(client: &reqwest::Client, domain: &str) -> Option<(&'static str, Vec<Ipv4Addr>)> {
    let mut set = tokio::task::JoinSet::new();
    for (label, url, accept_dns_json) in [
        (
            "1.1.1.1",
            format!("https://1.1.1.1/dns-query?name={domain}&type=A"),
            true,
        ),
        (
            "8.8.8.8",
            format!("https://8.8.8.8/resolve?name={domain}&type=A"),
            false,
        ),
    ] {
        let c = client.clone();
        set.spawn(async move { fetch_doh_endpoint(&c, label, url, accept_dns_json).await });
    }
    while let Some(res) = set.join_next().await {
        if let Ok(Some(hit)) = res {
            set.abort_all();
            return Some(hit);
        }
    }

    fetch_doh_endpoint(
        client,
        "Cloudflare DoH",
        format!("https://cloudflare-dns.com/dns-query?name={domain}&type=A"),
        true,
    )
    .await
}

pub async fn check_dns_spoofing() -> crate::tools::DiagnosticItem {
    let client = match build_client(3, 2) {
        Ok(c) => c,
        Err(err) => {
            return crate::tools::DiagnosticItem {
                id: "dns_spoof".to_string(),
                title: "Проверка DNS (DoH)".to_string(),
                status: "warn".to_string(),
                detail: format!("Не удалось выполнить проверку DNS: {err}"),
                fix_action: None,
                fix_label: None,
            };
        }
    };

    let ((d_sys, d_bad_v6), (y_sys, y_bad_v6), d_doh, y_doh) = tokio::join!(
        resolve_system_dns("discord.com"),
        resolve_system_dns("youtube.com"),
        query_doh_a(&client, "discord.com"),
        query_doh_a(&client, "youtube.com"),
    );

    let doh_provider = d_doh.as_ref().or(y_doh.as_ref()).map(|(p, _)| *p);
    let discord_check = DnsDomainCheck {
        domain: "discord.com".to_string(),
        system_ips: d_sys,
        system_bad_ipv6: d_bad_v6,
        doh_ips: d_doh.map(|(_, ips)| ips).unwrap_or_default(),
    };
    let youtube_check = DnsDomainCheck {
        domain: "youtube.com".to_string(),
        system_ips: y_sys,
        system_bad_ipv6: y_bad_v6,
        doh_ips: y_doh.map(|(_, ips)| ips).unwrap_or_default(),
    };
    let verdict = evaluate_dns_check(&discord_check, &youtube_check, doh_provider);

    let (fix_action, fix_label) = if verdict.suggest_dns_fix {
        (
            Some("open_network_settings".to_string()),
            Some("Настройки DNS".to_string()),
        )
    } else {
        (None, None)
    };

    crate::tools::DiagnosticItem {
        id: "dns_spoof".to_string(),
        title: "Проверка DNS (DoH)".to_string(),
        status: verdict.status,
        detail: verdict.detail,
        fix_action,
        fix_label,
    }
}

pub async fn probe_for_autotest(extra_domains: &[String]) -> StrategyProbeResult {
    let client = match build_client(3, 2) {
        Ok(c) => c,
        Err(err_msg) => {
            let failed = ServiceCheck {
                status: "offline".to_string(),
                latency_ms: None,
                http_code: None,
                error: Some(err_msg),
            };
            return StrategyProbeResult {
                discord: failed.clone(),
                youtube: failed,
                ytimg_ok: false,
                custom_sites_ok: 0,
                custom_sites_total: extra_domains.len().min(4),
            };
        }
    };

    let custom_list: Vec<String> = extra_domains.iter().take(4).cloned().collect();
    let custom_sites_total = custom_list.len();
    let client_for_custom = client.clone();
    let custom_fut = async move {
        let mut set = tokio::task::JoinSet::new();
        for domain in custom_list {
            let c = client_for_custom.clone();
            set.spawn(async move {
                probe_endpoint(&c, &format!("https://{domain}")).await.status == "online"
            });
        }
        let mut ok_count = 0usize;
        while let Some(res) = set.join_next().await {
            if matches!(res, Ok(true)) {
                ok_count += 1;
            }
        }
        ok_count
    };

    let (discord, youtube, ytimg, custom_sites_ok) = tokio::join!(
        probe_endpoint(&client, "https://discord.com/api/v10/gateway"),
        probe_endpoint(&client, "https://www.youtube.com/generate_204"),
        probe_endpoint(&client, "https://i.ytimg.com/generate_204"),
        custom_fut,
    );

    StrategyProbeResult {
        discord,
        youtube,
        ytimg_ok: ytimg.status == "online",
        custom_sites_ok,
        custom_sites_total,
    }
}

pub fn normalize_probe_domain(raw: &str) -> Result<String, String> {
    let mut s = raw.trim().to_string();
    if s.is_empty() {
        return Err("Введите корректный домен, например chatgpt.com".to_string());
    }
    if let Some(rest) = s
        .strip_prefix("https://")
        .or_else(|| s.strip_prefix("http://"))
    {
        s = rest.to_string();
    }
    if let Some((host, _)) = s.split_once('/') {
        s = host.to_string();
    }
    if let Some((host, _)) = s.split_once('?') {
        s = host.to_string();
    }
    if let Some((host, _)) = s.split_once('#') {
        s = host.to_string();
    }
    if let Some((host, _port)) = s.split_once(':') {
        s = host.to_string();
    }
    s = s.trim_start_matches("www.").to_lowercase();

    if s.is_empty()
        || s.contains(char::is_whitespace)
        || s == "localhost"
        || !s.contains('.')
        || s.contains("..")
        || s.starts_with('.')
        || s.ends_with('.')
        || s.split('.')
            .any(|label| label.is_empty() || label.starts_with('-') || label.ends_with('-'))
        || !s
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-')
    {
        return Err("Введите корректный домен, например chatgpt.com".to_string());
    }

    Ok(s)
}

pub async fn check_custom_site(raw_input: &str) -> Result<CustomSiteCheck, String> {
    let domain = normalize_probe_domain(raw_input)?;
    let client = build_client(4, 3)?;
    let check = probe_endpoint(&client, &format!("https://{domain}")).await;
    Ok(CustomSiteCheck {
        domain,
        status: check.status,
        latency_ms: check.latency_ms,
        http_code: check.http_code,
        error: check.error,
    })
}

pub async fn check_internet_alive() -> bool {
    let Ok(client) = build_client(3, 2) else {
        return false;
    };
    let (a, b) = tokio::join!(
        probe_endpoint(&client, "https://ya.ru"),
        probe_endpoint(&client, "http://www.msftconnecttest.com/connecttest.txt"),
    );
    a.status == "online" || b.status == "online"
}

async fn probe_endpoint(client: &reqwest::Client, url: &str) -> ServiceCheck {
    let started = Instant::now();
    match client.get(url).send().await {
        Ok(resp) => {
            let elapsed = started.elapsed().as_millis() as u64;
            let code = resp.status().as_u16();
            if code < 500 {
                ServiceCheck {
                    status: "online".to_string(),
                    latency_ms: Some(elapsed.max(1)),
                    http_code: Some(code),
                    error: None,
                }
            } else {
                ServiceCheck {
                    status: "offline".to_string(),
                    latency_ms: Some(elapsed.max(1)),
                    http_code: Some(code),
                    error: Some(format!("HTTP {code}")),
                }
            }
        }
        Err(err) => {
            let msg = if err.is_timeout() {
                "Таймаут соединения".to_string()
            } else if err.is_connect() {
                "Нет соединения".to_string()
            } else {
                "Недоступен".to_string()
            };
            ServiceCheck {
                status: "offline".to_string(),
                latency_ms: None,
                http_code: None,
                error: Some(msg),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_valid_probe_domains_and_rejects_invalid() {
        assert_eq!(
            normalize_probe_domain("https://www.ChatGPT.com:443/chat?q=1#top").unwrap(),
            "chatgpt.com"
        );
        assert_eq!(normalize_probe_domain("soundcloud.com").unwrap(), "soundcloud.com");
        assert_eq!(normalize_probe_domain("http://sub.domain-1.io/path").unwrap(), "sub.domain-1.io");

        assert!(normalize_probe_domain("").is_err());
        assert!(normalize_probe_domain("   ").is_err());
        assert!(normalize_probe_domain("localhost").is_err());
        assert!(normalize_probe_domain("nodot").is_err());
        assert!(normalize_probe_domain("bad domain.com").is_err());
        assert!(normalize_probe_domain("a..b.com").is_err());
        assert!(normalize_probe_domain("-bad.com").is_err());
        assert!(normalize_probe_domain("bad-.com").is_err());
        assert!(normalize_probe_domain(".bad.com").is_err());
        assert!(normalize_probe_domain("bad.com.").is_err());
    }

    #[test]
    fn parses_doh_json_a_records() {
        let json = r#"{"Status":0,"Answer":[{"name":"discord.com","type":5,"data":"alias.example"},{"name":"discord.com","type":1,"data":"162.159.135.232"},{"name":"discord.com","type":1,"data":"162.159.135.232"},{"name":"discord.com","type":1,"data":"162.159.128.233"}]}"#;
        let ips = parse_doh_a_records(json).unwrap();
        assert_eq!(
            ips,
            vec![
                Ipv4Addr::new(162, 159, 135, 232),
                Ipv4Addr::new(162, 159, 128, 233)
            ]
        );
        assert!(parse_doh_a_records(r#"{"Status":3,"Answer":[]}"#).is_err());
        assert!(parse_doh_a_records("not-json").is_err());
    }

    #[test]
    fn evaluates_dns_spoofing_scenarios() {
        let cf1 = Ipv4Addr::new(162, 159, 135, 232);
        let cf2 = Ipv4Addr::new(162, 159, 128, 233);
        let gg1 = Ipv4Addr::new(142, 250, 185, 110);
        let gg2 = Ipv4Addr::new(173, 194, 73, 190);

        // Нормальный CDN (разные IP в одной подсети / разные GeoDNS)
        let ok = evaluate_dns_check(
            &DnsDomainCheck {
                domain: "discord.com".into(),
                system_ips: vec![cf1],
                system_bad_ipv6: None,
                doh_ips: vec![cf2],
            },
            &DnsDomainCheck {
                domain: "youtube.com".into(),
                system_ips: vec![gg1],
                system_bad_ipv6: None,
                doh_ips: vec![gg2],
            },
            Some("1.1.1.1"),
        );
        assert_eq!(ok.status, "ok");
        assert!(!ok.suggest_dns_fix);

        // Loopback/private заглушка
        let stub = evaluate_dns_check(
            &DnsDomainCheck {
                domain: "discord.com".into(),
                system_ips: vec![Ipv4Addr::new(127, 0, 0, 1)],
                system_bad_ipv6: None,
                doh_ips: vec![cf2],
            },
            &DnsDomainCheck {
                domain: "youtube.com".into(),
                system_ips: vec![gg1],
                system_bad_ipv6: None,
                doh_ips: vec![gg2],
            },
            Some("1.1.1.1"),
        );
        assert_eq!(stub.status, "error");
        assert!(stub.suggest_dns_fix);

        // IPv6 заглушка ::1
        let stub_v6 = evaluate_dns_check(
            &DnsDomainCheck {
                domain: "discord.com".into(),
                system_ips: vec![],
                system_bad_ipv6: Some(Ipv6Addr::LOCALHOST),
                doh_ips: vec![cf2],
            },
            &DnsDomainCheck {
                domain: "youtube.com".into(),
                system_ips: vec![gg1],
                system_bad_ipv6: None,
                doh_ips: vec![gg2],
            },
            Some("1.1.1.1"),
        );
        assert_eq!(stub_v6.status, "error");
        assert!(stub_v6.suggest_dns_fix);

        let priv_stub = evaluate_dns_check(
            &DnsDomainCheck {
                domain: "discord.com".into(),
                system_ips: vec![cf1],
                system_bad_ipv6: None,
                doh_ips: vec![cf2],
            },
            &DnsDomainCheck {
                domain: "youtube.com".into(),
                system_ips: vec![Ipv4Addr::new(10, 0, 0, 1)],
                system_bad_ipv6: None,
                doh_ips: vec![gg2],
            },
            Some("8.8.8.8"),
        );
        assert_eq!(priv_stub.status, "error");
        assert!(priv_stub.suggest_dns_fix);

        // Одинаковый IP для discord.com и youtube.com (общая блок-страница)
        let block_ip = Ipv4Addr::new(195, 208, 1, 1);
        let shared = evaluate_dns_check(
            &DnsDomainCheck {
                domain: "discord.com".into(),
                system_ips: vec![block_ip],
                system_bad_ipv6: None,
                doh_ips: vec![cf2],
            },
            &DnsDomainCheck {
                domain: "youtube.com".into(),
                system_ips: vec![block_ip],
                system_bad_ipv6: None,
                doh_ips: vec![gg2],
            },
            Some("1.1.1.1"),
        );
        assert_eq!(shared.status, "error");
        assert!(shared.suggest_dns_fix);

        // Пустой системный DNS при рабочем DoH
        let nx = evaluate_dns_check(
            &DnsDomainCheck {
                domain: "discord.com".into(),
                system_ips: vec![],
                system_bad_ipv6: None,
                doh_ips: vec![cf2],
            },
            &DnsDomainCheck {
                domain: "youtube.com".into(),
                system_ips: vec![gg1],
                system_bad_ipv6: None,
                doh_ips: vec![gg2],
            },
            Some("1.1.1.1"),
        );
        assert_eq!(nx.status, "warn");
        assert!(nx.suggest_dns_fix);

        // Пустой discord.com при рабочем youtube.com и недоступном DoH (без ложного ok)
        let partial_no_doh = evaluate_dns_check(
            &DnsDomainCheck {
                domain: "discord.com".into(),
                system_ips: vec![],
                system_bad_ipv6: None,
                doh_ips: vec![],
            },
            &DnsDomainCheck {
                domain: "youtube.com".into(),
                system_ips: vec![gg1],
                system_bad_ipv6: None,
                doh_ips: vec![],
            },
            None,
        );
        assert_eq!(partial_no_doh.status, "warn");
        assert!(partial_no_doh.suggest_dns_fix);

        // Чужой публичный IP для discord.com (не Cloudflare и не совпадает с DoH /16)
        let spoof = evaluate_dns_check(
            &DnsDomainCheck {
                domain: "discord.com".into(),
                system_ips: vec![Ipv4Addr::new(185, 65, 148, 2)],
                system_bad_ipv6: None,
                doh_ips: vec![cf2],
            },
            &DnsDomainCheck {
                domain: "youtube.com".into(),
                system_ips: vec![gg1],
                system_bad_ipv6: None,
                doh_ips: vec![gg2],
            },
            Some("1.1.1.1"),
        );
        assert_eq!(spoof.status, "warn");
        assert!(spoof.suggest_dns_fix);

        // Подмешанный чужой IP вторым элементом в discord.system_ips
        let mixed_spoof = evaluate_dns_check(
            &DnsDomainCheck {
                domain: "discord.com".into(),
                system_ips: vec![cf1, Ipv4Addr::new(185, 65, 148, 2)],
                system_bad_ipv6: None,
                doh_ips: vec![cf2],
            },
            &DnsDomainCheck {
                domain: "youtube.com".into(),
                system_ips: vec![gg1],
                system_bad_ipv6: None,
                doh_ips: vec![gg2],
            },
            Some("1.1.1.1"),
        );
        assert_eq!(mixed_spoof.status, "warn");
        assert!(mixed_spoof.suggest_dns_fix);
        assert!(mixed_spoof.detail.contains("185.65.148.2"));

        // Оффлайн
        let offline = evaluate_dns_check(
            &DnsDomainCheck {
                domain: "discord.com".into(),
                system_ips: vec![],
                system_bad_ipv6: None,
                doh_ips: vec![],
            },
            &DnsDomainCheck {
                domain: "youtube.com".into(),
                system_ips: vec![],
                system_bad_ipv6: None,
                doh_ips: vec![],
            },
            None,
        );
        assert_eq!(offline.status, "warn");
        assert!(!offline.suggest_dns_fix);
    }

    #[tokio::test]
    #[ignore]
    async fn live_dns_doh_and_discord_voice_smoke() {
        let dns = check_dns_spoofing().await;
        println!("LIVE DNS: status={} detail={}", dns.status, dns.detail);
        assert_ne!(dns.detail, "Не удалось проверить DNS (нет ответа от системного DNS и DoH).");
        assert!(!dns.detail.contains("DoH недоступен"), "DoH failed live: {}", dns.detail);

        let voice = check_discord_voice().await;
        println!(
            "LIVE VOICE: status={} latency={:?} region={:?} gw={} media={} rtc={} detail={}",
            voice.status,
            voice.latency_ms,
            voice.region,
            voice.gateway_ok,
            voice.media_ok,
            voice.rtc_tcp_ok,
            voice.detail
        );
        assert!(voice.gateway_ok, "gateway.discord.gg WSS failed: {}", voice.detail);
        assert!(voice.media_ok, "latency.discord.media/rtc failed: {}", voice.detail);
    }

    #[test]
    fn evaluates_discord_voice_states() {
        let ok = evaluate_discord_voice(true, Some(120), true, Some(80), true, Some("stockholm".into()), Some(42));
        assert_eq!(ok.status, "online");
        assert_eq!(ok.latency_ms, Some(42));
        assert!(ok.detail.contains("stockholm"));

        let degraded = evaluate_discord_voice(true, Some(120), true, Some(80), false, Some("helsinki".into()), None);
        assert_eq!(degraded.status, "degraded");
        assert_eq!(degraded.latency_ms, Some(80));

        let no_media = evaluate_discord_voice(true, Some(120), false, None, false, None, None);
        assert_eq!(no_media.status, "offline");
        assert!(no_media.detail.contains("discord.media"));

        let no_gw = evaluate_discord_voice(false, None, true, Some(75), true, Some("warsaw".into()), Some(35));
        assert_eq!(no_gw.status, "offline");
        assert!(no_gw.detail.contains("gateway.discord.gg"));

        let all_down = evaluate_discord_voice(false, None, false, None, false, None, None);
        assert_eq!(all_down.status, "offline");
    }
}
