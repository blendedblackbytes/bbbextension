use enigo::{Direction, Enigo, Key, Keyboard, Settings};
use rdev::{listen, Button, Event, EventType, Key as RdevKey};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use tauri::{
    menu::{Menu, MenuItem},
    tray::TrayIconBuilder,
    AppHandle, Emitter, Manager, PhysicalPosition,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginItem {
    pub label: String,
    pub search_query: String,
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
            search_delay_ms: 180,
            items: vec![
                PluginItem { label: "Pro-Q 4".into(), search_query: "Pro-Q 4".into(), color: Some("#4ade80".into()) },
                PluginItem { label: "1176".into(), search_query: "UADx 1176".into(), color: Some("#60a5fa".into()) },
                PluginItem { label: "Serum 2".into(), search_query: "Serum 2".into(), color: Some("#a1a1aa".into()) },
                PluginItem { label: "Ozone".into(), search_query: "Ozone".into(), color: Some("#facc15".into()) },
                PluginItem { label: "ShaperBox".into(), search_query: "ShaperBox".into(), color: Some("#facc15".into()) },
                PluginItem { label: "Valhalla".into(), search_query: "Valhalla".into(), color: Some("#c084fc".into()) },
                PluginItem { label: "Utility".into(), search_query: "Utility".into(), color: Some("#94a3b8".into()) },
                PluginItem { label: "EQ Eight".into(), search_query: "EQ Eight".into(), color: Some("#4ade80".into()) },
            ],
        }
    }
}

struct SharedState {
    config: AppConfig,
    mouse_x: f64,
    mouse_y: f64,
    alt_pressed: bool,
}

fn config_path() -> PathBuf {
    let mut dir = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
    dir.push("ableton-radial-suite");
    let _ = fs::create_dir_all(&dir);
    dir.push("config.json");
    dir
}

fn load_or_create_config() -> AppConfig {
    let path = config_path();
    if let Ok(content) = fs::read_to_string(&path) {
        if let Ok(cfg) = serde_json::from_str::<AppConfig>(&content) {
            return cfg;
        }
    }
    let default_cfg = AppConfig::default();
    if let Ok(json) = serde_json::to_string_pretty(&default_cfg) {
        let _ = fs::write(&path, json);
    }
    default_cfg
}

#[cfg(windows)]
fn is_ableton_active() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowTextW};
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return false;
        }
        let mut buf = [0u16; 256];
        let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        let title = String::from_utf16_lossy(&buf[..len as usize]);
        title.contains("Ableton Live") || title.contains("/") // VST windows often have "Plugin/Track"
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

        // Ableton plugin host windows use AbletonVstPlugClass / AbletonVst3PlugClass
        // and are not the main Ableton Live window.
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
        .args(["-e", "tell application \"System Events\" to get name of first application process whose frontmost is true"])
        .output()
    {
        let name = String::from_utf8_lossy(&out.stdout);
        return name.trim().contains("Live");
    }
    false
}

#[cfg(target_os = "macos")]
fn close_ableton_plugin_window_if_focused() -> bool {
    use std::process::Command;
    // Close frontmost window if it's a Live floating/plugin window (not main arrangement window)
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
fn is_ableton_active() -> bool { true }
#[cfg(not(any(windows, target_os = "macos")))]
fn close_ableton_plugin_window_if_focused() -> bool { false }

#[tauri::command]
fn get_config(state: tauri::State<'_, Arc<Mutex<SharedState>>>) -> AppConfig {
    state.lock().unwrap().config.clone()
}

#[tauri::command]
fn hide_menu(app: AppHandle) {
    if let Some(win) = app.get_webview_window("radial") {
        let _ = win.hide();
    }
}

#[tauri::command]
fn load_plugin(app: AppHandle, state: tauri::State<'_, Arc<Mutex<SharedState>>>, query: String) {
    let delay = state.lock().unwrap().config.search_delay_ms;
    if let Some(win) = app.get_webview_window("radial") {
        let _ = win.hide();
    }

    // Give OS a moment to return focus to Ableton Live
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(80));
        if let Ok(mut enigo) = Enigo::new(&Settings::default()) {
            #[cfg(target_os = "macos")]
            let modifier = Key::Meta;
            #[cfg(not(target_os = "macos"))]
            let modifier = Key::Control;

            // Open Ableton Browser Search (Ctrl+F / Cmd+F)
            let _ = enigo.key(modifier, Direction::Press);
            let _ = enigo.key(Key::Unicode('f'), Direction::Click);
            let _ = enigo.key(modifier, Direction::Release);

            thread::sleep(Duration::from_millis(60));
            let _ = enigo.text(&query);

            thread::sleep(Duration::from_millis(delay));
            let _ = enigo.key(Key::DownArrow, Direction::Click);
            thread::sleep(Duration::from_millis(40));
            let _ = enigo.key(Key::Return, Direction::Click);
        }
    });
}

fn show_radial_at_cursor(app: &AppHandle, x: f64, y: f64) {
    if let Some(win) = app.get_webview_window("radial") {
        let half = 210.0; // window is 420x420
        let pos = PhysicalPosition::new((x - half) as i32, (y - half) as i32);
        let _ = win.set_position(pos);
        let _ = win.show();
        let _ = win.set_focus();
        let _ = app.emit("radial-opened", ());
    }
}

pub fn run() {
    let initial_config = load_or_create_config();
    let shared = Arc::new(Mutex::new(SharedState {
        config: initial_config,
        mouse_x: 500.0,
        mouse_y: 500.0,
        alt_pressed: false,
    }));

    let shared_for_listener = Arc::clone(&shared);

    tauri::Builder::default()
        .manage(shared)
        .invoke_handler(tauri::generate_handler![get_config, hide_menu, load_plugin])
        .setup(move |app| {
            // System Tray
            let reload_i = MenuItem::with_id(app, "reload", "Reload config.json", true, None::<&str>)?;
            let quit_i = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&reload_i, &quit_i])?;

            let _tray = TrayIconBuilder::new()
                .menu(&menu)
                .tooltip("Ableton Radial Suite")
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "quit" => app.exit(0),
                    "reload" => {
                        let new_cfg = load_or_create_config();
                        if let Some(state) = app.try_state::<Arc<Mutex<SharedState>>>() {
                            state.lock().unwrap().config = new_cfg.clone();
                        }
                        let _ = app.emit("config-reloaded", new_cfg);
                    }
                    _ => {}
                })
                .build(app)?;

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
                        EventType::KeyRelease(RdevKey::Alt) | EventType::KeyRelease(RdevKey::AltGr) => {
                            st.alt_pressed = false;
                        }
                        EventType::KeyPress(RdevKey::Escape) => {
                            if st.config.esc_closes_plugin {
                                // Hide radial if visible, otherwise close Ableton plugin window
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
                        EventType::ButtonPress(Button::Middle) => {
                            if st.config.trigger == "middle_click" {
                                let (x, y) = (st.mouse_x, st.mouse_y);
                                drop(st);
                                if is_ableton_active() {
                                    show_radial_at_cursor(&app_handle, x, y);
                                }
                            }
                        }
                        EventType::ButtonPress(Button::Right) => {
                            if st.config.trigger == "alt_right_click" && st.alt_pressed {
                                let (x, y) = (st.mouse_x, st.mouse_y);
                                drop(st);
                                if is_ableton_active() {
                                    show_radial_at_cursor(&app_handle, x, y);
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
        .expect("error while running tauri application");
}
