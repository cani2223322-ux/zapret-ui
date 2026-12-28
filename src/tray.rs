use crate::config::StrategyAutotestScore;
use crate::strategy::StrategyItem;
use std::collections::BTreeMap;
use std::sync::{mpsc, Arc};
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

pub const APP_ICON_32_PNG: &[u8] = include_bytes!("../icons/32x32.png");
pub const APP_ICON_128_PNG: &[u8] = include_bytes!("../icons/128x128.png");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayVisualState {
    Stopped,
    Starting,
    Running,
    Testing,
    Error,
}

impl TrayVisualState {
    pub fn from_status(proc_state: &str, autotest_active: bool) -> Self {
        if autotest_active {
            return Self::Testing;
        }
        match proc_state {
            "running" => Self::Running,
            "starting" => Self::Starting,
            "error" => Self::Error,
            _ => Self::Stopped,
        }
    }

    fn dot_rgb(self) -> [u8; 3] {
        match self {
            Self::Running => [0x22, 0xC5, 0x5E],  // зелёный
            Self::Stopped => [0x64, 0x74, 0x8B],  // серый
            Self::Starting => [0xF5, 0x9E, 0x0B], // янтарный
            Self::Testing => [0x38, 0xBD, 0xF8],  // голубой
            Self::Error => [0xEF, 0x44, 0x44],    // красный
        }
    }
}

#[derive(Debug, Clone)]
pub enum TrayAction {
    ShowWindow,
    ToggleWindowVisibility,
    ToggleBypass,
    RestartBypass,
    ToggleAutotest,
    SelectStrategy(String),
    ToggleTgProxy,
    OpenTgProxyLink,
    Exit,
}

enum TrayCommand {
    Refresh {
        state: TrayVisualState,
        strategies: Vec<StrategyItem>,
        selected_strategy: Option<String>,
        scores: BTreeMap<String, StrategyAutotestScore>,
        tg_proxy_running: bool,
    },
    Notify {
        title: String,
        body: String,
        is_error: bool,
    },
    Shutdown,
}

#[cfg(windows)]
struct WakeEventGuard {
    handle: usize,
}

#[cfg(windows)]
impl WakeEventGuard {
    fn new() -> Option<Self> {
        use windows_sys::Win32::System::Threading::CreateEventW;
        let h = unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
        if h.is_null() {
            None
        } else {
            Some(Self { handle: h as usize })
        }
    }

    fn signal(&self) {
        use windows_sys::Win32::Foundation::HANDLE;
        use windows_sys::Win32::System::Threading::SetEvent;
        if self.handle != 0 {
            unsafe {
                let _ = SetEvent(self.handle as HANDLE);
            }
        }
    }
}

#[cfg(windows)]
impl Drop for WakeEventGuard {
    fn drop(&mut self) {
        use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
        if self.handle != 0 {
            unsafe {
                CloseHandle(self.handle as HANDLE);
            }
            self.handle = 0;
        }
    }
}

/// Контроллер системного трея в выделенном потоке с собственным Win32 message loop.
/// Полностью `Send + Sync`: обновляется мгновенно из любого потока, даже когда окно `eframe` скрыто.
pub struct TrayController {
    tx: mpsc::Sender<TrayCommand>,
    #[cfg(windows)]
    wake_event: Arc<WakeEventGuard>,
}

