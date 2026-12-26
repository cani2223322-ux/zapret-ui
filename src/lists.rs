use crate::bundled::ensure_default_user_lists;
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize)]
pub struct UserListData {
    pub kind: String, // "general" | "exclude" | "ipset_exclude"
    pub file_name: String,
    pub content: String,
    pub entry_count: usize,
}

#[derive(Debug, Clone)]
pub struct AddListEntryOutcome {
    pub data: UserListData,
    pub normalized_entry: String,
    pub already_existed: bool,
}

fn resolve_list_file(zapret_dir: &Path, kind: &str) -> Result<(String, PathBuf), String> {
    let file_name = match kind {
        "general" => "list-general-user.txt",
        "exclude" => "list-exclude-user.txt",
        "ipset_exclude" => "ipset-exclude-user.txt",
        _ => return Err(format!("Неизвестный тип списка: {kind}")),
    };
    Ok((
        file_name.to_string(),
        zapret_dir.join("lists").join(file_name),
    ))
}

fn default_placeholder(kind: &str) -> &'static str {
    match kind {
        "ipset_exclude" => "203.0.113.113/32\r\n",
        "general" => "# Never leave this file empty\r\ndomain.example.abc\r\n",
        _ => "domain.example.abc\r\n",
    }
}

pub fn count_entries(content: &str) -> usize {
    content
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .count()
}

pub fn read_user_list(zapret_dir: &Path, kind: &str) -> Result<UserListData, String> {
    ensure_default_user_lists(zapret_dir);
    let (file_name, path) = resolve_list_file(zapret_dir, kind)?;
    let raw = fs::read_to_string(&path).unwrap_or_else(|_| default_placeholder(kind).to_string());
    // Нормализуем переносы строк в \n для редактора, на диск всегда пишем \r\n
    let content = raw.replace("\r\n", "\n");
    let entry_count = count_entries(&content);
    Ok(UserListData {
        kind: kind.to_string(),
        file_name,
        content,
        entry_count,
    })
}

pub fn save_user_list(
    zapret_dir: &Path,
    kind: &str,
    raw_content: &str,
) -> Result<UserListData, String> {
    let lists_dir = zapret_dir.join("lists");
    fs::create_dir_all(&lists_dir)
        .map_err(|e| format!("Не удалось создать папку lists: {e}"))?;

    let (file_name, path) = resolve_list_file(zapret_dir, kind)?;

    let cleaned_lines: Vec<&str> = raw_content
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();

    // Flowseal winws2 requires non-empty user list files; keep safe placeholder if cleared.
    let disk_content = if cleaned_lines.iter().all(|l| l.starts_with('#')) {
        default_placeholder(kind).to_string()
    } else {
        let mut s = cleaned_lines.join("\r\n");
        s.push_str("\r\n");
        s
    };

    fs::write(&path, &disk_content)
        .map_err(|e| format!("Не удалось сохранить {file_name}: {e}"))?;

    let ui_content = disk_content.replace("\r\n", "\n");
    let entry_count = count_entries(&ui_content);
    Ok(UserListData {
        kind: kind.to_string(),
        file_name,
        content: ui_content,
        entry_count,
    })
}

pub fn add_user_list_entry(
    zapret_dir: &Path,
    kind: &str,
    entry: &str,
) -> Result<AddListEntryOutcome, String> {
    let clean = normalize_entry(kind, entry)?;
    let current = read_user_list(zapret_dir, kind)?;

    let already_present = current
        .content
        .lines()
        .map(str::trim)
        .any(|l| l.eq_ignore_ascii_case(&clean));

    if already_present {
        return Ok(AddListEntryOutcome {
            data: current,
            normalized_entry: clean,
            already_existed: true,
        });
    }

    let mut updated = current.content;
    if !updated.ends_with('\n') && !updated.is_empty() {
        updated.push('\n');
    }
    updated.push_str(&clean);
    updated.push('\n');

    let data = save_user_list(zapret_dir, kind, &updated)?;
    Ok(AddListEntryOutcome {
        data,
        normalized_entry: clean,
        already_existed: false,
    })
}

fn normalize_entry(kind: &str, raw: &str) -> Result<String, String> {
    let mut s = raw.trim().to_string();
    if s.is_empty() {
        return Err("Введите домен или IP-адрес.".to_string());
    }
    if kind != "ipset_exclude" {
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
        s = s.trim_start_matches("www.").to_lowercase();
    }
    if s.is_empty() {
        return Err("Введите корректный домен или IP-адрес.".to_string());
    }
    if s.contains(char::is_whitespace) {
        return Err("Запись не должна содержать пробелы.".to_string());
    }
    Ok(s)
}

/// Правильное русское склонение для счётчика записей.
pub fn format_entries_count(n: usize) -> String {
    let mod100 = n % 100;
    let mod10 = n % 10;
    let word = if (11..=14).contains(&mod100) {
        "записей"
    } else {
        match mod10 {
            1 => "запись",
            2..=4 => "записи",
            _ => "записей",
        }
    };
    format!("{n} {word}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn saves_normalizes_detects_duplicates_and_protects_empty_user_list() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("zapret_lists_{nanos}_{}", std::process::id()));
        fs::create_dir_all(dir.join("lists")).unwrap();

        let added = add_user_list_entry(&dir, "general", "https://www.ChatGPT.com/path").unwrap();
        assert!(!added.already_existed);
        assert_eq!(added.normalized_entry, "chatgpt.com");
        assert!(added.data.content.contains("chatgpt.com"));

        // Повторное добавление честно помечается как already_existed
        let dup = add_user_list_entry(&dir, "general", "chatgpt.com").unwrap();
        assert!(dup.already_existed);

        // Clearing file keeps safe placeholder
        let cleared = save_user_list(&dir, "general", "   \n  ").unwrap();
        assert!(cleared.content.contains("domain.example.abc"));
        assert!(cleared.entry_count >= 1);

        assert_eq!(format_entries_count(1), "1 запись");
        assert_eq!(format_entries_count(2), "2 записи");
        assert_eq!(format_entries_count(5), "5 записей");
        assert_eq!(format_entries_count(11), "11 записей");
        assert_eq!(format_entries_count(21), "21 запись");

        let _ = fs::remove_dir_all(&dir);
    }
}
