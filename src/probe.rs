use reqwest::redirect::Policy;
use serde::Serialize;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize)]
pub struct ServiceCheck {
    pub status: String, // "online" | "offline"
    pub latency_ms: Option<u64>,
    pub http_code: Option<u16>,
    pub error: Option<String>,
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

pub async fn check_services() -> ServicesProbeResult {
    let client = match build_client(4, 3) {
        Ok(c) => c,
        Err(err_msg) => {
            let failed = ServiceCheck {
                status: "offline".to_string(),
                latency_ms: None,
                http_code: None,
                error: Some(err_msg),
            };
            return ServicesProbeResult {
                discord: failed.clone(),
                youtube: failed,
            };
        }
    };

    let (discord, youtube) = tokio::join!(
        probe_endpoint(&client, "https://discord.com/api/v10/gateway"),
        probe_endpoint(&client, "https://www.youtube.com/generate_204"),
    );

    ServicesProbeResult { discord, youtube }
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
}
