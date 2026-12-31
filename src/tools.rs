use crate::bundled::{ensure_default_user_lists, BUNDLED_VERSION};
use crate::config::validate_zapret_dir;
use crate::integrity::{
    inspect_integrity, save_updated_dir_hashes, sha256_bytes_hex, sha256_file_hex,
    verify_release_signature, verify_windivert_driver,
};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const GITHUB_RELEASE_API: &str =
    "https://api.github.com/repos/Flowseal/zapret-discord-youtube/releases/latest";
const FLOWSEAL_DOWNLOAD_PREFIX: &str =
    "https://github.com/Flowseal/zapret-discord-youtube/releases/download/";
const APP_GITHUB_RELEASE_API: &str =
    "https://api.github.com/repos/cani2223322-ux/zapret-ui/releases/latest";
const APP_DOWNLOAD_PREFIX: &str =
    "https://github.com/cani2223322-ux/zapret-ui/releases/download/";
const IPSET_UPDATE_URL: &str =
    "https://raw.githubusercontent.com/Flowseal/zapret-discord-youtube/refs/heads/main/.service/ipset-service.txt";

#[derive(Debug, Clone, Serialize)]
pub struct DiagnosticItem {
    pub id: String,
    pub title: String,
    pub status: String, // "ok" | "warn" | "error"
    pub detail: String,
    pub fix_action: Option<String>,
    pub fix_label: Option<String>,
}

const ALLOWED_BYPASS_SERVICES: &[&str] = &[
    "goodbyedpi",
    "discordfix_zapret",
    "winws1",
    "winws2",
    "zapret",
];

const WINDIVERT_SERVICES: &[&str] = &["WinDivert", "WinDivert14", "WinDivert1.4"];

#[derive(Debug, Clone, PartialEq, Eq)]
enum DiagnosticFixKind {
    EnableTcpTimestamps,
    OpenProxySettings,
    OpenNetworkSettings,
    StartBfe,
    ResetWinDivert,
    StopBypassServices(Vec<String>),
}

