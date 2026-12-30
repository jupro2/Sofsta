use crate::config::{self, AppConfig, ConfigBackup, DesktopPreferences};
use serde::Serialize;
use std::io;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use tauri::{
    menu::{Menu, MenuItem, Submenu},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, State,
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND, WAIT_OBJECT_0, WAIT_TIMEOUT,
    },
    System::Threading::{CreateEventW, CreateMutexW, SetEvent, WaitForMultipleObjects},
    UI::Input::KeyboardAndMouse::{
        RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN,
    },
    UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
    UI::WindowsAndMessaging::{WM_HOTKEY, WM_NCDESTROY},
};

const TRAY_ID: &str = "sofsta";
const INSTANCE_NAME: &str = "Sofsta.Desktop.6b923689-c44a-487b-97ee-c6ffb8825d93";
const SUBCLASS_ID: usize = 1;

struct Handle(HANDLE);

// Kernel events and mutex handles may be used and closed from any thread.
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}

impl Handle {
    fn new(raw: HANDLE) -> io::Result<Self> {
        if raw.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(raw))
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

pub struct Instance {
    _marker: Handle,
    wake: Handle,
    login: Handle,
}

impl Instance {
    pub fn acquire(login: bool) -> io::Result<Option<Arc<Self>>> {
        Self::acquire_named(INSTANCE_NAME, login)
    }

