use crate::tg_proxy::TgProxyConfig;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub const APP_IDENTIFIER: &str = "com.zapretui.app";

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StrategyAutotestScore {
    pub tier: u8, // 3 = Discord+YT+Media, 2 = Discord+YT, 1 = partial
    pub latency_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AppConfig {
    pub zapret_dir: Option<String>,
    pub last_strategy: Option<String>,
    #[serde(default = "default_true")]
    pub minimize_to_tray: bool,
    #[serde(default)]
    pub auto_start_bypass: bool,
    #[serde(default)]
    pub start_minimized: bool,
    #[serde(default)]
    pub auto_recover_bypass: bool,
    #[serde(default = "default_true")]
    pub tray_notifications: bool,
    #[serde(default)]
    pub autotest_include_user_sites: bool,
    #[serde(default)]
    pub last_autotest_results: BTreeMap<String, StrategyAutotestScore>,
    #[serde(default)]
    pub tg_proxy: TgProxyConfig,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            zapret_dir: None,
            last_strategy: None,
            minimize_to_tray: true,
            auto_start_bypass: false,
            start_minimized: false,
            auto_recover_bypass: false,
            tray_notifications: true,
            autotest_include_user_sites: false,
            last_autotest_results: BTreeMap::new(),
            tg_proxy: TgProxyConfig::default(),
        }
    }
}

/// Папка настроек `%APPDATA%\com.zapretui.app` (совместима с v0.1–v0.5).
pub fn app_config_dir() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        if !appdata.trim().is_empty() {
            return PathBuf::from(appdata).join(APP_IDENTIFIER);
        }
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        if !local.trim().is_empty() {
            return PathBuf::from(local).join(APP_IDENTIFIER);
        }
    }
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Локальная папка данных `%LOCALAPPDATA%\com.zapretui.app` (совместима с v0.1–v0.5).
pub fn app_local_data_dir() -> Option<PathBuf> {
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        if !local.trim().is_empty() {
            return Some(PathBuf::from(local).join(APP_IDENTIFIER));
        }
    }
    None
}

pub fn load_config(path: &Path) -> AppConfig {
    match fs::read_to_string(path) {
        Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
        Err(_) => AppConfig::default(),
    }
}

pub fn save_config(path: &Path, config: &AppConfig) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Не удалось создать папку настроек: {e}"))?;
    }
    let json = serde_json::to_string_pretty(config)
        .map_err(|e| format!("Ошибка сериализации настроек: {e}"))?;
    fs::write(path, json).map_err(|e| format!("Не удалось сохранить настройки: {e}"))
}

pub fn validate_zapret_dir(dir: &Path) -> Result<(), String> {
    if !dir.exists() || !dir.is_dir() {
        return Err("Выбранная папка не существует.".to_string());
    }
    let bin_dir = dir.join("bin");
    let has_winws2 = bin_dir.join("winws2.exe").is_file();
    let has_winws = bin_dir.join("winws.exe").is_file();
    if !has_winws2 && !has_winws {
        return Err(
            "В папке не найден bin\\winws2.exe или bin\\winws.exe. Выберите корень распакованного zapret-discord-youtube."
                .to_string(),
        );
    }

    let has_bat = fs::read_dir(dir)
        .map_err(|e| format!("Не удалось прочитать содержимое папки: {e}"))?
        .filter_map(|e| e.ok())
        .any(|entry| {
            let name = entry.file_name().to_string_lossy().to_lowercase();
            name.starts_with("general") && name.ends_with(".bat") && entry.path().is_file()
        });

    if !has_bat {
        return Err(
            "В выбранной папке не найдены файлы стратегий general*.bat.".to_string(),
        );
    }

    Ok(())
}