fn parse_diagnostic_fix_action(action: &str) -> Result<DiagnosticFixKind, String> {
    let trimmed = action.trim();
    match trimmed {
        "enable_tcp_timestamps" => Ok(DiagnosticFixKind::EnableTcpTimestamps),
        "open_proxy_settings" => Ok(DiagnosticFixKind::OpenProxySettings),
        "open_network_settings" => Ok(DiagnosticFixKind::OpenNetworkSettings),
        "start_bfe" => Ok(DiagnosticFixKind::StartBfe),
        "reset_windivert" => Ok(DiagnosticFixKind::ResetWinDivert),
        _ => {
            if let Some(rest) = trimmed.strip_prefix("stop_bypass_services:") {
                let mut services = Vec::new();
                for part in rest.split(',') {
                    let svc = part.trim().to_lowercase();
                    if svc.is_empty() || !ALLOWED_BYPASS_SERVICES.contains(&svc.as_str()) {
                        return Err(format!("Недопустимое имя службы для остановки: {part}"));
                    }
                    if !services.contains(&svc) {
                        services.push(svc);
                    }
                }
                if services.is_empty() {
                    return Err("Список служб для остановки пуст.".to_string());
                }
                Ok(DiagnosticFixKind::StopBypassServices(services))
            } else {
                Err(format!("Неизвестное действие исправления: {trimmed}"))
            }
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct DiagnosticsReport {
    pub items: Vec<DiagnosticItem>,
    pub text_report: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct UpdateCheckResult {
    pub local_version: String,
    pub latest_version: String,
    pub update_available: bool,
    pub release_url: String,
    pub zip_url: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AppUpdateCheck {
    pub current_version: String,
    pub latest_version: String,
    pub update_available: bool,
    pub release_url: String,
    pub installer_url: Option<String>,
    pub installer_name: Option<String>,
    pub signature_url: Option<String>,
    pub signature_present: bool,
    pub release_notes: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ActionResult {
    pub ok: bool,
    pub message: String,
}

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    body: Option<String>,
    assets: Vec<GithubAsset>,
}

#[derive(Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
}

/// Декодирует вывод консольных утилит Windows (`netsh`, `sc`, `tasklist`):
/// если байты валидный UTF-8 — возвращает UTF-8, иначе конвертирует из системной OEM-кодировки (CP866 на русской Windows).
pub fn decode_console_output(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    if let Ok(utf8) = std::str::from_utf8(bytes) {
        return utf8.to_string();
    }
    #[cfg(windows)]
    {
        if let Some(decoded) = decode_codepage_windows(bytes, windows_sys::Win32::Globalization::CP_OEMCP) {
            return decoded;
        }
    }
    String::from_utf8_lossy(bytes).into_owned()
}

#[cfg(windows)]
fn decode_codepage_windows(bytes: &[u8], codepage: u32) -> Option<String> {
    use windows_sys::Win32::Globalization::MultiByteToWideChar;

    let len = i32::try_from(bytes.len()).ok()?;
    unsafe {
        let needed = MultiByteToWideChar(codepage, 0, bytes.as_ptr(), len, std::ptr::null_mut(), 0);
        if needed <= 0 {
            return None;
        }
        let mut wide = vec![0u16; needed as usize];
        let written = MultiByteToWideChar(
            codepage,
            0,
            bytes.as_ptr(),
            len,
            wide.as_mut_ptr(),
            needed,
        );
        if written <= 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&wide[..written as usize]))
    }
}

fn run_silent(program: &str, args: &[&str]) -> Option<String> {
    run_silent_status(program, args).ok().map(|(_, s)| s)
}

fn run_silent_status(program: &str, args: &[&str]) -> Result<(bool, String), String> {
    let mut cmd = Command::new(program);
    cmd.args(args);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let out = cmd
        .output()
        .map_err(|e| format!("Не удалось запустить {program}: {e}"))?;
    let mut combined = decode_console_output(&out.stdout);
    if !out.stderr.is_empty() {
        combined.push('\n');
        combined.push_str(&decode_console_output(&out.stderr));
    }
    Ok((out.status.success(), combined))
}

pub fn read_local_zapret_version(zapret_dir: &Path) -> String {
    if let Ok(service_bat) = fs::read_to_string(zapret_dir.join("service.bat")) {
        for line in service_bat.lines().take(25) {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("set \"LOCAL_VERSION=") {
                if let Some(ver) = rest.strip_suffix('"') {
                    return ver.trim().to_string();
                }
            }
        }
    }
    if let Ok(marker) = fs::read_to_string(zapret_dir.join(".zapret-ui-bundled-version")) {
        let v = marker.trim();
        if !v.is_empty() {
            return v.to_string();
        }
    }
    "неизвестна".to_string()
}

pub fn run_diagnostics(
    zapret_dir: Option<&Path>,
    is_admin: bool,
    is_bundled_mode: bool,
    hash_store_path: Option<&Path>,
    own_process_running: bool,
) -> DiagnosticsReport {
    let mut items: Vec<DiagnosticItem> = Vec::new();

    // 1. Права администратора
    items.push(if is_admin {
        DiagnosticItem {
            id: "admin".into(),
            title: "Права администратора".into(),
            status: "ok".into(),
            detail: "Запущено с правами администратора".into(),
            fix_action: None,
            fix_label: None,
        }
    } else {
        DiagnosticItem {
            id: "admin".into(),
            title: "Права администратора".into(),
            status: "error".into(),
            detail: "Нет прав администратора — драйвер WinDivert не запустится".into(),
            fix_action: None,
            fix_label: None,
        }
    });

    // 2. Служба Base Filtering Engine (BFE)
    let bfe_running = run_silent("sc", &["query", "BFE"])
        .map(|s| s.to_uppercase().contains("RUNNING"))
        .unwrap_or(false);
    items.push(if bfe_running {
        DiagnosticItem {
            id: "bfe".into(),
            title: "Служба BFE".into(),
            status: "ok".into(),
            detail: "Base Filtering Engine работает".into(),
            fix_action: None,
            fix_label: None,
        }
    } else {
        DiagnosticItem {
            id: "bfe".into(),
            title: "Служба BFE".into(),
            status: "error".into(),
            detail: "Служба BFE не запущена — необходима для WinDivert".into(),
            fix_action: Some("start_bfe".into()),
            fix_label: Some("Запустить".into()),
        }
    });

    // 3. TCP Timestamps (проверяем строку именно с timestamps / метками времени, с корректной декодировкой CP866)
    let tcp_ts = run_silent("netsh", &["interface", "tcp", "show", "global"])
        .map(|s| parse_tcp_timestamps_enabled(&s))
        .unwrap_or(false);
    items.push(if tcp_ts {
        DiagnosticItem {
            id: "tcp_ts".into(),
            title: "TCP Timestamps".into(),
            status: "ok".into(),
            detail: "Включены".into(),
            fix_action: None,
            fix_label: None,
        }
    } else {
        DiagnosticItem {
            id: "tcp_ts".into(),
            title: "TCP Timestamps".into(),
            status: "warn".into(),
            detail: "Выключены (рекомендуется netsh interface tcp set global timestamps=enabled)"
                .into(),
            fix_action: Some("enable_tcp_timestamps".into()),
            fix_label: Some("Включить".into()),
        }
    });

    // 4. Системный прокси
    let proxy_enabled = run_silent(
        "reg",
        &[
            "query",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings",
            "/v",
            "ProxyEnable",
        ],
    )
    .map(|s| s.split_whitespace().any(|tok| tok.eq_ignore_ascii_case("0x1")))
    .unwrap_or(false);
    items.push(if !proxy_enabled {
        DiagnosticItem {
            id: "proxy".into(),
            title: "Системный прокси".into(),
            status: "ok".into(),
            detail: "Отключён".into(),
            fix_action: None,
            fix_label: None,
        }
    } else {
        DiagnosticItem {
            id: "proxy".into(),
            title: "Системный прокси".into(),
            status: "warn".into(),
            detail: "Включён системный прокси — может мешать обходу".into(),
            fix_action: Some("open_proxy_settings".into()),
            fix_label: Some("Настройки".into()),
        }
    });

    // 5. Конфликтующий софт и службы (AdGuard, Killer, Intel Connectivity, Check Point, SmartByte)
    let tasks = run_silent("tasklist", &[]).unwrap_or_default().to_lowercase();
    let services = run_silent("sc", &["query", "state=", "all"])
        .unwrap_or_default()
        .to_lowercase();

    let mut conflicts: Vec<&str> = Vec::new();
    if tasks.contains("adguardsvc.exe") {
        conflicts.push("AdGuard");
    }
    if services.contains("killer") {
        conflicts.push("Killer Network");
    }
    if services.contains("intel") && services.contains("connectivity") {
        conflicts.push("Intel Connectivity");
    }
    if services.contains("tracsrvwrapper") || services.contains("epwd") {
        conflicts.push("Check Point");
    }
    if services.contains("smartbyte") {
        conflicts.push("SmartByte");
    }

    items.push(if conflicts.is_empty() {
        DiagnosticItem {
            id: "conflicts".into(),
            title: "Конфликтный софт".into(),
            status: "ok".into(),
            detail: "AdGuard / Killer / Check Point / SmartByte не найдены".into(),
            fix_action: None,
            fix_label: None,
        }
    } else {
        DiagnosticItem {
            id: "conflicts".into(),
            title: "Конфликтный софт".into(),
            status: "warn".into(),
            detail: format!("Найдено: {}", conflicts.join(", ")),
            fix_action: None,
            fix_label: None,
        }
    });

    // 6. Сторонние службы обхода DPI
    let mut bypass_conflicts: Vec<&str> = Vec::new();
    for svc in ALLOWED_BYPASS_SERVICES {
        let running = run_silent("sc", &["query", svc])
            .map(|s| s.to_uppercase().contains("RUNNING"))
            .unwrap_or(false);
        if running {
            bypass_conflicts.push(svc);
        }
    }
    items.push(if bypass_conflicts.is_empty() {
        DiagnosticItem {
            id: "bypass_svc".into(),
            title: "Сторонние службы DPI".into(),
            status: "ok".into(),
            detail: "Конфликтующие службы не запущены".into(),
            fix_action: None,
            fix_label: None,
        }
    } else {
        DiagnosticItem {
            id: "bypass_svc".into(),
            title: "Сторонние службы DPI".into(),
            status: "warn".into(),
            detail: format!("Активна служба: {}", bypass_conflicts.join(", ")),
            fix_action: Some(format!(
                "stop_bypass_services:{}",
                bypass_conflicts.join(",")
            )),
            fix_label: Some("Остановить".into()),
        }
    });

    // 6.5. Драйвер WinDivert и зависшие процессы обхода
    let mut orphan_engines: Vec<&str> = Vec::new();
    for proc_name in ["goodbyedpi.exe", "winws.exe"] {
        if tasks.contains(proc_name) {
            orphan_engines.push(proc_name);
        }
    }
    if !own_process_running && tasks.contains("winws2.exe") {
        orphan_engines.push("winws2.exe");
    }

    let mut stuck_wd_svcs: Vec<String> = Vec::new();
    if !own_process_running {
        for svc in WINDIVERT_SERVICES {
            if let Ok((ok, out)) = run_silent_status("sc", &["query", svc]) {
                let up = out.to_uppercase();
                let exists = ok && !up.contains("1060");
                let active_or_pending = exists
                    && (up.contains("RUNNING")
                        || up.contains("STOP_PENDING")
                        || up.contains("START_PENDING"));
                if active_or_pending {
                    let state_tag = if up.contains("STOP_PENDING") {
                        "STOP_PENDING"
                    } else if up.contains("START_PENDING") {
                        "START_PENDING"
                    } else {
                        "RUNNING"
                    };
                    stuck_wd_svcs.push(format!("{svc} ({state_tag})"));
                }
            }
        }
    }

    items.push(if orphan_engines.is_empty() && stuck_wd_svcs.is_empty() {
        DiagnosticItem {
            id: "windivert_drv".into(),
            title: "Драйвер WinDivert".into(),
            status: "ok".into(),
            detail: if own_process_running {
                "Активен (используется текущим обходом)".into()
            } else {
                "Свободен (зависших служб и процессов не найдено)".into()
            },
            fix_action: None,
            fix_label: None,
        }
    } else {
        let mut parts = Vec::new();
        if !orphan_engines.is_empty() {
            parts.push(format!("процессы: {}", orphan_engines.join(", ")));
        }
        if !stuck_wd_svcs.is_empty() {
            parts.push(format!("службы: {}", stuck_wd_svcs.join(", ")));
        }
        DiagnosticItem {
            id: "windivert_drv".into(),
            title: "Драйвер WinDivert".into(),
            status: "warn".into(),
            detail: format!(
                "Занят при выключенном обходе ({}). Нажмите «Сбросить».",
                parts.join("; ")
            ),
            fix_action: Some("reset_windivert".into()),
            fix_label: Some("Сбросить".into()),
        }
    });

    // 7. Путь к папке zapret (кириллица / OneDrive)
    if let Some(dir) = zapret_dir {
        let s = dir.to_string_lossy();
        let has_non_ascii = !s.is_ascii();
        let in_onedrive = std::env::var("OneDrive")
            .map(|od| !od.is_empty() && s.to_lowercase().contains(&od.to_lowercase()))
            .unwrap_or(false);
        if has_non_ascii || in_onedrive {
            items.push(DiagnosticItem {
                id: "path".into(),
                title: "Путь к zapret".into(),
                status: "warn".into(),
                detail: format!("Содержит кириллицу или OneDrive: {s}"),
                fix_action: None,
                fix_label: None,
            });
        } else {
            items.push(DiagnosticItem {
                id: "path".into(),
                title: "Путь к zapret".into(),
                status: "ok".into(),
                detail: format!("Корректный ASCII-путь ({s})"),
                fix_action: None,
                fix_label: None,
            });
        }
    }

    // 8. Целостность и цифровые подписи
    let local_ver = zapret_dir
        .map(read_local_zapret_version)
        .unwrap_or_else(|| BUNDLED_VERSION.to_string());
    let integrity_rep = inspect_integrity(
        zapret_dir,
        is_bundled_mode,
        BUNDLED_VERSION,
        &local_ver,
        hash_store_path,
    );
    items.push(DiagnosticItem {
        id: "integrity".into(),
        title: "Целостность и подписи".into(),
        status: integrity_rep.status,
        detail: integrity_rep.detail,
        fix_action: None,
        fix_label: None,
    });

    let mut report = String::from("=== Диагностика Zapret UI ===\n");
    report.push_str(&format!("Версия Zapret UI: v{}\n", env!("CARGO_PKG_VERSION")));
    if let Some(dir) = zapret_dir {
        report.push_str(&format!(
            "Версия zapret: {}\n",
            read_local_zapret_version(dir)
        ));
    }
    for item in &items {
        let tag = match item.status.as_str() {
            "ok" => "[OK]",
            "warn" => "[WARN]",
            _ => "[ERR]",
        };
        report.push_str(&format!("{tag} {}: {}\n", item.title, item.detail));
    }

    DiagnosticsReport {
        items,
        text_report: report,
    }
}

pub fn append_diagnostic_items(report: &mut DiagnosticsReport, extra: Vec<DiagnosticItem>) {
    for item in extra {
        let tag = match item.status.as_str() {
            "ok" => "[OK]",
            "warn" => "[WARN]",
            _ => "[ERR]",
        };
        report
            .text_report
            .push_str(&format!("{tag} {}: {}\n", item.title, item.detail));
        report.items.push(item);
    }
}

fn parse_tcp_timestamps_enabled(output: &str) -> bool {
    for line in output.lines() {
        let low = line.to_lowercase();
        let is_ts_line = low.contains("timestamps")
            || low.contains("метки времени")
            || low.contains("rfc 1323");
        if is_ts_line {
            return low.contains("enabled")
                || low.contains("allowed")
                || low.contains("включено")
                || low.contains("включен")
                || low.contains("разрешено");
        }
    }
    false
}

pub fn clear_discord_cache() -> Result<ActionResult, String> {
    let appdata = std::env::var("APPDATA")
        .map_err(|_| "Не удалось определить переменную APPDATA.".to_string())?;
    let base = Path::new(&appdata);

    let targets = [
        ("Discord.exe", "discord", "Discord"),
        ("DiscordPTB.exe", "discordptb", "Discord PTB"),
        ("DiscordCanary.exe", "discordcanary", "Discord Canary"),
        (
            "DiscordDevelopment.exe",
            "discorddevelopment",
            "Discord Dev",
        ),
    ];

    let mut cleaned_apps: Vec<&str> = Vec::new();

    for (exe, folder, label) in targets {
        let app_dir = base.join(folder);
        if !app_dir.is_dir() {
            continue;
        }
        let existing_caches: Vec<PathBuf> = ["Cache", "Code Cache", "GPUCache"]
            .into_iter()
            .map(|sub| app_dir.join(sub))
            .filter(|p| p.is_dir())
            .collect();
        if existing_caches.is_empty() {
            continue;
        }
        let _ = run_silent("taskkill", &["/F", "/IM", exe]);

        let mut removed_any = false;
        for sub in existing_caches {
            if fs::remove_dir_all(&sub).is_ok() {
                removed_any = true;
            }
        }
        if removed_any {
            cleaned_apps.push(label);
        }
    }

    if cleaned_apps.is_empty() {
        Ok(ActionResult {
            ok: true,
            message: "Кэш Discord не найден или уже пуст.".to_string(),
        })
    } else {
        Ok(ActionResult {
            ok: true,
            message: format!("Кэш очищен: {}.", cleaned_apps.join(", ")),
        })
    }
}

fn github_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(20))
        .user_agent(concat!("ZapretUI/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| format!("Ошибка HTTP-клиента: {e}"))
}

pub async fn check_zapret_update(zapret_dir: &Path) -> Result<UpdateCheckResult, String> {
    let local_version = read_local_zapret_version(zapret_dir);
    let client = github_client()?;

    let release: GithubRelease = client
        .get(GITHUB_RELEASE_API)
        .send()
        .await
        .map_err(|e| format!("Не удалось связаться с GitHub: {e}"))?
        .error_for_status()
        .map_err(|e| format!("GitHub вернул ошибку: {e}"))?
        .json()
        .await
        .map_err(|e| format!("Не удалось разобрать ответ GitHub: {e}"))?;

    let latest = release.tag_name.trim().trim_start_matches(['v', 'V']).to_string();
    let local_clean = local_version.trim().trim_start_matches(['v', 'V']);
    let latest_sv = parse_semver(&latest);
    let local_sv = parse_semver(local_clean);
    let update_available = if latest_sv != (0, 0, 0) && local_sv != (0, 0, 0) {
        latest_sv > local_sv
    } else {
        latest != local_clean
    };

    let zip_url = release
        .assets
        .into_iter()
        .find(|a| a.name.to_lowercase().ends_with(".zip"))
        .map(|a| a.browser_download_url);

    Ok(UpdateCheckResult {
        local_version,
        latest_version: latest,
        update_available,
        release_url: release.html_url,
        zip_url,
    })
}

pub async fn update_zapret_from_github(
    zapret_dir: &Path,
    hash_store_path: Option<&Path>,
) -> Result<ActionResult, String> {
    let check = check_zapret_update(zapret_dir).await?;
    let zip_url = check
        .zip_url
        .ok_or_else(|| "В последнем релизе на GitHub не найден .zip архив.".to_string())?;
    if !zip_url.starts_with(FLOWSEAL_DOWNLOAD_PREFIX) {
        return Err(
            "Недопустимый URL архива zapret — разрешена загрузка только с официального GitHub Flowseal."
                .to_string(),
        );
    }

    let client = github_client()?;
    let bytes = client
        .get(&zip_url)
        .send()
        .await
        .map_err(|e| format!("Ошибка скачивания архива: {e}"))?
        .error_for_status()
        .map_err(|e| format!("Ошибка загрузки релиза: {e}"))?
        .bytes()
        .await
        .map_err(|e| format!("Не удалось прочитать архив: {e}"))?;

    let target = zapret_dir.to_path_buf();
    let latest_ver = check.latest_version.clone();
    let store_owned = hash_store_path.map(Path::to_path_buf);

    tokio::task::spawn_blocking(move || {
        extract_zapret_zip_verified(&bytes, &target, &latest_ver, store_owned.as_deref())
    })
    .await
    .map_err(|e| format!("Ошибка распаковки: {e}"))??;

    Ok(ActionResult {
        ok: true,
        message: format!(
            "Обновлено до zapret v{} (подпись WinDivert проверена, пользовательские списки сохранены).",
            check.latest_version
        ),
    })
}

fn copy_staging_to_target(src: &Path, dst: &Path, root_src: &Path) -> Result<(), String> {
    fs::create_dir_all(dst)
        .map_err(|e| format!("Не удалось создать папку {}: {e}", dst.display()))?;
    let entries = fs::read_dir(src)
        .map_err(|e| format!("Не удалось прочитать {}: {e}", src.display()))?;
    for entry in entries.filter_map(|e| e.ok()) {
        let src_path = entry.path();
        let file_name = entry.file_name();
        let dst_path = dst.join(&file_name);
        if src_path.is_dir() {
            copy_staging_to_target(&src_path, &dst_path, root_src)?;
            continue;
        }
        let rel = src_path
            .strip_prefix(root_src)
            .unwrap_or(&src_path)
            .to_string_lossy()
            .replace('\\', "/")
            .to_lowercase();
        if (rel.ends_with("-user.txt")
            || rel.ends_with("game_filter.enabled")
            || rel.ends_with("youtube_ws.enabled"))
            && dst_path.exists()
        {
            continue;
        }
        fs::copy(&src_path, &dst_path)
            .map_err(|e| format!("Не удалось записать {}: {e}", dst_path.display()))?;
    }
    Ok(())
}

fn extract_zapret_zip_verified(
    bytes: &[u8],
    target_dir: &Path,
    version: &str,
    hash_store_path: Option<&Path>,
) -> Result<(), String> {
    let reader = Cursor::new(bytes);
    let mut archive =
        zip::ZipArchive::new(reader).map_err(|e| format!("Повреждённый ZIP-архив: {e}"))?;

    // Detect optional single top-level wrapper folder (e.g. `zapret-discord-youtube-2.0.0/`)
    let mut common_prefix: Option<String> = None;
    for i in 0..archive.len() {
        let file = archive
            .by_index(i)
            .map_err(|e| format!("Ошибка чтения архива: {e}"))?;
        let name = file.name().replace('\\', "/");
        if let Some((first, _)) = name.split_once('/') {
            match &common_prefix {
                None => common_prefix = Some(format!("{first}/")),
                Some(p) if !name.starts_with(p.as_str()) => {
                    common_prefix = Some(String::new());
                    break;
                }
                _ => {}
            }
        } else {
            common_prefix = Some(String::new());
            break;
        }
    }
    let strip_prefix = common_prefix.unwrap_or_default();

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let staging_dir = std::env::temp_dir().join(format!(
        "ZapretUI-Staging-{}-{}",
        std::process::id(),
        nanos
    ));
    fs::create_dir_all(&staging_dir)
        .map_err(|e| format!("Не удалось создать временную папку распаковки: {e}"))?;

    let stage_result: Result<(), String> = (|| {
        for i in 0..archive.len() {
            let mut entry = archive
                .by_index(i)
                .map_err(|e| format!("Ошибка чтения элемента архива: {e}"))?;
            let Some(safe_enclosed) = entry.enclosed_name() else {
                return Err(format!(
                    "Архив содержит небезопасный путь ({}) — обновление отменено.",
                    entry.name()
                ));
            };
            let raw_name = safe_enclosed.to_string_lossy().replace('\\', "/");
            let rel = if !strip_prefix.is_empty() {
                raw_name.strip_prefix(&strip_prefix).unwrap_or(&raw_name)
            } else {
                &raw_name
            };

            if rel.is_empty() || rel.contains("..") {
                continue;
            }

            let out_path = staging_dir.join(rel);
            if entry.is_dir() {
                fs::create_dir_all(&out_path)
                    .map_err(|e| format!("Не удалось создать папку {}: {e}", out_path.display()))?;
                continue;
            }

            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent)
                    .map_err(|e| format!("Не удалось создать папку {}: {e}", parent.display()))?;
            }
            let mut out_file = fs::File::create(&out_path)
                .map_err(|e| format!("Не удалось записать {}: {e}", out_path.display()))?;
            std::io::copy(&mut entry, &mut out_file)
                .map_err(|e| format!("Ошибка записи {}: {e}", out_path.display()))?;
        }

        validate_zapret_dir(&staging_dir).map_err(|e| {
            format!("Скачанный архив не похож на корректный пакет zapret: {e}")
        })?;
        verify_windivert_driver(&staging_dir)?;

        copy_staging_to_target(&staging_dir, target_dir, &staging_dir)?;
        let _ = fs::write(target_dir.join(".zapret-ui-bundled-version"), version);
        ensure_default_user_lists(target_dir);

        if let Some(store_path) = hash_store_path {
            let _ = save_updated_dir_hashes(store_path, target_dir, version);
        }
        Ok(())
    })();

    let _ = fs::remove_dir_all(&staging_dir);
    stage_result
}

