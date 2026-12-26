use crate::strategy::ParsedCommand;
use serde::Serialize;
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[cfg(windows)]
use std::os::windows::io::AsRawHandle;
#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub type ProcessExitCallback = Arc<dyn Fn(ProcessStatus) + Send + Sync + 'static>;

#[derive(Debug, Clone, Serialize)]
pub struct ProcessStatus {
    pub state: String, // "stopped" | "starting" | "running" | "error"
    pub strategy: Option<String>,
    pub engine: Option<String>,
    pub pid: Option<u32>,
    pub error: Option<String>,
}

impl Default for ProcessStatus {
    fn default() -> Self {
        Self {
            state: "stopped".to_string(),
            strategy: None,
            engine: None,
            pid: None,
            error: None,
        }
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
    #[cfg(windows)]
    _job: Option<JobObject>,
}

pub struct ProcessManager {
    generation: u64,
    running: Option<RunningHandle>,
    status: ProcessStatus,
}

impl Default for ProcessManager {
    fn default() -> Self {
        Self {
            generation: 0,
            running: None,
            status: ProcessStatus::default(),
        }
    }
}

impl ProcessManager {
    pub fn status(&self) -> ProcessStatus {
        self.status.clone()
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
        };
        self.status.clone()
    }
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
            };
            let mut guard = manager.lock().unwrap();
            guard.status = status.clone();
            return status;
        }
    };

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
            let err_text = read_child_failure(&mut child, exit_status.code());
            let status = ProcessStatus {
                state: "error".to_string(),
                strategy: Some(strategy_name),
                engine: Some(parsed.engine),
                pid: None,
                error: Some(err_text),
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
    };

    {
        let mut guard = manager.lock().unwrap();
        guard.generation = guard.generation.wrapping_add(1);
        generation = guard.generation;
        guard.running = Some(RunningHandle {
            generation,
            child: Arc::clone(&child_arc),
            #[cfg(windows)]
            _job: job,
        });
        guard.status = running_status.clone();
    }

    // Background watcher detects unexpected crashes while running.
    let manager_bg = Arc::clone(manager);
    let strategy_bg = strategy_name;
    let engine_bg = parsed.engine;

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
            let reason = {
                if let Ok(mut cg) = child_arc.lock() {
                    if let Some(mut c) = cg.take() {
                        read_child_failure(&mut c, code)
                    } else {
                        "Процесс неожиданно завершился.".to_string()
                    }
                } else {
                    "Процесс неожиданно завершился.".to_string()
                }
            };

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

fn read_child_failure(child: &mut Child, code: Option<i32>) -> String {
    let mut err_bytes = Vec::new();
    if let Some(mut stderr) = child.stderr.take() {
        let _ = stderr.read_to_end(&mut err_bytes);
    }
    if err_bytes.iter().all(|b| b.is_ascii_whitespace()) {
        err_bytes.clear();
        if let Some(mut stdout) = child.stdout.take() {
            let _ = stdout.read_to_end(&mut err_bytes);
        }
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
