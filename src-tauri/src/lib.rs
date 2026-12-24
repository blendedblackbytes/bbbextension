use enigo::{Direction, Enigo, Key, Keyboard, Settings};
use rdev::{listen, Button, Event, EventType, Key as RdevKey};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use tauri::{
    image::Image,
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, WindowEvent,
};

pub const MAX_ITEMS: usize = 12;

fn default_result_index() -> u32 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginItem {
    pub label: String,
    pub search_query: String,
    #[serde(default = "default_result_index")]
    pub result_index: u32,
    pub color: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub trigger: String, // "middle_click" | "alt_right_click"
    pub esc_closes_plugin: bool,
    pub search_delay_ms: u64,
    pub items: Vec<PluginItem>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            trigger: "middle_click".to_string(),
            esc_closes_plugin: true,
            search_delay_ms: 350,
            items: Vec::new(), // Starts empty; user registers plugins easily via Manager
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ScannedPlugin {
    pub name: String,
    pub format: String,
}

struct SharedState {
    config: AppConfig,
    mouse_x: f64,
    mouse_y: f64,
    alt_pressed: bool,
    middle_down_pos: Option<(f64, f64)>,
    middle_down_time: Option<Instant>,
    right_down_pos: Option<(f64, f64)>,
    right_down_time: Option<Instant>,
}

fn config_dir_path() -> PathBuf {
    let mut dir = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
    dir.push("bbb-extension");
    let _ = fs::create_dir_all(&dir);
    dir
}

fn config_path() -> PathBuf {
    let mut dir = config_dir_path();
    dir.push("config.json");
    dir
}

fn save_config_to_disk(cfg: &AppConfig) -> Result<(), String> {
    let path = config_path();
    let json = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    fs::write(&path, json).map_err(|e| e.to_string())
}

fn load_or_create_config() -> AppConfig {
    let path = config_path();
    if let Ok(content) = fs::read_to_string(&path) {
        if let Ok(mut cfg) = serde_json::from_str::<AppConfig>(&content) {
            cfg.items.truncate(MAX_ITEMS);
            for item in &mut cfg.items {
                if item.result_index == 0 {
                    item.result_index = 1;
                }
            }
            return cfg;
        }
    }
    let default_cfg = AppConfig::default();
    let _ = save_config_to_disk(&default_cfg);
    default_cfg
}

#[cfg(windows)]
fn is_ableton_active() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetForegroundWindow, GetWindowTextW,
    };
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return false;
        }
        let mut class_buf = [0u16; 256];
        let clen = GetClassNameW(hwnd, class_buf.as_mut_ptr(), class_buf.len() as i32);
        let class_name = String::from_utf16_lossy(&class_buf[..clen as usize]);

        let mut title_buf = [0u16; 256];
        let tlen = GetWindowTextW(hwnd, title_buf.as_mut_ptr(), title_buf.len() as i32);
        let title = String::from_utf16_lossy(&title_buf[..tlen as usize]);

        class_name.contains("Ableton")
            || class_name.contains("Vst")
            || title.contains("Ableton Live")
    }
}

#[cfg(windows)]
fn focus_ableton_main_window() {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextW, IsWindowVisible, SetForegroundWindow,
    };

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        if IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        let mut buf = [0u16; 256];
        let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if len > 0 {
            let title = String::from_utf16_lossy(&buf[..len as usize]);
            if title.contains("Ableton Live") {
                let target = lparam as *mut HWND;
                *target = hwnd;
                return 0;
            }
        }
        1
    }

    unsafe {
        let mut found: HWND = std::ptr::null_mut();
        EnumWindows(Some(enum_cb), (&mut found as *mut HWND) as LPARAM);
        if !found.is_null() {
            SetForegroundWindow(found);
        }
    }
}