    fn acquire_named(namespace: &str, login: bool) -> io::Result<Option<Arc<Self>>> {
        let wake = named_event(namespace, "Open")?;
        let login_event = named_event(namespace, "Login")?;
        let name = object_name(namespace, "Instance");
        let raw = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
        let already_running = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        let marker = Handle::new(raw)?;
        if already_running {
            let target = if login { login_event.0 } else { wake.0 };
            if unsafe { SetEvent(target) } == 0 {
                return Err(io::Error::last_os_error());
            }
            return Ok(None);
        }
        Ok(Some(Arc::new(Self {
            _marker: marker,
            wake,
            login: login_event,
        })))
    }
}

fn object_name(namespace: &str, suffix: &str) -> Vec<u16> {
    format!("Local\\{namespace}.{suffix}")
        .encode_utf16()
        .chain([0])
        .collect()
}

fn named_event(namespace: &str, suffix: &str) -> io::Result<Handle> {
    let name = object_name(namespace, suffix);
    Handle::new(unsafe { CreateEventW(std::ptr::null(), 0, 0, name.as_ptr()) })
}

#[derive(Clone, Serialize)]
#[serde(tag = "kind", content = "mode_id", rename_all = "snake_case")]
pub enum Action {
    ShowPanel,
    ToggleBadge,
    Supplement,
    Mode(String),
}

pub struct DesktopState {
    _instance: Arc<Instance>,
    actions: Mutex<Vec<Action>>,
    shortcut: Mutex<Option<(i32, Shortcut)>>,
    shortcut_error: Mutex<Option<String>>,
    login_started: AtomicBool,
    login_busy: AtomicBool,
    watch_fullscreen: AtomicBool,
    stay_open: AtomicBool,
    initial_badge: bool,
}

impl DesktopState {
    fn enqueue(&self, app: &AppHandle, action: Action) {
        self.stay_open.store(true, Ordering::Release);
        self.actions.lock().unwrap().push(action);
        let _ = app.emit("desktop-actions-available", ());
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Shortcut {
    modifiers: u32,
    key: u32,
}

fn parse_shortcut(text: &str) -> Result<Option<Shortcut>, String> {
    let text = text.trim().to_ascii_uppercase();
    if text.is_empty() {
        return Ok(None);
    }
    let (modifiers, key) = text
        .rsplit_once('+')
        .ok_or("快捷键需要修饰键，例如 Ctrl+Alt+S")?;
    let mut flags = MOD_NOREPEAT;
    for modifier in modifiers.split('+').map(str::trim) {
        let flag = match modifier {
            "CTRL" => MOD_CONTROL,
            "ALT" => MOD_ALT,
            "SHIFT" => MOD_SHIFT,
            "WIN" => MOD_WIN,
            _ => return Err("修饰键可用 Ctrl、Alt、Shift 和 Win".into()),
        };
        if flags & flag != 0 {
            return Err("快捷键含重复修饰键".into());
        }
        flags |= flag;
    }
    let key = key.trim();
    let vk = match key.as_bytes() {
        [key @ (b'A'..=b'Z' | b'0'..=b'9')] => u32::from(*key),
        _ => key
            .strip_prefix('F')
            .and_then(|key| key.parse::<u32>().ok())
            .filter(|key| (1..=24).contains(key) && *key != 12)
            .map(|key| 0x70 + key - 1)
            .ok_or("主键可用字母、数字及 F1–F24（F12 由 Windows 保留）")?,
    };
    Ok(Some(Shortcut {
        modifiers: flags,
        key: vk,
    }))
}

unsafe extern "system" fn window_subclass(
    hwnd: HWND,
    message: u32,
    wparam: usize,
    lparam: isize,
    id: usize,
    wake: usize,
) -> isize {
    if message == WM_HOTKEY && matches!(wparam, 1 | 2) {
        SetEvent(wake as HANDLE);
        return 0;
    }
    if message == WM_NCDESTROY {
        RemoveWindowSubclass(hwnd, Some(window_subclass), id);
    }
    DefSubclassProc(hwnd, message, wparam, lparam)
}

fn hwnd(app: &AppHandle) -> Result<HWND, String> {
    app.get_webview_window("main")
        .ok_or("找不到 Sofsta 窗口")?
        .hwnd()
        .map(|hwnd| hwnd.0)
        .map_err(|e| e.to_string())
}

// Register the candidate before removing the active shortcut. A conflict or save
// failure leaves the old registration available.
fn apply_shortcut(
    app: &AppHandle,
    value: &str,
    commit: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let requested = parse_shortcut(value)?;
    let state = app.state::<DesktopState>();
    let mut current = state.shortcut.lock().unwrap();
    if requested == current.map(|(_, shortcut)| shortcut) {
        commit()?;
    } else {
        let hwnd = hwnd(app)?;
        let next = requested
            .map(|shortcut| {
                let id = if current.is_some_and(|(id, _)| id == 1) {
                    2
                } else {
                    1
                };
                if unsafe { RegisterHotKey(hwnd, id, shortcut.modifiers, shortcut.key) } == 0 {
                    return Err(format!(
                        "无法注册快捷键 {value}，按键可能已被占用或保留（{}）",
                        io::Error::last_os_error()
                    ));
                }
                Ok((id, shortcut))
            })
            .transpose()?;
        if let Err(error) = commit() {
            if let Some((id, _)) = next {
                unsafe { UnregisterHotKey(hwnd, id) };
            }
            return Err(error);
        }
        if let Some((id, _)) = *current {
            unsafe { UnregisterHotKey(hwnd, id) };
        }
        *current = next;
    }
    *state.shortcut_error.lock().unwrap() = None;
    Ok(())
}

pub fn setup(
    app: &AppHandle,
    instance: Arc<Instance>,
    login: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let config = AppConfig::load();
    app.manage(DesktopState {
        _instance: instance.clone(),
        actions: Mutex::default(),
        shortcut: Mutex::default(),
        shortcut_error: Mutex::default(),
        stay_open: AtomicBool::new(!login || config.desktop.stay_resident),
        login_started: AtomicBool::new(false),
        login_busy: AtomicBool::new(login && config.auto_start_enabled),
        watch_fullscreen: AtomicBool::new(false),
        initial_badge: !login || config.desktop.show_badge_on_login,
    });
    let main = hwnd(app)?;
    if unsafe {
        SetWindowSubclass(
            main,
            Some(window_subclass),
            SUBCLASS_ID,
            instance.wake.0 as usize,
        )
    } == 0
    {
        return Err("无法初始化 Windows 快捷键监听".into());
    }
    if let Err(error) = apply_shortcut(app, &config.desktop.shortcut, || Ok(())) {
        *app.state::<DesktopState>().shortcut_error.lock().unwrap() = Some(error);
    }
    let mut tray = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip("Sofsta")
        .menu(&tray_menu(app, &config, false, false, false)?)
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                let app = tray.app_handle();
                app.state::<DesktopState>().enqueue(app, Action::ShowPanel);
            }
        })
        .on_menu_event(|app, event| {
            let action = match event.id().as_ref() {
                "show-panel" => Action::ShowPanel,
                "badge" => Action::ToggleBadge,
                "supplement" => Action::Supplement,
                "quit" => {
                    if !app
                        .state::<DesktopState>()
                        .login_busy
                        .load(Ordering::Acquire)
                    {
                        app.exit(0);
                    }
                    return;
                }
                id => {
                    let Some(mode) = id.strip_prefix("mode:") else {
                        return;
                    };
                    Action::Mode(mode.into())
                }
            };
            app.state::<DesktopState>().enqueue(app, action);
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;

    let app = app.clone();
    let panel = main as usize;
    std::thread::spawn(move || {
        if login {
            start_login(&app);
        }
        let handles = [instance.wake.0, instance.login.0];
        let mut was_fullscreen = false;
        loop {
            match unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, 650) } {
                WAIT_OBJECT_0 => app.state::<DesktopState>().enqueue(&app, Action::ShowPanel),
                result if result == WAIT_OBJECT_0 + 1 => start_login(&app),
                WAIT_TIMEOUT => {
                    let watching = app
                        .state::<DesktopState>()
                        .watch_fullscreen
                        .load(Ordering::Acquire);
                    let fullscreen = watching && crate::desktop_native::fullscreen(panel as HWND);
                    if fullscreen != was_fullscreen {
                        was_fullscreen = fullscreen;
                        let _ = app.emit("desktop-fullscreen-changed", ());
                    }
                }
                _ => break,
            }
        }
    });
    Ok(())
}

