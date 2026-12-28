//! Экспорт и импорт резервной копии настроек Zapret UI (конфиг, секрет TG Proxy и пользовательские списки).

use crate::config::{save_config, validate_zapret_dir, AppConfig};
use crate::lists::{read_user_list, save_user_list};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

const BACKUP_SCHEMA_VERSION: u32 = 1;
const MAX_BACKUP_BYTES: u64 = 5 * 1024 * 1024;
const LIST_KINDS: &[&str] = &["general", "exclude", "ipset_exclude"];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SettingsBackup {
    pub schema_version: u32,
    pub exported_at_unix: u64,
    pub app_version: String,
    pub config: AppConfig,
    #[serde(default)]
    pub user_lists: BTreeMap<String, String>,
}

pub fn export_backup(
    config: &AppConfig,
    zapret_dir: Option<&Path>,
    dest: &Path,
) -> Result<String, String> {
    let mut user_lists = BTreeMap::new();
    if let Some(dir) = zapret_dir {
        for &kind in LIST_KINDS {
            if let Ok(list) = read_user_list(dir, kind) {
                user_lists.insert(kind.to_string(), list.content);
            }
        }
    }

    let exported_at_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let backup = SettingsBackup {
        schema_version: BACKUP_SCHEMA_VERSION,
        exported_at_unix,
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        config: config.clone(),
        user_lists,
    };

    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Не удалось создать папку для резервной копии: {e}"))?;
    }
    let json = serde_json::to_string_pretty(&backup)
        .map_err(|e| format!("Ошибка сериализации резервной копии: {e}"))?;
    fs::write(dest, json).map_err(|e| format!("Не удалось записать файл резервной копии: {e}"))?;

    Ok(format!(
        "Резервная копия сохранена ({} списков): {}",
        backup.user_lists.len(),
        dest.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("backup.json")
    ))
}

pub fn import_backup(
    src: &Path,
    config_path: &Path,
    bundled_dir: Option<&Path>,
    fallback_dir: Option<&Path>,
) -> Result<(AppConfig, usize), String> {
    let meta = fs::metadata(src)
        .map_err(|e| format!("Не удалось открыть файл резервной копии: {e}"))?;
    if meta.len() > MAX_BACKUP_BYTES {
        return Err("Файл резервной копии слишком большой (лимит 5 МБ).".to_string());
    }

    let raw = fs::read_to_string(src)
        .map_err(|e| format!("Не удалось прочитать файл резервной копии: {e}"))?;
    let mut backup: SettingsBackup = serde_json::from_str(&raw)
        .map_err(|e| format!("Некорректный формат файла резервной копии: {e}"))?;

    if backup.schema_version != BACKUP_SCHEMA_VERSION {
        return Err(format!(
            "Неподдерживаемая версия резервной копии: {}",
            backup.schema_version
        ));
    }

    backup.config.tg_proxy.cf_user_domains =
        crate::tg_proxy::transport::normalize_domain_list(&backup.config.tg_proxy.cf_user_domains);
    backup.config.tg_proxy.cf_worker_domains = crate::tg_proxy::transport::normalize_domain_list(
        &backup.config.tg_proxy.cf_worker_domains,
    );
    backup.config.tg_proxy.ensure_secret();
    backup.config.tg_proxy.validate()?;

    // Если путь zapret_dir из бэкапа невалиден на этом ПК — сбрасываем на встроенные стратегии.
    let imported_valid_dir = backup
        .config
        .zapret_dir
        .as_deref()
        .map(Path::new)
        .filter(|p| validate_zapret_dir(p).is_ok())
        .map(Path::to_path_buf);

    if imported_valid_dir.is_none() {
        backup.config.zapret_dir = None;
    }

    save_config(config_path, &backup.config)?;

    let target_lists_dir = imported_valid_dir
        .as_deref()
        .or(bundled_dir)
        .or(fallback_dir);

    let mut restored_lists = 0usize;
    if let Some(dir) = target_lists_dir {
        for &kind in LIST_KINDS {
            if let Some(content) = backup.user_lists.get(kind) {
                if save_user_list(dir, kind, content).is_ok() {
                    restored_lists += 1;
                }
            }
        }
    }

    Ok((backup.config, restored_lists))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::load_config;

    fn unique_temp_dir(prefix: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("{prefix}_{nanos}_{}", std::process::id()))
    }

    #[test]
    fn export_and_import_backup_roundtrip_restores_config_and_lists() {
        let root = unique_temp_dir("zapret_backup_test");
        let src_dir = root.join("src_zapret");
        let dst_dir = root.join("dst_zapret");
        fs::create_dir_all(src_dir.join("lists")).unwrap();
        fs::create_dir_all(dst_dir.join("bin")).unwrap();
        fs::create_dir_all(dst_dir.join("lists")).unwrap();
        fs::write(dst_dir.join("bin").join("winws2.exe"), b"stub").unwrap();
        fs::write(dst_dir.join("general.bat"), b"@echo off\n").unwrap();

        save_user_list(&src_dir, "general", "chatgpt.com\nopenai.com\n").unwrap();
        save_user_list(&src_dir, "exclude", "gosuslugi.ru\n").unwrap();

        let mut cfg = AppConfig::default();
        cfg.tray_notifications = false;
        cfg.autotest_include_user_sites = true;
        cfg.tg_proxy.port = 1777;
        cfg.tg_proxy.secret = "0102030405060708090a0b0c0d0e0f10".to_string();
        cfg.tg_proxy.allow_lan = true;
        cfg.zapret_dir = Some(root.join("missing_old_dir").to_string_lossy().to_string());

        let backup_path = root.join("zapret-ui-backup.json");
        export_backup(&cfg, Some(&src_dir), &backup_path).unwrap();

        let new_cfg_path = root.join("appdata").join("config.json");
        let (restored_cfg, count) =
            import_backup(&backup_path, &new_cfg_path, Some(&dst_dir), None).unwrap();

        assert_eq!(count, 3);
        assert!(restored_cfg.zapret_dir.is_none());
        assert!(!restored_cfg.tray_notifications);
        assert!(restored_cfg.autotest_include_user_sites);
        assert_eq!(restored_cfg.tg_proxy.port, 1777);
        assert!(restored_cfg.tg_proxy.allow_lan);

        let disk_cfg = load_config(&new_cfg_path);
        assert_eq!(disk_cfg.tg_proxy.port, 1777);

        let general = read_user_list(&dst_dir, "general").unwrap();
        assert!(general.content.contains("chatgpt.com"));
        let exclude = read_user_list(&dst_dir, "exclude").unwrap();
        assert!(exclude.content.contains("gosuslugi.ru"));

        let _ = fs::remove_dir_all(&root);
    }
}