#[cfg(windows)]
fn close_ableton_plugin_window_if_focused() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetForegroundWindow, GetWindowTextW, PostMessageW, WM_CLOSE,
    };
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return false;
        }
        let mut class_buf = [0u16; 256];
        let clen = GetClassNameW(hwnd, class_buf.as_mut_ptr(), class_buf.len() as i32);
        let class_name = String::from_utf16_lossy(&class_buf[..clen as usize]);

        let mut title_buf = [0u16; 256];
        let tlen = GetWindowTextW(hwnd, title_buf.as_mut_ptr(), title_buf.len() as i32);
        let title = String::from_utf16_lossy(&title_buf[..tlen as usize]);

        let is_plugin = class_name.contains("Vst")
            || (class_name.contains("Ableton") && !title.contains("Ableton Live"));

        if is_plugin {
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
            return true;
        }
        false
    }
}

#[cfg(target_os = "macos")]
fn is_ableton_active() -> bool {
    use std::process::Command;
    if let Ok(out) = Command::new("osascript")
        .args([
            "-e",
            "tell application \"System Events\" to get name of first application process whose frontmost is true",
        ])
        .output()
    {
        let name = String::from_utf8_lossy(&out.stdout);
        return name.trim().contains("Live");
    }
    false
}

#[cfg(target_os = "macos")]
fn focus_ableton_main_window() {
    use std::process::Command;
    let script = r#"
    tell application "System Events"
        repeat with p in (every application process whose name contains "Live")
            set frontmost of p to true
            exit repeat
        end repeat
    end tell
    "#;
    let _ = Command::new("osascript").args(["-e", script]).output();
}

#[cfg(target_os = "macos")]
fn close_ableton_plugin_window_if_focused() -> bool {
    use std::process::Command;
    let script = r#"
    tell application "System Events"
        set frontApp to name of first application process whose frontmost is true
        if frontApp contains "Live" then
            tell process frontApp
                if (count of windows) > 1 then
                    set winTitle to name of front window
                    if winTitle does not contain "Ableton Live" then
                        keystroke "w" using command down
                        return "closed"
                    end if
                end if
            end tell
        end if
    end tell
    "#;
    if let Ok(out) = Command::new("osascript").args(["-e", script]).output() {
        return String::from_utf8_lossy(&out.stdout).contains("closed");
    }
    false
}

#[cfg(not(any(windows, target_os = "macos")))]
fn is_ableton_active() -> bool {
    true
}
#[cfg(not(any(windows, target_os = "macos")))]
fn focus_ableton_main_window() {}
#[cfg(not(any(windows, target_os = "macos")))]
fn close_ableton_plugin_window_if_focused() -> bool {
    false
}

fn open_settings_window(app: &AppHandle) {
    if let Some(rad) = app.get_webview_window("radial") {
        let _ = rad.hide();
    }
    if let Some(win) = app.get_webview_window("settings") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    }
}

fn show_radial_at_cursor(app: &AppHandle, x: f64, y: f64) {
    if let Some(win) = app.get_webview_window("radial") {
        #[cfg(target_os = "macos")]
        {
            let half = 220.0;
            let pos = tauri::LogicalPosition::new(x - half, y - half);
            let _ = win.set_position(pos);
        }
        #[cfg(not(target_os = "macos"))]
        {
            let scale = win.scale_factor().unwrap_or(1.0);
            let half = 220.0 * scale;
            let pos = tauri::PhysicalPosition::new((x - half) as i32, (y - half) as i32);
            let _ = win.set_position(pos);
        }
        let _ = win.show();
        let _ = win.set_focus();
        let _ = app.emit("radial-opened", ());
    }
}

fn collect_plugins_in_dir(
    dir: &Path,
    ext: &str,
    format_label: &str,
    depth: usize,
    seen: &mut HashSet<String>,
    out: &mut Vec<ScannedPlugin>,
) {
    if depth == 0 || !dir.exists() {
        return;
    }
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            let file_name = entry.file_name().to_string_lossy().to_string();
            let lower = file_name.to_lowercase();
            if lower.ends_with(ext) {
                let clean = file_name[..file_name.len() - ext.len()].trim().to_string();
                let key = clean.to_lowercase();
                if !clean.is_empty() && seen.insert(key) {
                    out.push(ScannedPlugin {
                        name: clean,
                        format: format_label.to_string(),
                    });
                }
            } else if path.is_dir() {
                collect_plugins_in_dir(&path, ext, format_label, depth - 1, seen, out);
            }
        }
    }
}

