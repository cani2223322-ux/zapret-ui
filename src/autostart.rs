//! Управление автозапуском Zapret UI с правами администратора без окна UAC
//! через Планировщик задач Windows (`schtasks`, `RunLevel=HighestAvailable`).

use std::path::Path;

pub const TASK_NAME: &str = "ZapretUI_AutoStart";

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

pub fn build_task_xml(exe_path: &Path, working_dir: &Path) -> String {
    let exe = xml_escape(&format!("\"{}\"", exe_path.to_string_lossy()));
    let dir = xml_escape(&working_dir.to_string_lossy());
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>Автозапуск Zapret UI с правами администратора без окна UAC</Description>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>true</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <IdleSettings>
      <StopOnIdleEnd>false</StopOnIdleEnd>
      <RestartOnIdle>false</RestartOnIdle>
    </IdleSettings>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <RunOnlyIfIdle>false</RunOnlyIfIdle>
    <WakeToRun>false</WakeToRun>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>7</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{exe}</Command>
      <Arguments>--autostart</Arguments>
      <WorkingDirectory>{dir}</WorkingDirectory>
    </Exec>
  </Actions>
</Task>
"#
    )
}

#[cfg(windows)]
pub fn is_autostart_enabled() -> bool {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    let Ok(out) = Command::new("schtasks")
        .args(["/Query", "/TN", TASK_NAME, "/FO", "LIST"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    else {
        return false;
    };
    if !out.status.success() {
        return false;
    }
    let text = crate::tools::decode_console_output(&out.stdout).to_lowercase();
    !text
        .lines()
        .any(|line| line.contains("disabled") || line.contains("отключено"))
}

#[cfg(not(windows))]
pub fn is_autostart_enabled() -> bool {
    false
}

#[cfg(windows)]
fn encode_utf16le_with_bom(text: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(2 + text.len() * 2);
    bytes.push(0xFF);
    bytes.push(0xFE);
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

#[cfg(windows)]
pub fn set_autostart_enabled(enabled: bool, is_admin: bool) -> Result<bool, String> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    use std::time::{SystemTime, UNIX_EPOCH};

    if !is_admin {
        return Err(
            "Для настройки автозапуска без UAC требуются права администратора.".to_string(),
        );
    }

    if !enabled {
        // Если задача уже отсутствует — считаем отключение успешным.
        let out = Command::new("schtasks")
            .args(["/Delete", "/TN", TASK_NAME, "/F"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| format!("Не удалось вызвать Планировщик задач (schtasks): {e}"))?;
        if !out.status.success() && is_autostart_enabled() {
            let err = crate::tools::decode_console_output(&out.stderr);
            return Err(format!("Не удалось удалить задачу автозапуска: {}", err.trim()));
        }
        return Ok(false);
    }

    let exe = std::env::current_exe()
        .map_err(|e| format!("Не удалось определить путь к исполняемому файлу: {e}"))?;
    let dir = exe.parent().unwrap_or_else(|| Path::new("."));

    let xml = build_task_xml(&exe, dir);
    let xml_bytes = encode_utf16le_with_bom(&xml);

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_path = std::env::temp_dir().join(format!(
        "zapret_ui_autostart_{}_{}.xml",
        std::process::id(),
        nanos
    ));
    std::fs::write(&tmp_path, xml_bytes)
        .map_err(|e| format!("Не удалось записать временный XML задачи: {e}"))?;

    let out = Command::new("schtasks")
        .args([
            "/Create",
            "/TN",
            TASK_NAME,
            "/XML",
            &tmp_path.to_string_lossy(),
            "/F",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output();

    let _ = std::fs::remove_file(&tmp_path);

    let out = out.map_err(|e| format!("Не удалось вызвать Планировщик задач (schtasks): {e}"))?;
    if !out.status.success() {
        let stderr = crate::tools::decode_console_output(&out.stderr);
        let stdout = crate::tools::decode_console_output(&out.stdout);
        let detail = if !stderr.trim().is_empty() {
            stderr.trim()
        } else {
            stdout.trim()
        };
        return Err(format!("Не удалось создать задачу автозапуска: {detail}"));
    }

    Ok(true)
}

#[cfg(not(windows))]
pub fn set_autostart_enabled(_enabled: bool, _is_admin: bool) -> Result<bool, String> {
    Err("Автозапуск поддерживается только на Windows.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_valid_task_xml_with_escaped_path_and_no_battery_limit() {
        let exe = Path::new(r"C:\Program Files\A & B <UI>\zapret-ui.exe");
        let dir = Path::new(r"C:\Program Files\A & B <UI>");
        let xml = build_task_xml(exe, dir);

        assert!(xml.contains(r#"encoding="UTF-16""#));
        assert!(xml.contains("<RunLevel>HighestAvailable</RunLevel>"));
        assert!(xml.contains("<LogonType>InteractiveToken</LogonType>"));
        assert!(xml.contains("<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>"));
        assert!(xml.contains("<StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>"));
        assert!(xml.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>"));
        assert!(xml.contains("<MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>"));
        assert!(xml.contains("<Arguments>--autostart</Arguments>"));
        assert!(xml.contains(r"&quot;C:\Program Files\A &amp; B &lt;UI&gt;\zapret-ui.exe&quot;"));
        assert!(xml.contains(r"C:\Program Files\A &amp; B &lt;UI&gt;"));
    }
}