impl TrayController {
    pub fn new(
        state: TrayVisualState,
        strategies: &[StrategyItem],
        selected_strategy: Option<&str>,
        scores: &BTreeMap<String, StrategyAutotestScore>,
        tg_proxy_running: bool,
        on_action: Arc<dyn Fn(TrayAction) + Send + Sync + 'static>,
    ) -> Result<Self, String> {
        #[cfg(windows)]
        let wake_event = Arc::new(
            WakeEventGuard::new()
                .ok_or_else(|| "Не удалось создать событие пробуждения системного трея.".to_string())?,
        );
        #[cfg(windows)]
        let wake_for_thread = Arc::clone(&wake_event);

        let (tx, rx) = mpsc::channel::<TrayCommand>();
        let (init_tx, init_rx) = mpsc::sync_channel::<Result<(), String>>(1);

        let init_strategies = strategies.to_vec();
        let init_selected = selected_strategy.map(str::to_string);
        let init_scores = scores.clone();

        std::thread::Builder::new()
            .name("zapret-ui-tray".to_string())
            .spawn(move || {
                let icon = match load_tray_icon(state) {
                    Ok(i) => i,
                    Err(e) => {
                        let _ = init_tx.send(Err(e));
                        return;
                    }
                };
                let menu = match build_tray_menu(
                    state,
                    &init_strategies,
                    init_selected.as_deref(),
                    &init_scores,
                    tg_proxy_running,
                ) {
                    Ok(m) => m,
                    Err(e) => {
                        let _ = init_tx.send(Err(e));
                        return;
                    }
                };

                let tray = match TrayIconBuilder::new()
                    .with_menu(Box::new(menu))
                    .with_tooltip(format_tooltip(
                        state,
                        &init_strategies,
                        init_selected.as_deref(),
                    ))
                    .with_icon(icon)
                    .with_menu_on_left_click(false)
                    .build()
                {
                    Ok(t) => t,
                    Err(e) => {
                        let _ = init_tx
                            .send(Err(format!("Не удалось создать иконку системного трея: {e}")));
                        return;
                    }
                };

                let on_tray_click = Arc::clone(&on_action);
                TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        on_tray_click(TrayAction::ToggleWindowVisibility);
                    }
                }));

                let on_menu = Arc::clone(&on_action);
                MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
                    let id = event.id.0.as_str();
                    if id == "tray_open" {
                        on_menu(TrayAction::ShowWindow);
                    } else if id == "tray_toggle" {
                        on_menu(TrayAction::ToggleBypass);
                    } else if id == "tray_restart" {
                        on_menu(TrayAction::RestartBypass);
                    } else if id == "tray_autotest" {
                        on_menu(TrayAction::ToggleAutotest);
                    } else if id == "tray_tg_toggle" {
                        on_menu(TrayAction::ToggleTgProxy);
                    } else if id == "tray_tg_open" {
                        on_menu(TrayAction::OpenTgProxyLink);
                    } else if id == "tray_quit" {
                        on_menu(TrayAction::Exit);
                    } else if let Some(file_name) = id.strip_prefix("strat::") {
                        on_menu(TrayAction::SelectStrategy(file_name.to_string()));
                    }
                })));

                let _ = init_tx.send(Ok(()));
                let mut last_state = state;
                #[cfg(windows)]
                let tray_hwnd = find_tray_icon_hwnd();

                #[cfg(windows)]
                {
                    use windows_sys::Win32::Foundation::HANDLE;
                    use windows_sys::Win32::System::Threading::INFINITE;
                    use windows_sys::Win32::UI::WindowsAndMessaging::{
                        DispatchMessageW, MsgWaitForMultipleObjects, PeekMessageW, TranslateMessage,
                        MSG, PM_REMOVE, QS_ALLINPUT, WM_QUIT,
                    };

                    let ev_handle = wake_for_thread.handle as HANDLE;
                    let mut msg: MSG = unsafe { std::mem::zeroed() };
                    let mut should_exit = false;

                    while !should_exit {
                        while let Ok(cmd) = rx.try_recv() {
                            match cmd {
                                TrayCommand::Refresh {
                                    state: next_state,
                                    strategies,
                                    selected_strategy,
                                    scores,
                                    tg_proxy_running,
                                } => {
                                    if next_state != last_state {
                                        last_state = next_state;
                                        if let Ok(icon) = load_tray_icon(next_state) {
                                            let _ = tray.set_icon(Some(icon));
                                        }
                                    }
                                    if let Ok(menu) = build_tray_menu(
                                        next_state,
                                        &strategies,
                                        selected_strategy.as_deref(),
                                        &scores,
                                        tg_proxy_running,
                                    ) {
                                        tray.set_menu(Some(Box::new(menu)));
                                    }
                                    let _ = tray.set_tooltip(Some(format_tooltip(
                                        next_state,
                                        &strategies,
                                        selected_strategy.as_deref(),
                                    )));
                                }
                                TrayCommand::Notify {
                                    title,
                                    body,
                                    is_error,
                                } => {
                                    if let Some(hwnd) = tray_hwnd {
                                        show_tray_balloon(hwnd, &title, &body, is_error);
                                    }
                                }
                                TrayCommand::Shutdown => {
                                    should_exit = true;
                                    break;
                                }
                            }
                        }
                        if should_exit {
                            break;
                        }

                        unsafe {
                            while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0
                            {
                                if msg.message == WM_QUIT {
                                    should_exit = true;
                                    break;
                                }
                                TranslateMessage(&msg);
                                DispatchMessageW(&msg);
                            }
                            if should_exit {
                                break;
                            }
                            MsgWaitForMultipleObjects(1, &ev_handle, 0, INFINITE, QS_ALLINPUT);
                        }
                    }
                }

                #[cfg(not(windows))]
                {
                    while let Ok(cmd) = rx.recv() {
                        match cmd {
                            TrayCommand::Refresh {
                                state: next_state,
                                strategies,
                                selected_strategy,
                                scores,
                                tg_proxy_running,
                            } => {
                                if next_state != last_state {
                                    last_state = next_state;
                                    if let Ok(icon) = load_tray_icon(next_state) {
                                        let _ = tray.set_icon(Some(icon));
                                    }
                                }
                                if let Ok(menu) = build_tray_menu(
                                    next_state,
                                    &strategies,
                                    selected_strategy.as_deref(),
                                    &scores,
                                    tg_proxy_running,
                                ) {
                                    tray.set_menu(Some(Box::new(menu)));
                                }
                                let _ = tray.set_tooltip(Some(format_tooltip(
                                    next_state,
                                    &strategies,
                                    selected_strategy.as_deref(),
                                )));
                            }
                            TrayCommand::Notify { .. } => {}
                            TrayCommand::Shutdown => break,
                        }
                    }
                }

                drop(tray);
            })
            .map_err(|e| format!("Не удалось запустить поток системного трея: {e}"))?;

        init_rx
            .recv()
            .map_err(|_| "Поток системного трея завершился при инициализации.".to_string())??;

        Ok(Self {
            tx,
            #[cfg(windows)]
            wake_event,
        })
    }

    pub fn refresh(
        &self,
        state: TrayVisualState,
        strategies: Vec<StrategyItem>,
        selected_strategy: Option<String>,
        scores: BTreeMap<String, StrategyAutotestScore>,
        tg_proxy_running: bool,
    ) {
        let _ = self.tx.send(TrayCommand::Refresh {
            state,
            strategies,
            selected_strategy,
            scores,
            tg_proxy_running,
        });
        #[cfg(windows)]
        self.wake_event.signal();
    }

    pub fn notify(&self, title: String, body: String, is_error: bool) {
        let _ = self.tx.send(TrayCommand::Notify {
            title,
            body,
            is_error,
        });
        #[cfg(windows)]
        self.wake_event.signal();
    }

    pub fn shutdown(&self) {
        let _ = self.tx.send(TrayCommand::Shutdown);
        #[cfg(windows)]
        self.wake_event.signal();
    }
}