#[tauri::command]
fn scan_installed_plugins() -> Vec<ScannedPlugin> {
    let mut seen = HashSet::new();
    let mut results = Vec::new();

    #[cfg(windows)]
    {
        let vst3_dirs = [
            PathBuf::from(r"C:\Program Files\Common Files\VST3"),
            PathBuf::from(r"C:\Program Files (x86)\Common Files\VST3"),
        ];
        for d in &vst3_dirs {
            collect_plugins_in_dir(d, ".vst3", "VST3", 3, &mut seen, &mut results);
        }
        let vst2_dirs = [
            PathBuf::from(r"C:\Program Files\VSTPlugins"),
            PathBuf::from(r"C:\Program Files\Steinberg\VSTPlugins"),
            PathBuf::from(r"C:\Program Files\Common Files\VST2"),
        ];
        for d in &vst2_dirs {
            collect_plugins_in_dir(d, ".dll", "VST2", 2, &mut seen, &mut results);
        }
    }

    #[cfg(target_os = "macos")]
    {
        let mut vst3_dirs = vec![PathBuf::from("/Library/Audio/Plug-Ins/VST3")];
        let mut au_dirs = vec![PathBuf::from("/Library/Audio/Plug-Ins/Components")];
        if let Some(home) = dirs::home_dir() {
            vst3_dirs.push(home.join("Library/Audio/Plug-Ins/VST3"));
            au_dirs.push(home.join("Library/Audio/Plug-Ins/Components"));
        }
        for d in &vst3_dirs {
            collect_plugins_in_dir(d, ".vst3", "VST3", 3, &mut seen, &mut results);
        }
        for d in &au_dirs {
            collect_plugins_in_dir(d, ".component", "AU", 2, &mut seen, &mut results);
        }
    }

    results.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    results
}

#[tauri::command]
fn get_config(state: tauri::State<'_, Arc<Mutex<SharedState>>>) -> AppConfig {
    state.lock().unwrap().config.clone()
}

#[tauri::command]
fn save_config(
    app: AppHandle,
    state: tauri::State<'_, Arc<Mutex<SharedState>>>,
    mut new_config: AppConfig,
) -> Result<AppConfig, String> {
    if new_config.items.len() > MAX_ITEMS {
        return Err(format!("최대 {}개까지만 등록할 수 있습니다.", MAX_ITEMS));
    }
    for item in &mut new_config.items {
        if item.result_index == 0 {
            item.result_index = 1;
        }
    }
    new_config.search_delay_ms = new_config.search_delay_ms.clamp(120, 1000);
    save_config_to_disk(&new_config)?;
    {
        let mut st = state.lock().unwrap();
        st.config = new_config.clone();
    }
    let _ = app.emit("config-updated", new_config.clone());
    Ok(new_config)
}

#[tauri::command]
fn hide_menu(app: AppHandle) {
    if let Some(win) = app.get_webview_window("radial") {
        let _ = win.hide();
    }
}

#[tauri::command]
fn open_settings(app: AppHandle) {
    open_settings_window(&app);
}

#[tauri::command]
fn open_config_dir() {
    let dir = config_dir_path();
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("explorer").arg(&dir).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(&dir).spawn();
    }
}

