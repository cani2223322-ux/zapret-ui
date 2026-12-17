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

fn run_silent(program: &str, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new(program);
    cmd.args(args);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let out = cmd.output().ok()?;
    let mut combined = String::from_utf8_lossy(&out.stdout).to_string();
    if !out.stderr.is_empty() {
        combined.push('\n');
        combined.push_str(&String::from_utf8_lossy(&out.stderr));
    }
    Some(combined)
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
) -> DiagnosticsReport {
    let mut items: Vec<DiagnosticItem> = Vec::new();

    // 1. Права администратора
    items.push(if is_admin {
        DiagnosticItem {
            id: "admin".into(),
            title: "Права администратора".into(),
            status: "ok".into(),
            detail: "Запущено с правами администратора".into(),
        }
    } else {
        DiagnosticItem {
            id: "admin".into(),
            title: "Права администратора".into(),
            status: "error".into(),
            detail: "Нет прав администратора — драйвер WinDivert не запустится".into(),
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
        }
    } else {
        DiagnosticItem {
            id: "bfe".into(),
            title: "Служба BFE".into(),
            status: "error".into(),
            detail: "Служба BFE не запущена — необходима для WinDivert".into(),
        }
    });

    // 3. TCP Timestamps
    let tcp_ts = run_silent("netsh", &["interface", "tcp", "show", "global"])
        .map(|s| {
            let low = s.to_lowercase();
            low.contains("timestamps") && (low.contains("enabled") || low.contains("включено"))
        })
        .unwrap_or(false);
    items.push(if tcp_ts {
        DiagnosticItem {
            id: "tcp_ts".into(),
            title: "TCP Timestamps".into(),
            status: "ok".into(),
            detail: "Включены".into(),
        }
    } else {
        DiagnosticItem {
            id: "tcp_ts".into(),
            title: "TCP Timestamps".into(),
            status: "warn".into(),
            detail: "Выключены (рекомендуется netsh interface tcp set global timestamps=enabled)".into(),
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
    .map(|s| s.contains("0x1"))
    .unwrap_or(false);
    items.push(if !proxy_enabled {
        DiagnosticItem {
            id: "proxy".into(),
            title: "Системный прокси".into(),
            status: "ok".into(),
            detail: "Отключён".into(),
        }
    } else {
        DiagnosticItem {
            id: "proxy".into(),
            title: "Системный прокси".into(),
            status: "warn".into(),
            detail: "Включён системный прокси — может мешать обходу".into(),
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
        }
    } else {
        DiagnosticItem {
            id: "conflicts".into(),
            title: "Конфликтный софт".into(),
            status: "warn".into(),
            detail: format!("Найдено: {}", conflicts.join(", ")),
        }
    });

    // 6. Сторонние службы обхода DPI
    let mut bypass_conflicts: Vec<&str> = Vec::new();
    for svc in ["goodbyedpi", "discordfix_zapret", "winws1", "winws2", "zapret"] {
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
        }
    } else {
        DiagnosticItem {
            id: "bypass_svc".into(),
            title: "Сторонние службы DPI".into(),
            status: "warn".into(),
            detail: format!("Активна служба: {}", bypass_conflicts.join(", ")),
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
            });
        } else {
            items.push(DiagnosticItem {
                id: "path".into(),
                title: "Путь к zapret".into(),
                status: "ok".into(),
                detail: format!("Корректный ASCII-путь ({s})"),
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
    });

    let mut report = String::from("=== Диагностика Zapret UI ===\n");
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
        let _ = run_silent("taskkill", &["/F", "/IM", exe]);

        let mut removed_any = false;
        for cache_sub in ["Cache", "Code Cache", "GPUCache"] {
            let sub = app_dir.join(cache_sub);
            if sub.is_dir() {
                if fs::remove_dir_all(&sub).is_ok() {
                    removed_any = true;
                }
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

    let latest = release.tag_name.trim_start_matches('v').to_string();
    let local_clean = local_version.trim_start_matches('v');
    let update_available = latest != local_clean;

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

    // Распаковываем сначала во временную staging-папку, проверяем структуру и подпись драйвера.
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
            // Надёжная защита от zip-slip (проверка enclosed_name)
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

pub fn open_github_url(url: &str) -> Result<(), String> {
    let trimmed = url.trim();
    if !trimmed.starts_with("https://github.com/") {
        return Err("Разрешено открывать только ссылки https://github.com/...".to_string());
    }
    #[cfg(windows)]
    {
        Command::new("explorer")
            .arg(trimmed)
            .spawn()
            .map_err(|e| format!("Не удалось открыть браузер: {e}"))?;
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
}
