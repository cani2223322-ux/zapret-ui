use crate::strategy::ParsedCommand;
use serde::Serialize;
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

#[cfg(windows)]
use std::os::windows::io::AsRawHandle;
#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const PIPE_TAIL_LIMIT: usize = 8192;

pub type ProcessExitCallback = Arc<dyn Fn(ProcessStatus) + Send + Sync + 'static>;

type PipeTailBuf = Arc<Mutex<Vec<u8>>>;

#[derive(Debug, Clone, Serialize)]
pub struct ProcessStatus {
    pub state: String, // "stopped" | "starting" | "running" | "error"
    pub strategy: Option<String>,
    pub engine: Option<String>,
    pub pid: Option<u32>,
    pub error: Option<String>,
    #[serde(skip)]
    pub started_at: Option<Instant>,
}

impl Default for ProcessStatus {
    fn default() -> Self {
        Self {
            state: "stopped".to_string(),
            strategy: None,
            engine: None,
            pid: None,
            error: None,
            started_at: None,
        }
    }
}

pub fn format_uptime(d: Duration) -> String {
    let total_secs = d.as_secs();
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours}ч {mins:02}м")
    } else if mins > 0 {
        format!("{mins}м {secs:02}с")
    } else {
        format!("{secs}с")
    }
}

#[cfg(windows)]
struct JobObject {
    handle: windows_sys::Win32::Foundation::HANDLE,
}

#[cfg(windows)]
unsafe impl Send for JobObject {}

#[cfg(windows)]
impl JobObject {
    fn create_kill_on_close() -> Option<Self> {
        use std::mem::{size_of, zeroed};
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::JobObjects::{
            CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        };

        unsafe {
            let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if handle.is_null() {
                return None;
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;

            let ok = SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            if ok == 0 {
                CloseHandle(handle);
                return None;
            }
            Some(Self { handle })
        }
    }

    fn assign(&self, child: &Child) {
        use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;
        unsafe {
            let proc_handle = child.as_raw_handle();
            let _ = AssignProcessToJobObject(self.handle, proc_handle.cast());
        }
    }
}

#[cfg(windows)]
impl Drop for JobObject {
    fn drop(&mut self) {
        use windows_sys::Win32::Foundation::CloseHandle;
        unsafe {
            if !self.handle.is_null() {
                CloseHandle(self.handle);
            }
        }
    }
}

struct RunningHandle {
    generation: u64,
    child: Arc<Mutex<Option<Child>>>,
    _stdout_buf: PipeTailBuf,
    _stderr_buf: PipeTailBuf,
    #[cfg(windows)]
    _job: Option<JobObject>,
}

pub struct ProcessManager {
    generation: u64,
    running: Option<RunningHandle>,
    status: ProcessStatus,
    last_stdout: PipeTailBuf,
    last_stderr: PipeTailBuf,
    last_launch_label: Option<String>,
}

impl Default for ProcessManager {
    fn default() -> Self {
        Self {
            generation: 0,
            running: None,
            status: ProcessStatus::default(),
            last_stdout: Arc::new(Mutex::new(Vec::new())),
            last_stderr: Arc::new(Mutex::new(Vec::new())),
            last_launch_label: None,
        }
    }
}

impl ProcessManager {
    pub fn status(&self) -> ProcessStatus {
        self.status.clone()
    }

    pub fn recent_logs(&self) -> String {
        let out_bytes = self
            .last_stdout
            .lock()
            .map(|b| b.clone())
            .unwrap_or_default();
        let err_bytes = self
            .last_stderr
            .lock()
            .map(|b| b.clone())
            .unwrap_or_default();

        let out_text = crate::tools::decode_console_output(&out_bytes);
        let err_text = crate::tools::decode_console_output(&err_bytes);
        let out_trim = out_text.trim();
        let err_trim = err_text.trim();

        if out_trim.is_empty() && err_trim.is_empty() {
            return String::new();
        }

        let mut result = String::new();
        if let Some(ref label) = self.last_launch_label {
            result.push('[');
            result.push_str(label);
            result.push_str("]\n");
        }
        if !out_trim.is_empty() {
            result.push_str(out_trim);
        }
        if !err_trim.is_empty() {
            if !out_trim.is_empty() {
                result.push_str("\n--- stderr ---\n");
            }
            result.push_str(err_trim);
        }
        result
    }