#[tauri::command]
fn load_plugin(
    app: AppHandle,
    state: tauri::State<'_, Arc<Mutex<SharedState>>>,
    query: String,
    result_index: Option<u32>,
) {
    let delay = state.lock().unwrap().config.search_delay_ms;
    let idx = result_index.unwrap_or(1).clamp(1, 15);

    if let Some(win) = app.get_webview_window("radial") {
        let _ = win.hide();
    }

    thread::spawn(move || {
        // Explicitly restore focus to Ableton Live main window (not a floating plugin window)
        focus_ableton_main_window();
        thread::sleep(Duration::from_millis(90));

        // Use clipboard paste to avoid Korean IME / typing glitches
        let mut clipboard_handle = arboard::Clipboard::new().ok();
        let prev_clipboard = clipboard_handle.as_mut().and_then(|cb| cb.get_text().ok());
        let pasted_via_clipboard = if let Some(cb) = clipboard_handle.as_mut() {
            cb.set_text(query.clone()).is_ok()
        } else {
            false
        };

        if let Ok(mut enigo) = Enigo::new(&Settings::default()) {
            #[cfg(target_os = "macos")]
            let modifier = Key::Meta;
            #[cfg(not(target_os = "macos"))]
            let modifier = Key::Control;

            // Open Ableton Browser Search (Ctrl+F / Cmd+F)
            let _ = enigo.key(modifier, Direction::Press);
            let _ = enigo.key(Key::Unicode('f'), Direction::Click);
            let _ = enigo.key(modifier, Direction::Release);

            thread::sleep(Duration::from_millis(120));

            // Clear existing search & paste query
            let _ = enigo.key(modifier, Direction::Press);
            let _ = enigo.key(Key::Unicode('a'), Direction::Click);
            let _ = enigo.key(modifier, Direction::Release);
            thread::sleep(Duration::from_millis(25));

            if pasted_via_clipboard {
                let _ = enigo.key(modifier, Direction::Press);
                let _ = enigo.key(Key::Unicode('v'), Direction::Click);
                let _ = enigo.key(modifier, Direction::Release);
            } else {
                let _ = enigo.text(&query);
            }

            // Wait for Ableton browser search results to populate
            thread::sleep(Duration::from_millis(delay));

            // Select the N-th search result (1 = first result, 2 = second result, etc.)
            for _ in 0..idx {
                let _ = enigo.key(Key::DownArrow, Direction::Click);
                thread::sleep(Duration::from_millis(55));
            }

            thread::sleep(Duration::from_millis(45));
            let _ = enigo.key(Key::Return, Direction::Click);
        }

        // Restore previous clipboard content
        if let (Some(mut cb), Some(prev)) = (clipboard_handle, prev_clipboard) {
            thread::sleep(Duration::from_millis(150));
            let _ = cb.set_text(prev);
        }
    });
}