fn copy_wide_truncated(src: &str, dst: &mut [u16]) {
    if dst.is_empty() {
        return;
    }
    let max_units = dst.len() - 1;
    let mut written = 0usize;
    let mut tmp = [0u16; 2];
    for ch in src.chars() {
        let units = ch.encode_utf16(&mut tmp);
        if written + units.len() > max_units {
            break;
        }
        dst[written..written + units.len()].copy_from_slice(units);
        written += units.len();
    }
    dst[written] = 0;
}

#[cfg(windows)]
fn find_tray_icon_hwnd() -> Option<windows_sys::Win32::Foundation::HWND> {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumThreadWindows, GetClassNameW};

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let mut class_buf = [0u16; 64];
        let len = GetClassNameW(hwnd, class_buf.as_mut_ptr(), class_buf.len() as i32);
        if len > 0 {
            let name = String::from_utf16_lossy(&class_buf[..len as usize]);
            if name == "tray_icon_app" {
                let out = lparam as *mut usize;
                *out = hwnd as usize;
                return 0;
            }
        }
        1
    }

    let mut found: usize = 0;
    unsafe {
        EnumThreadWindows(
            GetCurrentThreadId(),
            Some(enum_proc),
            (&mut found as *mut usize) as LPARAM,
        );
    }
    if found != 0 {
        Some(found as HWND)
    } else {
        None
    }
}