    pub fn clear_logs(&mut self) {
        if let Ok(mut b) = self.last_stdout.lock() {
            b.clear();
        }
        if let Ok(mut b) = self.last_stderr.lock() {
            b.clear();
        }
    }

    pub fn stop(&mut self) -> ProcessStatus {
        self.generation = self.generation.wrapping_add(1);
        if let Some(handle) = self.running.take() {
            if let Ok(mut guard) = handle.child.lock() {
                if let Some(mut child) = guard.take() {
                    let _ = child.kill();
                    let _ = child.wait();
                }
            }
            // Dropping `_job` closes the Job Object handle and terminates any descendants.
        }
        self.status = ProcessStatus {
            state: "stopped".to_string(),
            strategy: self.status.strategy.clone(),
            engine: None,
            pid: None,
            error: None,
            started_at: None,
        };
        self.status.clone()
    }

    pub fn set_error(&mut self, strategy: Option<String>, error: String) -> ProcessStatus {
        self.stop();
        self.status = ProcessStatus {
            state: "error".to_string(),
            strategy,
            engine: None,
            pid: None,
            error: Some(error),
            started_at: None,
        };
        self.status.clone()
    }
}

fn trim_leading_utf8_continuations(buf: &mut Vec<u8>) {
    let mut drop_n = 0usize;
    while drop_n < 3 && drop_n < buf.len() && (buf[drop_n] & 0xC0) == 0x80 {
        drop_n += 1;
    }
    if drop_n > 0 {
        buf.drain(..drop_n);
    }
}

/// Читает pipe дочернего процесса до EOF, сохраняя только последние `PIPE_TAIL_LIMIT` байт,
/// чтобы процесс никогда не блокировался на заполненном Windows pipe-буфере (~4 КБ).
fn spawn_pipe_drain<R: Read + Send + 'static>(mut pipe: R, buf_arc: PipeTailBuf) -> JoinHandle<()> {
    std::thread::spawn(move || {
        let mut chunk = [0u8; 4096];
        loop {
            match pipe.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    if let Ok(mut buf) = buf_arc.lock() {
                        if n >= PIPE_TAIL_LIMIT {
                            buf.clear();
                            buf.extend_from_slice(&chunk[n - PIPE_TAIL_LIMIT..n]);
                            trim_leading_utf8_continuations(&mut buf);
                        } else {
                            let overflow = (buf.len() + n).saturating_sub(PIPE_TAIL_LIMIT);
                            if overflow > 0 {
                                buf.drain(..overflow);
                                buf.extend_from_slice(&chunk[..n]);
                                trim_leading_utf8_continuations(&mut buf);
                            } else {
                                buf.extend_from_slice(&chunk[..n]);
                            }
                        }
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
    })
}

pub fn start_process(
    manager: &Arc<Mutex<ProcessManager>>,
    on_exit: Option<ProcessExitCallback>,
    strategy_name: String,
    parsed: ParsedCommand,
) -> ProcessStatus {
    // Stop any active instance first.
    {
        let mut guard = manager.lock().unwrap();
        guard.stop();
        guard.status = ProcessStatus {
            state: "starting".to_string(),
            strategy: Some(strategy_name.clone()),
            engine: Some(parsed.engine.clone()),
            pid: None,
            error: None,
            started_at: None,
        };
    }

    let mut cmd = Command::new(&parsed.executable);
    cmd.args(&parsed.args)
        .current_dir(&parsed.working_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(err) => {
            let status = ProcessStatus {
                state: "error".to_string(),
                strategy: Some(strategy_name),
                engine: Some(parsed.engine),
                pid: None,
                error: Some(format!("Не удалось запустить процесс: {err}")),
                started_at: None,
            };
            let mut guard = manager.lock().unwrap();
            guard.status = status.clone();
            return status;
        }
    };

    // Сразу дренируем stdout/stderr в фоновых потоках, чтобы избежать дедлока pipe у winws2.exe.
    let stdout_buf: PipeTailBuf = Arc::new(Mutex::new(Vec::new()));
    let stderr_buf: PipeTailBuf = Arc::new(Mutex::new(Vec::new()));
    if let Some(stdout) = child.stdout.take() {
        let _ = spawn_pipe_drain(stdout, Arc::clone(&stdout_buf));
    }
    if let Some(stderr) = child.stderr.take() {
        let _ = spawn_pipe_drain(stderr, Arc::clone(&stderr_buf));
    }
    {
        let mut guard = manager.lock().unwrap();
        guard.last_stdout = Arc::clone(&stdout_buf);
        guard.last_stderr = Arc::clone(&stderr_buf);
        guard.last_launch_label = Some(format!("{} • {}", parsed.engine, strategy_name));
    }

    #[cfg(windows)]
    let job = JobObject::create_kill_on_close();
    #[cfg(windows)]
    if let Some(ref j) = job {
        j.assign(&child);
    }

    // Brief startup health check (~350 ms) to catch immediate argument/driver failures.
    std::thread::sleep(Duration::from_millis(350));
    match child.try_wait() {
        Ok(Some(exit_status)) => {
            let err_text = read_child_failure(&stderr_buf, &stdout_buf, exit_status.code());
            let status = ProcessStatus {
                state: "error".to_string(),
                strategy: Some(strategy_name),
                engine: Some(parsed.engine),
                pid: None,
                error: Some(err_text),
                started_at: None,
            };
            let mut guard = manager.lock().unwrap();
            guard.status = status.clone();
            return status;
        }
        Ok(None) => {}
        Err(err) => {
            let _ = child.kill();
            let status = ProcessStatus {
                state: "error".to_string(),
                strategy: Some(strategy_name),
                engine: Some(parsed.engine),
                pid: None,
                error: Some(format!("Ошибка проверки состояния процесса: {err}")),
                started_at: None,
            };
            let mut guard = manager.lock().unwrap();
            guard.status = status.clone();
            return status;
        }
    }

    let pid = child.id();
    let child_arc = Arc::new(Mutex::new(Some(child)));
    let generation: u64;

    let running_status = ProcessStatus {
        state: "running".to_string(),
        strategy: Some(strategy_name.clone()),
        engine: Some(parsed.engine.clone()),
        pid: Some(pid),
        error: None,
        started_at: Some(Instant::now()),
    };

    {
        let mut guard = manager.lock().unwrap();
        guard.generation = guard.generation.wrapping_add(1);
        generation = guard.generation;
        guard.running = Some(RunningHandle {
            generation,
            child: Arc::clone(&child_arc),
            _stdout_buf: Arc::clone(&stdout_buf),
            _stderr_buf: Arc::clone(&stderr_buf),
            #[cfg(windows)]
            _job: job,
        });
        guard.status = running_status.clone();
    }

    // Background watcher detects unexpected crashes while running.
    let manager_bg = Arc::clone(manager);
    let strategy_bg = strategy_name;
    let engine_bg = parsed.engine;
    let stdout_bg = Arc::clone(&stdout_buf);
    let stderr_bg = Arc::clone(&stderr_buf);

    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(600));

        // Check if this generation is still active.
        let is_current = {
            let guard = manager_bg.lock().unwrap();
            guard
                .running
                .as_ref()
                .map(|r| r.generation == generation)
                .unwrap_or(false)
        };
        if !is_current {
            break;
        }

        let exited: Option<Option<i32>> = {
            if let Ok(mut cg) = child_arc.lock() {
                if let Some(ref mut c) = *cg {
                    match c.try_wait() {
                        Ok(Some(st)) => Some(st.code()),
                        Ok(None) => None,
                        Err(_) => Some(None),
                    }
                } else {
                    break;
                }
            } else {
                break;
            }
        };

        if let Some(code) = exited {
            if let Ok(mut cg) = child_arc.lock() {
                let _ = cg.take();
            }
            let reason = read_child_failure(&stderr_bg, &stdout_bg, code);

            let updated = {
                let mut guard = manager_bg.lock().unwrap();
                let still_same = guard
                    .running
                    .as_ref()
                    .map(|r| r.generation == generation)
                    .unwrap_or(false);
                if !still_same {
                    break;
                }
                guard.running = None;
                let st = ProcessStatus {
                    state: "error".to_string(),
                    strategy: Some(strategy_bg),
                    engine: Some(engine_bg),
                    pid: None,
                    error: Some(reason),
                    started_at: None,
                };
                guard.status = st.clone();
                st
            };

            if let Some(ref cb) = on_exit {
                cb(updated);
            }
            break;
        }
    });

    running_status
}