pub async fn update_ipset_from_github(zapret_dir: &Path) -> Result<ActionResult, String> {
    let client = github_client()?;
    let body = client
        .get(IPSET_UPDATE_URL)
        .send()
        .await
        .map_err(|e| format!("Не удалось загрузить ipset с GitHub: {e}"))?
        .error_for_status()
        .map_err(|e| format!("Ошибка ответа GitHub при загрузке ipset: {e}"))?
        .text()
        .await
        .map_err(|e| format!("Не удалось прочитать список ipset: {e}"))?;

    let lines = body.lines().filter(|l| !l.trim().is_empty()).count();
    if lines < 5 {
        return Err("Получен слишком короткий список IPSet — обновление отменено.".to_string());
    }

    let lists_dir = zapret_dir.join("lists");
    fs::create_dir_all(&lists_dir)
        .map_err(|e| format!("Не удалось создать папку lists: {e}"))?;

    let list_file = lists_dir.join("ipset-all.txt");
    let backup_file = lists_dir.join("ipset-all.txt.backup");
    fs::write(&list_file, &body)
        .map_err(|e| format!("Не удалось сохранить ipset-all.txt: {e}"))?;
    let _ = fs::write(&backup_file, &body);

    Ok(ActionResult {
        ok: true,
        message: format!("IPSet обновлён ({lines} подсетей), режим: loaded."),
    })
}