pub fn auto_detect_zapret_dir() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();

    if let Ok(exe_path) = std::env::current_exe() {
        if let Some(exe_dir) = exe_path.parent() {
            candidates.push(exe_dir.to_path_buf());
            candidates.push(exe_dir.join("zapret"));
            candidates.push(exe_dir.join("zapret-discord-youtube"));
            if let Some(parent) = exe_dir.parent() {
                candidates.push(parent.join("zapret"));
                candidates.push(parent.join("zapret-discord-youtube"));
            }
        }
    }

    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.clone());
        candidates.push(cwd.join("zapret"));
        candidates.push(cwd.join("zapret-discord-youtube"));
    }

    for candidate in candidates {
        if validate_zapret_dir(&candidate).is_ok() {
            return Some(candidate);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(prefix: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("{prefix}_{nanos}_{}", std::process::id()))
    }

    #[test]
    fn save_and_load_config_roundtrip() {
        let root = unique_temp_dir("zapret_ui_cfg");
        let cfg_path = root.join("config.json");

        let mut results = BTreeMap::new();
        results.insert(
            "general (ALT4).bat".to_string(),
            StrategyAutotestScore {
                tier: 3,
                latency_ms: 94,
            },
        );

        let original = AppConfig {
            zapret_dir: Some(r"C:\Tools\zapret-discord-youtube".to_string()),
            last_strategy: Some("general (FAKE TLS AUTO).bat".to_string()),
            minimize_to_tray: true,
            auto_start_bypass: true,
            start_minimized: true,
            auto_recover_bypass: true,
            tray_notifications: false,
            autotest_include_user_sites: true,
            last_autotest_results: results,
            tg_proxy: TgProxyConfig {
                port: 1555,
                secret: "0102030405060708090a0b0c0d0e0f10".to_string(),
                auto_start: true,
                dc_redirects: vec!["4:149.154.167.220".to_string()],
                enable_cf_proxy: true,
                enable_h2_media: false,
                cf_user_domains: vec!["example.com".to_string()],
                cf_worker_domains: vec!["w.workers.dev".to_string()],
                allow_lan: true,
            },
        };

        save_config(&cfg_path, &original).expect("config should save");
        let loaded = load_config(&cfg_path);
        assert_eq!(loaded, original);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn loads_legacy_v0_5_config_with_defaults() {
        let legacy = r#"{
            "zapret_dir": "C:\\Tools\\zapret",
            "last_strategy": "general.bat",
            "minimize_to_tray": false
        }"#;
        let parsed: AppConfig = serde_json::from_str(legacy).expect("legacy json should parse");
        assert_eq!(parsed.zapret_dir.as_deref(), Some(r"C:\Tools\zapret"));
        assert_eq!(parsed.last_strategy.as_deref(), Some("general.bat"));
        assert!(!parsed.minimize_to_tray);
        assert!(!parsed.auto_start_bypass);
        assert!(!parsed.start_minimized);
        assert!(!parsed.auto_recover_bypass);
        assert!(parsed.tray_notifications);
        assert!(!parsed.autotest_include_user_sites);
        assert!(parsed.last_autotest_results.is_empty());
        assert_eq!(parsed.tg_proxy.port, 1443);
        assert!(parsed.tg_proxy.enable_cf_proxy);
        assert!(parsed.tg_proxy.enable_h2_media);
        assert!(!parsed.tg_proxy.auto_start);
        assert!(!parsed.tg_proxy.allow_lan);
    }

    #[test]
    fn validate_dir_detects_missing_binaries_and_valid_layout() {
        let root = unique_temp_dir("zapret_ui_dir");
        fs::create_dir_all(root.join("bin")).unwrap();

        assert!(validate_zapret_dir(&root).is_err());

        fs::write(root.join("bin").join("winws2.exe"), b"stub").unwrap();
        assert!(validate_zapret_dir(&root).is_err());

        fs::write(root.join("general.bat"), b"@echo off\n").unwrap();
        assert!(validate_zapret_dir(&root).is_ok());

        let _ = fs::remove_dir_all(&root);
    }
}