#[cfg(windows)]
fn show_tray_balloon(
    hwnd: windows_sys::Win32::Foundation::HWND,
    title: &str,
    body: &str,
    is_error: bool,
) {
    use std::mem::{size_of, zeroed};
    use windows_sys::Win32::UI::Shell::{
        Shell_NotifyIconW, NIF_INFO, NIIF_ERROR, NIIF_INFO, NIIF_RESPECT_QUIET_TIME, NIM_MODIFY,
        NOTIFYICONDATAW,
    };

    let mut nid: NOTIFYICONDATAW = unsafe { zeroed() };
    nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = 1;
    nid.uFlags = NIF_INFO;
    nid.dwInfoFlags = (if is_error { NIIF_ERROR } else { NIIF_INFO }) | NIIF_RESPECT_QUIET_TIME;
    copy_wide_truncated(title, &mut nid.szInfoTitle);
    copy_wide_truncated(body, &mut nid.szInfo);

    unsafe {
        for uid in [2u32, 1, 3, 4, 0] {
            nid.uID = uid;
            if Shell_NotifyIconW(NIM_MODIFY, &nid) != 0 {
                break;
            }
        }
    }
}

impl Drop for TrayController {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn selected_display_name<'a>(
    strategies: &'a [StrategyItem],
    selected_strategy: Option<&'a str>,
) -> Option<&'a str> {
    let sel = selected_strategy?;
    strategies
        .iter()
        .find(|s| s.file_name == sel)
        .map(|s| s.display_name.as_str())
        .or(Some(sel))
}

fn format_tooltip(
    state: TrayVisualState,
    strategies: &[StrategyItem],
    selected_strategy: Option<&str>,
) -> String {
    match state {
        TrayVisualState::Running => match selected_display_name(strategies, selected_strategy) {
            Some(s) => format!("Zapret UI — Активно ({s})"),
            None => "Zapret UI — Активно".to_string(),
        },
        TrayVisualState::Starting => "Zapret UI — Запуск...".to_string(),
        TrayVisualState::Testing => "Zapret UI — Автоподбор стратегий...".to_string(),
        TrayVisualState::Error => "Zapret UI — Ошибка".to_string(),
        TrayVisualState::Stopped => "Zapret UI — Отключено".to_string(),
    }
}