fn start_login(app: &AppHandle) {
    let state = app.state::<DesktopState>();
    if state.login_started.swap(true, Ordering::AcqRel) {
        return;
    }
    state.login_busy.store(true, Ordering::Release);
    let _ = app.emit("desktop-login-busy", true);
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let config = AppConfig::load();
        let launched = crate::launcher::launch_login_modes(&config);
        let state = app.state::<DesktopState>();
        state.login_busy.store(false, Ordering::Release);
        let _ = app.emit("desktop-login-busy", false);
        if launched && !state.stay_open.load(Ordering::Acquire) {
            std::thread::sleep(std::time::Duration::from_secs(
                u64::from(config.exit_delay_minutes) * 60,
            ));
        }
        if !state.stay_open.load(Ordering::Acquire) {
            app.exit(0);
        }
    });
}

fn tray_menu(
    app: &AppHandle,
    config: &AppConfig,
    badge: bool,
    busy: bool,
    can_supplement: bool,
) -> tauri::Result<Menu<tauri::Wry>> {
    let menu = Menu::new(app)?;
    let mode_menu = Submenu::new(app, "切换模式", !busy && !config.modes.is_empty())?;
    for mode in &config.modes {
        let name = mode.name.replace('&', "&&");
        mode_menu.append(&MenuItem::with_id(
            app,
            format!("mode:{}", mode.id),
            name,
            true,
            None::<&str>,
        )?)?;
    }
    for (id, title, enabled) in [
        ("show-panel", "打开面板", true),
        (
            "badge",
            if badge {
                "隐藏角标"
            } else {
                "显示角标"
            },
            true,
        ),
        ("supplement", "补充启动当前模式", !busy && can_supplement),
    ] {
        menu.append(&MenuItem::with_id(app, id, title, enabled, None::<&str>)?)?;
    }
    menu.append(&mode_menu)?;
    menu.append(&MenuItem::with_id(
        app,
        "quit",
        "退出 Sofsta",
        !busy,
        None::<&str>,
    )?)?;
    Ok(menu)
}

#[derive(Serialize)]
pub struct DesktopSession {
    show_badge: bool,
    shortcut_error: Option<String>,
    login_busy: bool,
}

