use crate::config::validate_zapret_dir;
use crate::integrity::verify_bundled_manifest;
use std::fs;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager};

pub const BUNDLED_VERSION: &str = "2.0.0";
const MARKER_FILE: &str = ".zapret-ui-bundled-version";

pub fn find_bundled_source(app: &AppHandle) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();

    if let Ok(res_dir) = app.path().resource_dir() {
        candidates.push(res_dir.join("zapret-bundle"));
        candidates.push(res_dir.join("zapret"));
        candidates.push(
            res_dir
                .join("resources")
                .join("zapret")
                .join("zapret-discord-youtube-2.0.0"),
        );
    }

    // Fallback for `tauri dev` when running directly from source tree.
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    candidates.push(
        manifest_dir
            .join("resources")
            .join("zapret")
            .join("zapret-discord-youtube-2.0.0"),
    );

    candidates
        .into_iter()
        .find(|p| validate_zapret_dir(p).is_ok())
}

pub fn ensure_bundled_ready(app: &AppHandle) -> Result<PathBuf, String> {
    let source = find_bundled_source(app)
        .ok_or_else(|| "Встроенный пакет стратегий не найден в ресурсах приложения.".to_string())?;

    let target = resolve_ascii_runtime_dir(app);

    let marker_ver = fs::read_to_string(target.join(MARKER_FILE))
        .ok()
        .map(|v| v.trim().to_string());

    // Если папка уже содержит встроенную версию — проверяем целостность по SHA-256 манифесту.
    // Если пользователь обновил встроенную папку через GitHub до более новой версии, не перезатираем её.
    let already_synced = match marker_ver.as_deref() {
        Some(v) if v == BUNDLED_VERSION => {
            validate_zapret_dir(&target).is_ok() && verify_bundled_manifest(&target).is_ok()
        }
        Some(v) if !v.is_empty() => validate_zapret_dir(&target).is_ok(),
        _ => false,
    };

    if !already_synced {
        let src_check = verify_bundled_manifest(&source);
        if !src_check.is_ok() {
            return Err(format!(
                "Встроенные ресурсы приложения повреждены или подменены ({}). Переустановите Zapret UI.",
                src_check
                    .affected_files()
                    .into_iter()
                    .take(3)
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        copy_dir_recursive(&source, &target)?;
        fs::write(target.join(MARKER_FILE), BUNDLED_VERSION)
            .map_err(|e| format!("Не удалось записать маркер встроенного пакета: {e}"))?;
    }

    ensure_default_user_lists(&target);
    Ok(target)
}

fn resolve_ascii_runtime_dir(app: &AppHandle) -> PathBuf {
    let folder_name = format!("zapret-v{BUNDLED_VERSION}");

    if let Ok(local_data) = app.path().app_local_data_dir() {
        let candidate = local_data.join(&folder_name);
        if is_ascii_only(&candidate) {
            return candidate;
        }
    }

    if let Ok(program_data) = std::env::var("ProgramData") {
        let candidate = PathBuf::from(program_data)
            .join("ZapretUI")
            .join(&folder_name);
        if is_ascii_only(&candidate) {
            return candidate;
        }
    }

    std::env::temp_dir().join("ZapretUI").join(folder_name)
}

fn is_ascii_only(path: &Path) -> bool {
    path.to_string_lossy().is_ascii()
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst)
        .map_err(|e| format!("Не удалось создать папку {}: {e}", dst.display()))?;

    let entries = fs::read_dir(src)
        .map_err(|e| format!("Не удалось прочитать папку {}: {e}", src.display()))?;

    for entry in entries.filter_map(|e| e.ok()) {
        let src_path = entry.path();
        let file_name = entry.file_name();
        let dst_path = dst.join(&file_name);

        if src_path.is_dir() {
            copy_dir_recursive(&src_path, &dst_path)?;
        } else {
            // Preserve user-customized list files if they already exist.
            let lower = file_name.to_string_lossy().to_lowercase();
            if lower.ends_with("-user.txt") && dst_path.exists() {
                continue;
            }
            fs::copy(&src_path, &dst_path).map_err(|e| {
                format!(
                    "Не удалось скопировать {} в {}: {e}",
                    src_path.display(),
                    dst_path.display()
                )
            })?;
        }
    }

    Ok(())
}

pub fn ensure_default_user_lists(zapret_dir: &Path) {
    let lists_dir = zapret_dir.join("lists");
    if !lists_dir.is_dir() {
        return;
    }

    let ipset_exclude_user = lists_dir.join("ipset-exclude-user.txt");
    if !ipset_exclude_user.exists() {
        let _ = fs::write(&ipset_exclude_user, "203.0.113.113/32\r\n");
    }

    let list_general_user = lists_dir.join("list-general-user.txt");
    if !list_general_user.exists() {
        let _ = fs::write(
            &list_general_user,
            "# Never leave this file empty\r\ndomain.example.abc\r\n",
        );
    }

    let list_exclude_user = lists_dir.join("list-exclude-user.txt");
    if !list_exclude_user.exists() {
        let _ = fs::write(&list_exclude_user, "domain.example.abc\r\n");
    }
}