/// Рисует поверх базовой иконки 32×32 цветную точку-индикатор состояния с тёмной обводкой.
fn build_colored_tray_rgba(state: TrayVisualState) -> Result<(Vec<u8>, u32, u32), String> {
    let img = image::load_from_memory(APP_ICON_32_PNG)
        .map_err(|e| format!("Не удалось декодировать иконку трея: {e}"))?
        .into_rgba8();
    let (w, h) = img.dimensions();
    let mut raw = img.into_raw();

    if w >= 24 && h >= 24 {
        let cx = 24.0_f32;
        let cy = 24.0_f32;
        let r_outer = 6.5_f32;
        let r_inner = 4.8_f32;
        let border_rgb = [0x0B_u8, 0x0E_u8, 0x14_u8];
        let dot_rgb = state.dot_rgb();

        for y in 0..h {
            for x in 0..w {
                let dx = x as f32 + 0.5 - cx;
                let dy = y as f32 + 0.5 - cy;
                let dist = (dx * dx + dy * dy).sqrt();
                if dist > r_outer + 0.7 {
                    continue;
                }
                let idx = ((y * w + x) * 4) as usize;
                let src_a = if dist <= r_inner {
                    1.0
                } else if dist <= r_outer {
                    1.0
                } else {
                    (1.0 - (dist - r_outer) / 0.7).clamp(0.0, 1.0)
                };

                let color = if dist <= r_inner - 0.5 {
                    dot_rgb
                } else if dist <= r_inner + 0.5 {
                    let t = (dist - (r_inner - 0.5)).clamp(0.0, 1.0);
                    [
                        (dot_rgb[0] as f32 * (1.0 - t) + border_rgb[0] as f32 * t) as u8,
                        (dot_rgb[1] as f32 * (1.0 - t) + border_rgb[1] as f32 * t) as u8,
                        (dot_rgb[2] as f32 * (1.0 - t) + border_rgb[2] as f32 * t) as u8,
                    ]
                } else {
                    border_rgb
                };

                let dst_a = raw[idx + 3] as f32 / 255.0;
                let out_a = src_a + dst_a * (1.0 - src_a);
                if out_a > 0.0 {
                    for c in 0..3 {
                        let blended = (color[c] as f32 * src_a
                            + raw[idx + c] as f32 * dst_a * (1.0 - src_a))
                            / out_a;
                        raw[idx + c] = blended.round().clamp(0.0, 255.0) as u8;
                    }
                    raw[idx + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
                }
            }
        }
    }

    Ok((raw, w, h))
}

fn load_tray_icon(state: TrayVisualState) -> Result<Icon, String> {
    let (raw, w, h) = build_colored_tray_rgba(state)?;
    Icon::from_rgba(raw, w, h).map_err(|e| format!("Не удалось создать Icon трея: {e}"))
}

pub fn load_window_icon_rgba() -> Option<(Vec<u8>, u32, u32)> {
    let img = image::load_from_memory(APP_ICON_128_PNG).ok()?.into_rgba8();
    let (w, h) = img.dimensions();
    Some((img.into_raw(), w, h))
}

fn build_tray_menu(
    state: TrayVisualState,
    strategies: &[StrategyItem],
    selected_strategy: Option<&str>,
    scores: &BTreeMap<String, StrategyAutotestScore>,
    tg_proxy_running: bool,
) -> Result<Menu, String> {
    let menu = Menu::new();

    let status_text = match state {
        TrayVisualState::Running => match selected_display_name(strategies, selected_strategy) {
            Some(name) => format!("● Активно — {name}"),
            None => "● Активно".to_string(),
        },
        TrayVisualState::Starting => "Запуск...".to_string(),
        TrayVisualState::Testing => "Автоподбор...".to_string(),
        TrayVisualState::Error => "Ошибка запуска".to_string(),
        TrayVisualState::Stopped => "○ Отключено".to_string(),
    };
    let status_item = MenuItem::with_id(MenuId::new("tray_status"), status_text, false, None);
    let sep0 = PredefinedMenuItem::separator();

    let open_item = MenuItem::with_id(MenuId::new("tray_open"), "Открыть Zapret UI", true, None);
    let toggle_label = if state == TrayVisualState::Running {
        "Отключить обход"
    } else {
        "Включить обход"
    };
    let toggle_enabled = !matches!(state, TrayVisualState::Testing | TrayVisualState::Starting);
    let toggle_item =
        MenuItem::with_id(MenuId::new("tray_toggle"), toggle_label, toggle_enabled, None);

    let restart_item = MenuItem::with_id(
        MenuId::new("tray_restart"),
        "Перезапустить обход",
        state == TrayVisualState::Running,
        None,
    );

    let autotest_label = if state == TrayVisualState::Testing {
        "Остановить автоподбор"
    } else {
        "Автоподбор стратегии"
    };
    let autotest_enabled = state != TrayVisualState::Starting && !strategies.is_empty();
    let autotest_item = MenuItem::with_id(
        MenuId::new("tray_autotest"),
        autotest_label,
        autotest_enabled,
        None,
    );

    let sep1 = PredefinedMenuItem::separator();

    let submenu = Submenu::new(
        "Стратегия",
        !strategies.is_empty() && state != TrayVisualState::Testing,
    );
    for item in strategies.iter().take(25) {
        let is_selected = selected_strategy
            .map(|s| s == item.file_name)
            .unwrap_or(false);
        let ping_suffix = scores
            .get(&item.file_name)
            .filter(|sc| sc.tier >= 2)
            .map(|sc| format!(" • {} мс", sc.latency_ms))
            .unwrap_or_default();
        let label = if is_selected {
            format!("✓ {}{}", item.display_name, ping_suffix)
        } else {
            format!("{}{}", item.display_name, ping_suffix)
        };
        let entry = MenuItem::with_id(
            MenuId::new(format!("strat::{}", item.file_name)),
            label,
            true,
            None,
        );
        submenu
            .append(&entry)
            .map_err(|e| format!("Ошибка меню трея: {e}"))?;
    }

    let sep2 = PredefinedMenuItem::separator();
    let tg_toggle_label = if tg_proxy_running {
        "Отключить TG Proxy"
    } else {
        "Включить TG Proxy"
    };
    let tg_toggle_item =
        MenuItem::with_id(MenuId::new("tray_tg_toggle"), tg_toggle_label, true, None);
    let tg_open_item = MenuItem::with_id(
        MenuId::new("tray_tg_open"),
        "Открыть прокси в Telegram",
        tg_proxy_running,
        None,
    );

    let sep3 = PredefinedMenuItem::separator();
    let quit_item = MenuItem::with_id(MenuId::new("tray_quit"), "Выход", true, None);

    menu.append_items(&[
        &status_item,
        &sep0,
        &open_item,
        &toggle_item,
        &restart_item,
        &autotest_item,
        &sep1,
        &submenu,
        &sep2,
        &tg_toggle_item,
        &tg_open_item,
        &sep3,
        &quit_item,
    ])
    .map_err(|e| format!("Ошибка сборки меню трея: {e}"))?;

    Ok(menu)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_colored_tray_icons_for_all_states() {
        let states = [
            TrayVisualState::Stopped,
            TrayVisualState::Starting,
            TrayVisualState::Running,
            TrayVisualState::Testing,
            TrayVisualState::Error,
        ];
        let mut center_pixels = Vec::new();
        for st in states {
            let (raw, w, h) = build_colored_tray_rgba(st).expect("icon rgba should build");
            assert_eq!(w, 32);
            assert_eq!(h, 32);
            assert_eq!(raw.len(), 32 * 32 * 4);
            let idx = ((24 * 32 + 24) * 4) as usize;
            let px = [raw[idx], raw[idx + 1], raw[idx + 2]];
            assert_eq!(px, st.dot_rgb());
            center_pixels.push(px);
        }
        // Убедимся, что цвета для всех состояний уникальны.
        for i in 0..center_pixels.len() {
            for j in (i + 1)..center_pixels.len() {
                assert_ne!(center_pixels[i], center_pixels[j]);
            }
        }
    }

    #[test]
    fn copy_wide_truncated_handles_cyrillic_and_bounds() {
        let mut buf = [0xFFFFu16; 6];
        copy_wide_truncated("Обход работает", &mut buf);
        assert_eq!(buf[5], 0);
        assert_eq!(String::from_utf16_lossy(&buf[..5]), "Обход");

        let mut small = [0xFFFFu16; 8];
        copy_wide_truncated("Ок", &mut small);
        assert_eq!(small[2], 0);
        assert_eq!(String::from_utf16_lossy(&small[..2]), "Ок");

        // 4-байтовый символ (суррогатная пара UTF-16) не должен разрезаться пополам.
        let mut sur = [0xFFFFu16; 3];
        copy_wide_truncated("A🚀B", &mut sur);
        assert_eq!(sur[1], 0);
        assert_eq!(String::from_utf16(&sur[..1]).unwrap(), "A");
    }
}