fn read_child_failure(
    stderr_buf: &PipeTailBuf,
    stdout_buf: &PipeTailBuf,
    code: Option<i32>,
) -> String {
    // Даём reader-потокам дочитать хвост вывода до EOF после завершения процесса.
    std::thread::sleep(Duration::from_millis(25));

    let mut err_bytes = stderr_buf.lock().map(|b| b.clone()).unwrap_or_default();
    if err_bytes.iter().all(|b| b.is_ascii_whitespace()) {
        err_bytes = stdout_buf.lock().map(|b| b.clone()).unwrap_or_default();
    }

    let err_buf = crate::tools::decode_console_output(&err_bytes);
    let cleaned = err_buf
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(3)
        .collect::<Vec<_>>()
        .join(" | ");

    if !cleaned.is_empty() {
        if cleaned.to_lowercase().contains("access is denied")
            || cleaned.to_lowercase().contains("windivert")
        {
            return format!(
                "Нет доступа к драйверу WinDivert (запустите от имени администратора). Детали: {cleaned}"
            );
        }
        return cleaned;
    }

    match code {
        Some(c) => format!(
            "Процесс завершился с кодом {c}. Проверьте права администратора и выбранную стратегию."
        ),
        None => "Процесс неожиданно завершился.".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn drains_large_stdout_without_deadlock() {
        let mut cmd = Command::new("cmd");
        cmd.args([
            "/C",
            "for /L %i in (1,1,1200) do @echo 012345678901234567890123456789_%i",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW);

        let mut child = cmd.spawn().expect("cmd spawn should succeed");
        let stdout_buf: PipeTailBuf = Arc::new(Mutex::new(Vec::new()));
        let reader = spawn_pipe_drain(
            child.stdout.take().expect("stdout pipe"),
            Arc::clone(&stdout_buf),
        );

        let status = child.wait().expect("cmd should finish without deadlock");
        assert!(status.success());
        reader.join().expect("reader thread should exit on EOF");

        let captured = stdout_buf.lock().unwrap();
        assert_eq!(captured.len(), PIPE_TAIL_LIMIT);
        let tail = String::from_utf8_lossy(&captured);
        assert!(
            tail.contains("_1200"),
            "Expected tail of output to contain _1200"
        );
    }

    #[cfg(windows)]
    #[test]
    fn recent_logs_captures_output_and_survives_exit() {
        let manager = Arc::new(Mutex::new(ProcessManager::default()));
        let parsed = ParsedCommand {
            executable: std::path::PathBuf::from("cmd.exe"),
            args: vec![
                "/C".to_string(),
                "echo zapret_stdout_line & echo zapret_stderr_line 1>&2".to_string(),
            ],
            working_dir: std::env::temp_dir(),
            engine: "winws2".to_string(),
        };

        let _status = start_process(&manager, None, "test.bat".to_string(), parsed);
        let logs = manager.lock().unwrap().recent_logs();
        assert!(logs.contains("[winws2 • test.bat]"), "logs: {logs}");
        assert!(logs.contains("zapret_stdout_line"), "logs: {logs}");
        assert!(logs.contains("zapret_stderr_line"), "logs: {logs}");

        manager.lock().unwrap().clear_logs();
        assert!(manager.lock().unwrap().recent_logs().is_empty());
    }

    #[test]
    fn trim_leading_utf8_continuations_keeps_valid_cyrillic_utf8() {
        let text = "Привет";
        let bytes = text.as_bytes();
        // Отрезаем первый байт 2-байтовой буквы 'П' (0xD0 0x9F), остаётся 0x9F + "ривет"
        let mut sliced = bytes[1..].to_vec();
        assert!(std::str::from_utf8(&sliced).is_err());
        trim_leading_utf8_continuations(&mut sliced);
        assert_eq!(std::str::from_utf8(&sliced).unwrap(), "ривет");
    }

    #[test]
    fn formats_uptime_ranges() {
        assert_eq!(format_uptime(Duration::from_secs(0)), "0с");
        assert_eq!(format_uptime(Duration::from_secs(42)), "42с");
        assert_eq!(format_uptime(Duration::from_secs(845)), "14м 05с");
        assert_eq!(format_uptime(Duration::from_secs(8040)), "2ч 14м");
    }
}