pub fn parse_semver(raw: &str) -> (u64, u64, u64) {
    let clean = raw
        .trim()
        .trim_start_matches(['v', 'V'])
        .split(['-', '+'])
        .next()
        .unwrap_or("0.0.0");
    let mut parts = clean.split('.').map(|p| p.parse::<u64>().unwrap_or(0));
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

pub async fn check_app_update() -> Result<AppUpdateCheck, String> {
    let current = env!("CARGO_PKG_VERSION").to_string();
    let client = github_client()?;

    let resp = client
        .get(APP_GITHUB_RELEASE_API)
        .send()
        .await
        .map_err(|e| format!("Не удалось связаться с GitHub: {e}"))?;

    if resp.status().as_u16() == 404 {
        return Ok(AppUpdateCheck {
            current_version: current.clone(),
            latest_version: current,
            update_available: false,
            release_url: "https://github.com/cani2223322-ux/zapret-ui/releases".to_string(),
            installer_url: None,
            installer_name: None,
            signature_url: None,
            signature_present: false,
            release_notes: None,
        });
    }

    let release: GithubRelease = resp
        .error_for_status()
        .map_err(|e| format!("GitHub вернул ошибку: {e}"))?
        .json()
        .await
        .map_err(|e| format!("Не удалось разобрать релиз Zapret UI: {e}"))?;

    let latest = release
        .tag_name
        .trim()
        .trim_start_matches(['v', 'V'])
        .to_string();
    let update_available = parse_semver(&latest) > parse_semver(&current);

    let installer = release
        .assets
        .iter()
        .find(|a| a.name.to_lowercase().ends_with("-setup.exe"))
        .or_else(|| {
            release
                .assets
                .iter()
                .find(|a| a.name.to_lowercase().ends_with(".exe"))
        });

    let sig_asset = installer.and_then(|inst| {
        let expected_sig = format!("{}.sig", inst.name).to_lowercase();
        release
            .assets
            .iter()
            .find(|a| a.name.to_lowercase() == expected_sig)
    });

    let notes = release
        .body
        .map(|b| b.trim().to_string())
        .filter(|b| !b.is_empty());

    Ok(AppUpdateCheck {
        current_version: current,
        latest_version: latest,
        update_available,
        release_url: release.html_url,
        installer_url: installer.map(|a| a.browser_download_url.clone()),
        installer_name: installer.map(|a| a.name.clone()),
        signature_url: sig_asset.map(|a| a.browser_download_url.clone()),
        signature_present: sig_asset.is_some(),
        release_notes: notes,
    })
}

pub struct VerifiedInstaller {
    pub path: PathBuf,
    pub expected_sha256: String,
}

pub async fn download_app_installer(updates_dir: Option<&Path>) -> Result<VerifiedInstaller, String> {
    let check = check_app_update().await?;
    if !check.update_available {
        return Err(format!(
            "У вас уже установлена последняя версия Zapret UI v{}.",
            check.current_version
        ));
    }
    let url = check
        .installer_url
        .ok_or_else(|| "В релизе на GitHub не найден .exe установщик.".to_string())?;
    if !url.starts_with(APP_DOWNLOAD_PREFIX) {
        return Err(
            "Недопустимый URL установщика — разрешено скачивание только из официального репозитория Zapret UI."
                .to_string(),
        );
    }

    let sig_url = check.signature_url.ok_or_else(|| {
        "В релизе на GitHub отсутствует файл цифровой подписи (.sig). Автоустановка заблокирована для защиты от подмены."
            .to_string()
    })?;
    if !sig_url.starts_with(APP_DOWNLOAD_PREFIX) {
        return Err("Недопустимый URL файла подписи (.sig).".to_string());
    }

    let file_name = check
        .installer_name
        .unwrap_or_else(|| format!("ZapretUI-{}-setup.exe", check.latest_version));

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(90))
        .user_agent(concat!("ZapretUI/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| format!("Ошибка HTTP-клиента: {e}"))?;

    let sig_text = client
        .get(&sig_url)
        .send()
        .await
        .map_err(|e| format!("Ошибка скачивания подписи (.sig): {e}"))?
        .error_for_status()
        .map_err(|e| format!("Не удалось загрузить файл подписи (.sig): {e}"))?
        .text()
        .await
        .map_err(|e| format!("Не удалось прочитать файл подписи (.sig): {e}"))?;

    let bytes = client
        .get(&url)
        .send()
        .await
        .map_err(|e| format!("Ошибка скачивания обновления: {e}"))?
        .error_for_status()
        .map_err(|e| format!("Ошибка загрузки установщика: {e}"))?
        .bytes()
        .await
        .map_err(|e| format!("Не удалось прочитать установщик: {e}"))?;

    // Криптографическая проверка подписи Ed25519 встроенным публичным ключом до записи на диск.
    verify_release_signature(&bytes, &sig_text)?;
    let expected_sha256 = sha256_bytes_hex(&bytes);

    let out_dir = updates_dir
        .map(Path::to_path_buf)
        .unwrap_or_else(|| std::env::temp_dir().join("ZapretUI-Update"));
    fs::create_dir_all(&out_dir)
        .map_err(|e| format!("Не удалось создать папку для обновления: {e}"))?;
    let safe_name: String = file_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let installer_path = out_dir.join(format!("{nanos}_{safe_name}"));
    fs::write(&installer_path, &bytes)
        .map_err(|e| format!("Не удалось сохранить установщик: {e}"))?;

    // Контрольная сверка SHA-256 сразу после записи (защита от подмены на лету).
    let disk_sha = sha256_file_hex(&installer_path)?;
    if !disk_sha.eq_ignore_ascii_case(&expected_sha256) {
        let _ = fs::remove_file(&installer_path);
        return Err(
            "Обнаружено изменение файла установщика после записи на диск — запуск отменён."
                .to_string(),
        );
    }

    Ok(VerifiedInstaller {
        path: installer_path,
        expected_sha256,
    })
}

/// Останавливает зависшие процессы обхода и сбрасывает службы драйвера WinDivert.
pub fn reset_windivert_driver(kill_orphan_engines: bool) -> Result<String, String> {
    if kill_orphan_engines {
        for exe in ["winws2.exe", "winws.exe", "goodbyedpi.exe"] {
            let _ = run_silent("taskkill", &["/F", "/IM", exe]);
        }
    }

    for svc in WINDIVERT_SERVICES {
        let exists = run_silent_status("sc", &["query", svc])
            .map(|(ok, out)| ok && !out.contains("1060"))
            .unwrap_or(false);
        if exists {
            let _ = run_silent_status("sc", &["stop", svc]);
            let _ = run_silent_status("sc", &["delete", svc]);
        }
    }

    std::thread::sleep(std::time::Duration::from_millis(350));

    let mut still_busy = false;
    for attempt in 0..4 {
        still_busy = run_silent_status("sc", &["query", "WinDivert"])
            .map(|(ok, out)| {
                if !ok || out.contains("1060") {
                    return false;
                }
                let up = out.to_uppercase();
                up.contains("RUNNING") || up.contains("STOP_PENDING")
            })
            .unwrap_or(false);
        if !still_busy {
            break;
        }
        if attempt < 3 {
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    }

    if still_busy {
        Ok("Служба WinDivert всё ещё удерживается ядром Windows (STOP_PENDING) — перезагрузите ПК.".to_string())
    } else {
        Ok("Драйвер WinDivert сброшен — можно запускать обход.".to_string())
    }
}

/// Применяет безопасное исправление для одного пункта диагностики по строгому allowlist.
pub fn apply_diagnostic_fix(action: &str, is_admin: bool) -> Result<ActionResult, String> {
    match parse_diagnostic_fix_action(action)? {
        DiagnosticFixKind::EnableTcpTimestamps => {
            if !is_admin {
                return Err("Для включения TCP Timestamps нужны права администратора.".to_string());
            }
            let (ok, out) = run_silent_status(
                "netsh",
                &["interface", "tcp", "set", "global", "timestamps=enabled"],
            )?;
            let enabled = run_silent("netsh", &["interface", "tcp", "show", "global"])
                .map(|s| parse_tcp_timestamps_enabled(&s))
                .unwrap_or(false);
            if ok && enabled {
                Ok(ActionResult {
                    ok: true,
                    message: "TCP Timestamps включены.".to_string(),
                })
            } else {
                let detail = out.trim();
                if detail.is_empty() {
                    Err("Не удалось включить TCP Timestamps.".to_string())
                } else {
                    Err(format!("Не удалось включить TCP Timestamps: {detail}"))
                }
            }
        }
        DiagnosticFixKind::OpenProxySettings => {
            open_windows_proxy_settings()?;
            Ok(ActionResult {
                ok: true,
                message: "Открыты настройки прокси Windows — после изменений нажмите «Проверить»."
                    .to_string(),
            })
        }
        DiagnosticFixKind::OpenNetworkSettings => {
            open_windows_network_settings()?;
            Ok(ActionResult {
                ok: true,
                message:
                    "Открыты сетевые настройки Windows (DNS) — после изменений нажмите «Проверить»."
                        .to_string(),
            })
        }
        DiagnosticFixKind::StartBfe => {
            if !is_admin {
                return Err("Для запуска службы BFE нужны права администратора.".to_string());
            }
            let (_ok, out) = run_silent_status("sc", &["start", "BFE"])?;
            std::thread::sleep(std::time::Duration::from_millis(400));
            let active = run_silent("sc", &["query", "BFE"])
                .map(|s| {
                    let up = s.to_uppercase();
                    up.contains("RUNNING") || up.contains("START_PENDING")
                })
                .unwrap_or(false);
            if active {
                Ok(ActionResult {
                    ok: true,
                    message: "Служба BFE запущена.".to_string(),
                })
            } else {
                let detail = out.trim();
                if detail.is_empty() {
                    Err("Не удалось запустить службу BFE.".to_string())
                } else {
                    Err(format!("Не удалось запустить службу BFE: {detail}"))
                }
            }
        }
        DiagnosticFixKind::ResetWinDivert => {
            if !is_admin {
                return Err("Для сброса драйвера WinDivert нужны права администратора.".to_string());
            }
            let message = reset_windivert_driver(true)?;
            Ok(ActionResult { ok: true, message })
        }
        DiagnosticFixKind::StopBypassServices(services) => {
            if !is_admin {
                return Err(
                    "Для остановки конфликтующих служб нужны права администратора.".to_string(),
                );
            }
            let mut stopped = Vec::new();
            let mut last_err = String::new();
            for svc in &services {
                match run_silent_status("sc", &["stop", svc]) {
                    Ok((true, _)) => stopped.push(svc.clone()),
                    Ok((false, out)) => {
                        let d = out.trim().to_string();
                        if !d.is_empty() {
                            last_err = d;
                        }
                    }
                    Err(e) => last_err = e,
                }
            }
            for _ in 0..6 {
                std::thread::sleep(std::time::Duration::from_millis(250));
                let any_running = stopped.iter().any(|svc| {
                    run_silent("sc", &["query", svc])
                        .map(|s| s.to_uppercase().contains("RUNNING"))
                        .unwrap_or(false)
                });
                if !any_running {
                    break;
                }
            }
            if stopped.is_empty() {
                if last_err.is_empty() {
                    Err("Не удалось остановить конфликтующие службы.".to_string())
                } else {
                    Err(format!(
                        "Не удалось остановить конфликтующие службы: {last_err}"
                    ))
                }
            } else {
                Ok(ActionResult {
                    ok: true,
                    message: format!("Остановлены службы: {}.", stopped.join(", ")),
                })
            }
        }
    }
}

pub fn open_windows_proxy_settings() -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        let verb: Vec<u16> = "open\0".encode_utf16().collect();
        let target: Vec<u16> = std::ffi::OsStr::new("ms-settings:network-proxy")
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
            // Fallback для урезанных сборок Windows (LTSC), где URI ms-settings может отсутствовать.
            let fallback = Command::new("rundll32.exe")
                .args(["shell32.dll,Control_RunDLL", "inetcpl.cpl,,4"])
                .spawn();
            if fallback.is_err() {
                return Err("Не удалось открыть настройки прокси Windows.".to_string());
            }
        }
        return Ok(());
    }
    #[cfg(not(windows))]
    {
        Err("Настройки прокси доступны только на Windows.".to_string())
    }
}