pub fn run() {
    let initial_config = load_or_create_config();
    let open_manager_on_start = initial_config.items.is_empty();

    let shared = Arc::new(Mutex::new(SharedState {
        config: initial_config,
        mouse_x: 500.0,
        mouse_y: 500.0,
        alt_pressed: false,
        middle_down_pos: None,
        middle_down_time: None,
        right_down_pos: None,
        right_down_time: None,
    }));

    let shared_for_listener = Arc::clone(&shared);

    tauri::Builder::default()
        .manage(shared)
        .invoke_handler(tauri::generate_handler![
            get_config,
            save_config,
            hide_menu,
            open_settings,
            open_config_dir,
            load_plugin,
            scan_installed_plugins
        ])
        .on_window_event(|window, event| {
            // Keep app running in system tray when Settings window is closed
            if window.label() == "settings" {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .setup(move |app| {
            // System Tray with explicit BBB icon
            let manage_i =
                MenuItem::with_id(app, "manage", "플러그인 관리 / 설정", true, None::<&str>)?;
            let folder_i =
                MenuItem::with_id(app, "folder", "설정 폴더 열기", true, None::<&str>)?;
            let reload_i =
                MenuItem::with_id(app, "reload", "config.json 다시 불러오기", true, None::<&str>)?;
            let sep = PredefinedMenuItem::separator(app)?;
            let quit_i = MenuItem::with_id(app, "quit", "종료", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&manage_i, &folder_i, &reload_i, &sep, &quit_i])?;

            let tray_icon = Image::from_bytes(include_bytes!("../icons/tray.png"))
                .expect("failed to load BBB tray icon");

            let _tray = TrayIconBuilder::with_id("bbb-tray")
                .icon(tray_icon)
                .menu(&menu)
                .tooltip("BBB Extension")
                .show_menu_on_left_click(false)
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        open_settings_window(tray.app_handle());
                    }
                })
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "manage" => open_settings_window(app),
                    "folder" => open_config_dir(),
                    "quit" => app.exit(0),
                    "reload" => {
                        let new_cfg = load_or_create_config();
                        if let Some(state) = app.try_state::<Arc<Mutex<SharedState>>>() {
                            state.lock().unwrap().config = new_cfg.clone();
                        }
                        let _ = app.emit("config-updated", new_cfg);
                    }
                    _ => {}
                })
                .build(app)?;

            // On first launch (0 plugins registered), open Manager window automatically
            if open_manager_on_start {
                open_settings_window(app.handle());
            }

            // Global Input Listener Thread
            let app_handle = app.handle().clone();
            thread::spawn(move || {
                let _ = listen(move |event: Event| {
                    let mut st = shared_for_listener.lock().unwrap();
                    match event.event_type {
                        EventType::MouseMove { x, y } => {
                            st.mouse_x = x;
                            st.mouse_y = y;
                        }
                        EventType::KeyPress(RdevKey::Alt) | EventType::KeyPress(RdevKey::AltGr) => {
                            st.alt_pressed = true;
                        }
                        EventType::KeyRelease(RdevKey::Alt)
                        | EventType::KeyRelease(RdevKey::AltGr) => {
                            st.alt_pressed = false;
                        }
                        EventType::KeyPress(RdevKey::Escape) => {
                            if st.config.esc_closes_plugin {
                                if let Some(win) = app_handle.get_webview_window("radial") {
                                    if win.is_visible().unwrap_or(false) {
                                        let _ = win.hide();
                                        return;
                                    }
                                }
                                drop(st);
                                let _ = close_ableton_plugin_window_if_focused();
                            }
                        }
                        // Record middle press without opening immediately so Ableton receives MButtonUp cleanly
                        // and middle-drag panning still works!
                        EventType::ButtonPress(Button::Middle) => {
                            st.middle_down_pos = Some((st.mouse_x, st.mouse_y));
                            st.middle_down_time = Some(Instant::now());
                        }
                        EventType::ButtonRelease(Button::Middle) => {
                            let down_pos = st.middle_down_pos.take();
                            let down_time = st.middle_down_time.take();
                            if st.config.trigger == "middle_click" {
                                if let (Some((dx, dy)), Some(t)) = (down_pos, down_time) {
                                    let (x, y) = (st.mouse_x, st.mouse_y);
                                    let dist = ((x - dx).powi(2) + (y - dy).powi(2)).sqrt();
                                    let elapsed_ms = t.elapsed().as_millis();
                                    // Short tap (< 350ms, <= 10px movement) opens/toggles radial menu
                                    if dist <= 10.0 && elapsed_ms <= 350 {
                                        drop(st);
                                        if let Some(win) = app_handle.get_webview_window("radial") {
                                            if win.is_visible().unwrap_or(false) {
                                                let _ = win.hide();
                                                return;
                                            }
                                        }
                                        if is_ableton_active() {
                                            let handle = app_handle.clone();
                                            thread::spawn(move || {
                                                // Let Ableton finish processing WM_MBUTTONUP so pan mode ends cleanly
                                                thread::sleep(Duration::from_millis(30));
                                                show_radial_at_cursor(&handle, x, y);
                                            });
                                        }
                                    }
                                }
                            }
                        }
                        EventType::ButtonPress(Button::Right) => {
                            if st.alt_pressed {
                                st.right_down_pos = Some((st.mouse_x, st.mouse_y));
                                st.right_down_time = Some(Instant::now());
                            }
                        }
                        EventType::ButtonRelease(Button::Right) => {
                            let down_pos = st.right_down_pos.take();
                            let down_time = st.right_down_time.take();
                            if st.config.trigger == "alt_right_click" && st.alt_pressed {
                                if let (Some((dx, dy)), Some(t)) = (down_pos, down_time) {
                                    let (x, y) = (st.mouse_x, st.mouse_y);
                                    let dist = ((x - dx).powi(2) + (y - dy).powi(2)).sqrt();
                                    if dist <= 10.0 && t.elapsed().as_millis() <= 400 {
                                        drop(st);
                                        if is_ableton_active() {
                                            let handle = app_handle.clone();
                                            thread::spawn(move || {
                                                thread::sleep(Duration::from_millis(30));
                                                show_radial_at_cursor(&handle, x, y);
                                            });
                                        }
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                });
            });

            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running BBB Extension");
}