#[tauri::command]
pub fn desktop_session(state: State<'_, DesktopState>) -> DesktopSession {
    DesktopSession {
        show_badge: state.initial_badge,
        shortcut_error: state.shortcut_error.lock().unwrap().clone(),
        login_busy: state.login_busy.load(Ordering::Acquire),
    }
}

#[tauri::command]
pub fn desktop_actions(state: State<'_, DesktopState>) -> Vec<Action> {
    std::mem::take(&mut *state.actions.lock().unwrap())
}

#[tauri::command]
pub fn refresh_tray(
    app: AppHandle,
    badge: bool,
    busy: bool,
    can_supplement: bool,
) -> Result<(), String> {
    let tray = app.tray_by_id(TRAY_ID).ok_or("找不到 Sofsta 托盘")?;
    let menu = tray_menu(&app, &AppConfig::load(), badge, busy, can_supplement)
        .map_err(|e| e.to_string())?;
    tray.set_menu(Some(menu)).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn keep_desktop_open(state: State<'_, DesktopState>) {
    state.stay_open.store(true, Ordering::Release);
}

#[tauri::command]
pub fn watch_desktop_fullscreen(state: State<'_, DesktopState>, enabled: bool) {
    state.watch_fullscreen.store(enabled, Ordering::Release);
}

#[tauri::command]
pub fn exit_desktop(app: AppHandle) {
    app.exit(0);
}

#[tauri::command]
pub fn set_desktop_preferences(
    app: AppHandle,
    preferences: DesktopPreferences,
) -> Result<(), String> {
    preferences.validate()?;
    let previous = AppConfig::load();
    let mut new = previous.clone();
    new.desktop = preferences;
    apply_shortcut(&app, &new.desktop.shortcut, || {
        crate::autostart::save_startup_config(&previous, &new, false)
    })?;
    if new.desktop.stay_resident {
        app.state::<DesktopState>()
            .stay_open
            .store(true, Ordering::Release);
    }
    Ok(())
}

#[tauri::command]
pub fn list_config_backups() -> Result<Vec<ConfigBackup>, String> {
    config::list_backups()
}

#[tauri::command]
pub fn restore_config_backup(app: AppHandle, id: String) -> Result<AppConfig, String> {
    let previous = AppConfig::load();
    let new = config::read_backup(&id)?;
    apply_shortcut(&app, &new.desktop.shortcut, || {
        crate::autostart::save_startup_config(&previous, &new, true)
    })?;
    Ok(new)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Threading::WaitForSingleObject;

    #[test]
    fn second_instance_routes_login_and_manual_open_to_separate_events() {
        let namespace = format!("Sofsta.Test.{}", uuid::Uuid::new_v4());
        let first = Instance::acquire_named(&namespace, false).unwrap().unwrap();
        assert!(Instance::acquire_named(&namespace, false)
            .unwrap()
            .is_none());
        assert_eq!(
            unsafe { WaitForSingleObject(first.wake.0, 0) },
            WAIT_OBJECT_0
        );
        assert_eq!(
            unsafe { WaitForSingleObject(first.login.0, 0) },
            WAIT_TIMEOUT
        );
        assert!(Instance::acquire_named(&namespace, true).unwrap().is_none());
        assert_eq!(
            unsafe { WaitForSingleObject(first.login.0, 0) },
            WAIT_OBJECT_0
        );
        assert_eq!(
            unsafe { WaitForSingleObject(first.wake.0, 0) },
            WAIT_TIMEOUT
        );
        drop(first);
        assert!(Instance::acquire_named(&namespace, false)
            .unwrap()
            .is_some());
    }

    #[test]
    fn shortcut_parsing_rejects_ambiguous_or_reserved_keys() {
        let key = parse_shortcut(" Ctrl + Alt + s ").unwrap().unwrap();
        assert_eq!(key.modifiers, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT);
        assert_eq!(key.key, u32::from(b'S'));
        assert!(parse_shortcut("  ").unwrap().is_none());
        for invalid in ["A", "Ctrl+Ctrl+7", "Alt+F12", "Ctrl+Shift+F25", "Ctrl++"] {
            assert!(parse_shortcut(invalid).is_err(), "{invalid}");
        }
    }
}