pub fn open_windows_network_settings() -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        let verb: Vec<u16> = "open\0".encode_utf16().collect();
        let target: Vec<u16> = std::ffi::OsStr::new("ms-settings:network-status")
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
            let fallback = Command::new("rundll32.exe")
                .args(["shell32.dll,Control_RunDLL", "ncpa.cpl"])
                .spawn();
            if fallback.is_err() {
                return Err("Не удалось открыть сетевые настройки Windows.".to_string());
            }
        }
        return Ok(());
    }
    #[cfg(not(windows))]
    {
        Err("Сетевые настройки доступны только на Windows.".to_string())
    }
}

/// Открывает панель Cloudflare в браузере по умолчанию (жёстко фиксированный URL).
pub fn open_cloudflare_dashboard() -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        let verb: Vec<u16> = "open\0".encode_utf16().collect();
        let target: Vec<u16> = std::ffi::OsStr::new("https://dash.cloudflare.com/")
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
            return Err("Не удалось открыть Cloudflare в браузере по умолчанию.".to_string());
        }
        return Ok(());
    }
    #[cfg(not(windows))]
    {
        Err("Открытие ссылок поддерживается только на Windows.".to_string())
    }
}

/// Открывает разрешённую ссылку GitHub в браузере по умолчанию пользователя (без привязки к Edge).
pub fn open_github_url(url: &str) -> Result<(), String> {
    let trimmed = url.trim();
    if !trimmed.starts_with("https://github.com/") {
        return Err("Разрешено открывать только ссылки https://github.com/...".to_string());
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
            return Err("Не удалось открыть ссылку в браузере по умолчанию.".to_string());
        }
        return Ok(());
    }
    #[cfg(not(windows))]
    {
        Err("Открытие ссылок поддерживается только на Windows.".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_semver_correctly() {
        assert!(parse_semver("v0.3.1") > parse_semver("0.3.0"));
        assert!(parse_semver("0.10.0") > parse_semver("0.9.9"));
        assert!(parse_semver("1.0.0") > parse_semver("0.99.99"));
        assert_eq!(parse_semver("v0.3.0"), parse_semver("0.3.0"));
        assert!(parse_semver("0.3.0-beta") == (0, 3, 0));
    }

    #[test]
    fn parses_tcp_timestamps_in_english_and_russian() {
        let en = "Receive-Side Scaling State          : enabled\n\
                  RFC 1323 Timestamps                 : enabled\n";
        assert!(parse_tcp_timestamps_enabled(en));

        let en_allowed = "RFC 1323 Timestamps                 : allowed\n";
        assert!(parse_tcp_timestamps_enabled(en_allowed));

        let en_off = "RFC 1323 Timestamps                 : disabled\n";
        assert!(!parse_tcp_timestamps_enabled(en_off));

        let ru = "Состояние масштабирования           : включено\n\
                  Метки времени RFC 1323              : включено\n";
        assert!(parse_tcp_timestamps_enabled(ru));

        let ru_off = "Метки времени RFC 1323              : отключено\n";
        assert!(!parse_tcp_timestamps_enabled(ru_off));
    }

    #[cfg(windows)]
    #[test]
    fn decodes_cp866_console_bytes_without_corrupting_russian() {
        // Слово "включено" в OEM CP866: в=0xA2, к=0xAA, л=0xAB, ю=0xEE, ч=0xE7, е=0xA5, н=0xAD, о=0xAE
        let cp866_bytes = [0xA2u8, 0xAA, 0xAB, 0xEE, 0xE7, 0xA5, 0xAD, 0xAE];
        let decoded = decode_codepage_windows(&cp866_bytes, 866).unwrap();
        assert_eq!(decoded, "включено");
    }

    #[test]
    fn validates_diagnostic_fix_action_allowlist() {
        assert_eq!(
            parse_diagnostic_fix_action("enable_tcp_timestamps").unwrap(),
            DiagnosticFixKind::EnableTcpTimestamps
        );
        assert_eq!(
            parse_diagnostic_fix_action("open_proxy_settings").unwrap(),
            DiagnosticFixKind::OpenProxySettings
        );
        assert_eq!(
            parse_diagnostic_fix_action("open_network_settings").unwrap(),
            DiagnosticFixKind::OpenNetworkSettings
        );
        assert_eq!(
            parse_diagnostic_fix_action("start_bfe").unwrap(),
            DiagnosticFixKind::StartBfe
        );
        assert_eq!(
            parse_diagnostic_fix_action("reset_windivert").unwrap(),
            DiagnosticFixKind::ResetWinDivert
        );
        assert_eq!(
            parse_diagnostic_fix_action("stop_bypass_services:goodbyedpi,winws2").unwrap(),
            DiagnosticFixKind::StopBypassServices(vec![
                "goodbyedpi".to_string(),
                "winws2".to_string()
            ])
        );

        assert!(parse_diagnostic_fix_action("unknown_action").is_err());
        assert!(parse_diagnostic_fix_action("stop_bypass_services:").is_err());
        assert!(parse_diagnostic_fix_action("stop_bypass_services:powershell").is_err());
        assert!(parse_diagnostic_fix_action("stop_bypass_services:goodbyedpi&calc").is_err());
        assert!(parse_diagnostic_fix_action("stop_bypass_services:winws2,customsvc").is_err());
    }
}
