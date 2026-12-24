use rdev::{listen, Button, Event, EventType, Key as RdevKey};
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::net::UdpSocket;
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
const BRIDGE_ADDR: &str = "127.0.0.1:41955";
const BRIDGE_SCRIPT_PY: &str = include_str!("../bridge/BBB_Bridge/__init__.py");

const ABLETON_COLOR_HEX: [&str; 7] = [
    "#f87171", // 0 Red (XMP 1)
    "#fb923c", // 1 Orange (XMP 2)
    "#facc15", // 2 Yellow (XMP 3)
    "#4ade80", // 3 Green (XMP 4)
    "#60a5fa", // 4 Blue (XMP 5)
    "#c084fc", // 5 Purple (XMP 6)
    "#94a3b8", // 6 Grey (XMP 7)
];

const ABLETON_COLOR_DEFAULT_NAMES: [&str; 7] = [
    "Red", "Orange", "Yellow", "Green", "Blue", "Purple", "Grey",
];

fn default_result_index() -> u32 {
    1
}

fn default_load_mode() -> String {
    "bridge".to_string()
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginItem {
    pub label: String,
    pub search_query: String,
    #[serde(default = "default_result_index")]
    pub result_index: u32,
    pub color: Option<String>,
    #[serde(default)]
    pub dev_id: Option<String>,
    #[serde(default)]
    pub vendor: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub trigger: String, // "middle_click" | "alt_right_click"
    pub esc_closes_plugin: bool,
    pub search_delay_ms: u64,
    #[serde(default = "default_load_mode")]
    pub load_mode: String, // "bridge" | "macro"
    #[serde(default = "default_true")]
    pub fallback_to_macro: bool,
    #[serde(default)]
    pub ableton_user_library: Option<String>,
    pub items: Vec<PluginItem>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            trigger: "middle_click".to_string(),
            esc_closes_plugin: true,
            search_delay_ms: 350,
            load_mode: "bridge".to_string(),
            fallback_to_macro: true,
            ableton_user_library: None,
            items: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct BridgeStatus {
    pub installed: bool,
    pub up_to_date: bool,
    pub script_path: Option<String>,
    pub connected: bool,
    pub live_version: Option<String>,
    pub bridge_version: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LoadOutcome {
    pub ok: bool,
    pub method: String, // "bridge" | "macro" | "none"
    pub message: String,
}

#[derive(Debug, Clone)]
struct DbPluginRecord {
    dev_identifier: String,
    name: String,
    vendor: String,
    format: String,
    enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ScannedPlugin {
    pub name: String,
    pub vendor: String,
    pub format: String,
    pub dev_id: Option<String>,
    pub color_index: Option<u8>,
    pub color_hex: Option<String>,
    pub collection_name: Option<String>,
    pub source: String, // "ableton_db" | "filesystem"
}

#[derive(Debug, Clone, Serialize)]
pub struct AbletonTaggedItem {
    pub name: String,
    pub search_query: String,
    pub vendor: Option<String>,
    pub dev_id: Option<String>,
    pub kind: String,
    pub color_index: u8,
    pub color_hex: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct AbletonCollectionGroup {
    pub color_index: u8,
    pub name: String,
    pub hex: String,
    pub items: Vec<AbletonTaggedItem>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AbletonCollectionsReport {
    pub user_library_path: Option<String>,
    pub plugins_db_path: Option<String>,
    pub plugins_db_count: usize,
    pub xmp_files_read: usize,
    pub collections: Vec<AbletonCollectionGroup>,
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
            if cfg.load_mode != "bridge" && cfg.load_mode != "macro" {
                cfg.load_mode = "bridge".to_string();
            }
            return cfg;
        }
    }
    let default_cfg = AppConfig::default();
    let _ = save_config_to_disk(&default_cfg);
    default_cfg
}

// =========================================================================
// Ableton Bridge UDP Client & Remote Script Installer
// =========================================================================

fn bridge_udp_request(
    payload: &serde_json::Value,
    timeout_ms: u64,
) -> Result<serde_json::Value, String> {
    let sock = UdpSocket::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    sock.set_read_timeout(Some(Duration::from_millis(timeout_ms)))
        .map_err(|e| e.to_string())?;
    sock.set_write_timeout(Some(Duration::from_millis(250)))
        .map_err(|e| e.to_string())?;

    let bytes = serde_json::to_vec(payload).map_err(|e| e.to_string())?;
    sock.send_to(&bytes, BRIDGE_ADDR)
        .map_err(|e| e.to_string())?;

    let mut buf = [0u8; 65535];
    let (n, _) = sock.recv_from(&mut buf).map_err(|e| e.to_string())?;
    serde_json::from_slice(&buf[..n]).map_err(|e| e.to_string())
}

fn bridge_script_target_path(custom_user_library: Option<&str>) -> Option<PathBuf> {
    find_ableton_user_library(custom_user_library).map(|lib| {
        lib.join("Remote Scripts")
            .join("BBB_Bridge")
            .join("__init__.py")
    })
}

fn compute_bridge_status(custom_user_library: Option<&str>) -> BridgeStatus {
    let target = bridge_script_target_path(custom_user_library);
    let (installed, up_to_date) = match &target {
        Some(p) if p.exists() => {
            let matches = fs::read_to_string(p)
                .map(|existing| existing == BRIDGE_SCRIPT_PY)
                .unwrap_or(false);
            (true, matches)
        }
        _ => (false, false),
    };

    let ping_payload = serde_json::json!({ "cmd": "ping" });
    match bridge_udp_request(&ping_payload, 220) {
        Ok(resp) if resp.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) => BridgeStatus {
            installed,
            up_to_date,
            script_path: target.map(|p| p.to_string_lossy().to_string()),
            connected: true,
            live_version: resp
                .get("live_version")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
            bridge_version: resp
                .get("bridge_version")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
        },
        _ => BridgeStatus {
            installed,
            up_to_date,
            script_path: target.map(|p| p.to_string_lossy().to_string()),
            connected: false,
            live_version: None,
            bridge_version: None,
        },
    }
}

fn execute_plugin_load(
    query: &str,
    label: Option<&str>,
    dev_id: Option<&str>,
    vendor: Option<&str>,
    result_index: u32,
    load_mode: &str,
    fallback_to_macro: bool,
    delay_ms: u64,
) -> LoadOutcome {
    if load_mode == "bridge" {
        let payload = serde_json::json!({
            "cmd": "load",
            "query": query,
            "label": label.unwrap_or(query),
            "dev_id": dev_id.unwrap_or(""),
            "vendor": vendor.unwrap_or(""),
            "result_index": result_index,
        });

        match bridge_udp_request(&payload, 1500) {
            Ok(resp) => {
                if resp.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) {
                    let loaded = resp
                        .get("loaded")
                        .and_then(|v| v.as_str())
                        .unwrap_or(query);
                    let elapsed = resp
                        .get("elapsed_ms")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0);
                    focus_ableton_main_window();
                    return LoadOutcome {
                        ok: true,
                        method: "bridge".to_string(),
                        message: format!("브릿지 로드 완료: {} ({}ms)", loaded, elapsed),
                    };
                }
                let err_code = resp
                    .get("error")
                    .and_then(|v| v.as_str())
                    .unwrap_or("unknown");
                if !fallback_to_macro {
                    return LoadOutcome {
                        ok: false,
                        method: "bridge".to_string(),
                        message: format!("브릿지에서 항목을 찾지 못했습니다 ({})", err_code),
                    };
                }
            }
            Err(_) => {
                if !fallback_to_macro {
                    return LoadOutcome {
                        ok: false,
                        method: "none".to_string(),
                        message: "Ableton 브릿지가 연결되어 있지 않습니다.".to_string(),
                    };
                }
            }
        }
    }

    // Fallback or explicit macro mode (direct OS keyboard input, zero clipboard)
    trigger_ableton_browser_load(query, delay_ms, result_index);
    LoadOutcome {
        ok: true,
        method: "macro".to_string(),
        message: format!("키보드 검색으로 로드 시도: {}", query),
    }
}

// =========================================================================
// OS-Specific Window Detection & Direct Keyboard Input (Zero Clipboard!)
// =========================================================================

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

#[cfg(windows)]
fn win_send_inputs(inputs: &[windows_sys::Win32::UI::Input::KeyboardAndMouse::INPUT]) {
    use std::mem::size_of;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{SendInput, INPUT};
    unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            size_of::<INPUT>() as i32,
        );
    }
}

#[cfg(windows)]
fn win_vk_input(vk: u16, key_up: bool) -> windows_sys::Win32::UI::Input::KeyboardAndMouse::INPUT {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        MapVirtualKeyW, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    };
    let scan = unsafe { MapVirtualKeyW(vk as u32, 0) as u16 };
    let flags = if key_up { KEYEVENTF_KEYUP } else { 0 };
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

#[cfg(windows)]
fn win_unicode_input(
    code_unit: u16,
    key_up: bool,
) -> windows_sys::Win32::UI::Input::KeyboardAndMouse::INPUT {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE,
    };
    let flags = if key_up {
        KEYEVENTF_UNICODE | KEYEVENTF_KEYUP
    } else {
        KEYEVENTF_UNICODE
    };
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: 0,
                wScan: code_unit,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

#[cfg(windows)]
fn trigger_ableton_browser_load(query: &str, delay_ms: u64, result_index: u32) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        VK_BACK, VK_CONTROL, VK_DOWN, VK_RETURN,
    };

    focus_ableton_main_window();
    thread::sleep(Duration::from_millis(95));

    win_send_inputs(&[
        win_vk_input(VK_CONTROL, false),
        win_vk_input(0x46, false),
        win_vk_input(0x46, true),
        win_vk_input(VK_CONTROL, true),
    ]);
    thread::sleep(Duration::from_millis(120));

    win_send_inputs(&[
        win_vk_input(VK_CONTROL, false),
        win_vk_input(0x41, false),
        win_vk_input(0x41, true),
        win_vk_input(VK_CONTROL, true),
    ]);
    thread::sleep(Duration::from_millis(30));

    win_send_inputs(&[win_vk_input(VK_BACK, false), win_vk_input(VK_BACK, true)]);
    thread::sleep(Duration::from_millis(40));

    for unit in query.encode_utf16() {
        win_send_inputs(&[
            win_unicode_input(unit, false),
            win_unicode_input(unit, true),
        ]);
        thread::sleep(Duration::from_millis(4));
    }

    thread::sleep(Duration::from_millis(delay_ms));

    for _ in 0..result_index {
        win_send_inputs(&[win_vk_input(VK_DOWN, false), win_vk_input(VK_DOWN, true)]);
        thread::sleep(Duration::from_millis(60));
    }

    thread::sleep(Duration::from_millis(45));
    win_send_inputs(&[
        win_vk_input(VK_RETURN, false),
        win_vk_input(VK_RETURN, true),
    ]);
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

#[cfg(target_os = "macos")]
fn trigger_ableton_browser_load(query: &str, delay_ms: u64, result_index: u32) {
    use enigo::{Direction, Enigo, Key, Keyboard, Settings};

    focus_ableton_main_window();
    thread::sleep(Duration::from_millis(95));

    if let Ok(mut enigo) = Enigo::new(&Settings::default()) {
        let _ = enigo.key(Key::Meta, Direction::Press);
        let _ = enigo.key(Key::Unicode('f'), Direction::Click);
        let _ = enigo.key(Key::Meta, Direction::Release);
        thread::sleep(Duration::from_millis(120));

        let _ = enigo.key(Key::Meta, Direction::Press);
        let _ = enigo.key(Key::Unicode('a'), Direction::Click);
        let _ = enigo.key(Key::Meta, Direction::Release);
        thread::sleep(Duration::from_millis(30));
        let _ = enigo.key(Key::Backspace, Direction::Click);
        thread::sleep(Duration::from_millis(40));

        let _ = enigo.text(query);
        thread::sleep(Duration::from_millis(delay_ms));

        for _ in 0..result_index {
            let _ = enigo.key(Key::DownArrow, Direction::Click);
            thread::sleep(Duration::from_millis(60));
        }

        thread::sleep(Duration::from_millis(45));
        let _ = enigo.key(Key::Return, Direction::Click);
    }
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
#[cfg(not(any(windows, target_os = "macos")))]
fn trigger_ableton_browser_load(_query: &str, _delay_ms: u64, _result_index: u32) {}

// =========================================================================
// Ableton Live-plugins-*.db Reader (Exact Browser Names, Vendors & IDs)
// =========================================================================

fn format_from_dev_identifier(dev_id: &str) -> String {
    let l = dev_id.to_lowercase();
    if l.starts_with("device:vst3:instr:") {
        "VST3 Inst".to_string()
    } else if l.starts_with("device:vst3:") {
        "VST3".to_string()
    } else if l.starts_with("device:au:") || l.starts_with("device:auv") {
        if l.contains(":instr:") {
            "AU Inst".to_string()
        } else {
            "AU".to_string()
        }
    } else if l.starts_with("device:vst:") {
        if l.contains(":instr:") {
            "VST2 Inst".to_string()
        } else {
            "VST2".to_string()
        }
    } else {
        "Plugin".to_string()
    }
}

fn find_ableton_plugins_db() -> Option<PathBuf> {
    let mut db_dirs: Vec<PathBuf> = Vec::new();
    #[cfg(windows)]
    {
        if let Some(local) = dirs::data_local_dir() {
            db_dirs.push(local.join("Ableton").join("Live Database"));
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = dirs::home_dir() {
            db_dirs.push(
                home.join("Library")
                    .join("Application Support")
                    .join("Ableton")
                    .join("Live Database"),
            );
        }
    }

    let mut candidates: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    for dir in db_dirs {
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_file() {
                    let fname = entry.file_name().to_string_lossy().to_lowercase();
                    if fname.starts_with("live-plugins") && fname.ends_with(".db") {
                        let mtime = entry
                            .metadata()
                            .and_then(|m| m.modified())
                            .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                        candidates.push((mtime, p));
                    }
                }
            }
        }
    }
    candidates.sort_by(|a, b| b.0.cmp(&a.0));
    candidates.into_iter().next().map(|(_, p)| p)
}

fn read_rows_from_sqlite_conn(conn: &Connection) -> Vec<DbPluginRecord> {
    let mut out = Vec::new();
    let sql = "SELECT dev_identifier, name, vendor, enabled FROM plugins \
               WHERE dev_identifier IS NOT NULL AND dev_identifier != '' \
               AND name IS NOT NULL AND name != ''";
    if let Ok(mut stmt) = conn.prepare(sql) {
        if let Ok(rows) = stmt.query_map([], |row| {
            let dev_id: String = row.get(0)?;
            let name: String = row.get(1)?;
            let vendor: Option<String> = row.get(2).ok().flatten();
            let enabled: i64 = row.get(3).unwrap_or(1);
            Ok((dev_id, name, vendor, enabled))
        }) {
            for r in rows.flatten() {
                let (dev_id, name, vendor_opt, enabled) = r;
                let clean_name = name.trim().to_string();
                if clean_name.is_empty() {
                    continue;
                }
                let raw_vendor = vendor_opt.unwrap_or_default().trim().to_string();
                let vendor = if raw_vendor.is_empty() {
                    guess_vendor_from_name(&clean_name)
                        .unwrap_or_else(|| "기타 (Other)".to_string())
                } else {
                    normalize_vendor_name(&raw_vendor)
                };
                out.push(DbPluginRecord {
                    format: format_from_dev_identifier(&dev_id),
                    dev_identifier: dev_id.trim().to_string(),
                    name: clean_name,
                    vendor,
                    enabled: enabled != 0,
                });
            }
        }
    }
    out
}

fn load_ableton_plugins_db() -> (Option<PathBuf>, Vec<DbPluginRecord>) {
    let db_path = match find_ableton_plugins_db() {
        Some(p) => p,
        None => return (None, Vec::new()),
    };

    if let Ok(conn) = Connection::open_with_flags(
        &db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    ) {
        let _ = conn.busy_timeout(Duration::from_millis(350));
        let rows = read_rows_from_sqlite_conn(&conn);
        if !rows.is_empty() {
            return (Some(db_path), rows);
        }
    }

    let tmp_base = std::env::temp_dir().join("bbb_live_plugins_snapshot.db");
    if fs::copy(&db_path, &tmp_base).is_ok() {
        for suffix in ["-wal", "-shm"] {
            let src_side = PathBuf::from(format!("{}{}", db_path.to_string_lossy(), suffix));
            let dst_side = PathBuf::from(format!("{}{}", tmp_base.to_string_lossy(), suffix));
            if src_side.exists() {
                let _ = fs::copy(&src_side, &dst_side);
            } else {
                let _ = fs::remove_file(&dst_side);
            }
        }
        if let Ok(conn) = Connection::open_with_flags(
            &tmp_base,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        ) {
            let rows = read_rows_from_sqlite_conn(&conn);
            return (Some(db_path), rows);
        }
    }

    (Some(db_path), Vec::new())
}

// =========================================================================
// Vendor Normalization & Filesystem Fallback Helpers
// =========================================================================

fn normalize_vendor_name(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    for suffix in [
        ", Inc.",
        " Inc.",
        ", Inc",
        " Inc",
        ", LLC",
        " LLC",
        ", Ltd.",
        " Ltd.",
        ", Ltd",
        " Ltd",
        " GmbH & Co. KG",
        " GmbH",
        " Co., Ltd.",
        " Co.",
        " S.A.S.",
        " B.V.",
        " AB",
        " AG",
        " Pty Ltd",
    ] {
        if s.len() > suffix.len() && s.ends_with(suffix) {
            s = s[..s.len() - suffix.len()]
                .trim_end_matches([',', ' '])
                .to_string();
        }
    }
    let lower = s.to_lowercase();
    if lower.contains("universal audio") || lower == "uaudio" {
        return "Universal Audio".to_string();
    }
    if lower.contains("fabfilter") {
        return "FabFilter".to_string();
    }
    if lower.contains("izotope") {
        return "iZotope".to_string();
    }
    if lower.contains("xfer") {
        return "Xfer Records".to_string();
    }
    if lower.contains("valhalla") {
        return "Valhalla DSP".to_string();
    }
    if lower.contains("native instruments") {
        return "Native Instruments".to_string();
    }
    if lower.contains("cableguys") {
        return "Cableguys".to_string();
    }
    if lower.contains("softube") {
        return "Softube".to_string();
    }
    if lower.contains("soundtoys") {
        return "Soundtoys".to_string();
    }
    if lower.contains("sylredhel") {
        return "Sylredhel".to_string();
    }
    if lower.contains("arturia") {
        return "Arturia".to_string();
    }
    if lower.contains("waves audio") || lower == "waves" {
        return "Waves".to_string();
    }
    if lower.contains("solid state logic") {
        return "Solid State Logic".to_string();
    }
    if lower.contains("plugin alliance") || lower.contains("brainworx") {
        return "Plugin Alliance".to_string();
    }
    s
}

fn read_vendor_from_moduleinfo(bundle_path: &Path) -> Option<String> {
    let candidates = [
        bundle_path
            .join("Contents")
            .join("Resources")
            .join("moduleinfo.json"),
        bundle_path.join("Contents").join("moduleinfo.json"),
    ];
    for p in &candidates {
        if let Ok(text) = fs::read_to_string(p) {
            if let Some(fi_pos) = text.find("\"Factory Info\"") {
                let slice = &text[fi_pos..];
                if let Some(v_pos) = slice.find("\"Vendor\"") {
                    let after = &slice[v_pos + 8..];
                    if let Some(colon) = after.find(':') {
                        let rest = after[colon + 1..].trim_start();
                        if let Some(stripped) = rest.strip_prefix('"') {
                            if let Some(end_q) = stripped.find('"') {
                                let val = stripped[..end_q].trim();
                                if !val.is_empty() {
                                    return Some(normalize_vendor_name(val));
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    None
}

#[cfg(windows)]
fn read_vendor_from_pe_rsrc(bin_path: &Path) -> Option<String> {
    let mut f = File::open(bin_path).ok()?;
    let mut header = [0u8; 4096];
    let n = f.read(&mut header).ok()?;
    if n < 64 || &header[0..2] != b"MZ" {
        return None;
    }
    let pe_off = u32::from_le_bytes([header[60], header[61], header[62], header[63]]) as usize;
    if pe_off + 24 >= n || &header[pe_off..pe_off + 4] != b"PE\0\0" {
        return None;
    }
    let num_sections = u16::from_le_bytes([header[pe_off + 6], header[pe_off + 7]]) as usize;
    let opt_hdr_size = u16::from_le_bytes([header[pe_off + 20], header[pe_off + 21]]) as usize;
    let sec_table = pe_off + 24 + opt_hdr_size;

    let mut rsrc_offset: Option<u64> = None;
    let mut rsrc_size: usize = 0;

    for i in 0..num_sections {
        let off = sec_table + i * 40;
        if off + 40 > n {
            break;
        }
        let sec_name = &header[off..off + 8];
        if sec_name.starts_with(b".rsrc") {
            let raw_size = u32::from_le_bytes([
                header[off + 16],
                header[off + 17],
                header[off + 18],
                header[off + 19],
            ]) as usize;
            let raw_ptr = u32::from_le_bytes([
                header[off + 20],
                header[off + 21],
                header[off + 22],
                header[off + 23],
            ]) as u64;
            rsrc_offset = Some(raw_ptr);
            rsrc_size = raw_size.min(1024 * 1024);
            break;
        }
    }

    let raw_ptr = rsrc_offset?;
    if rsrc_size == 0 {
        return None;
    }
    f.seek(SeekFrom::Start(raw_ptr)).ok()?;
    let mut buf = vec![0u8; rsrc_size];
    let read_n = f.read(&mut buf).ok()?;
    buf.truncate(read_n);

    let needle: Vec<u8> = "CompanyName\0"
        .encode_utf16()
        .flat_map(|u| u.to_le_bytes())
        .collect();

    let pos = buf
        .windows(needle.len())
        .position(|w| w == needle.as_slice())?;
    let mut cur = pos + needle.len();
    let max_skip = (cur + 8).min(buf.len());
    while cur + 1 < max_skip && buf[cur] == 0 && buf[cur + 1] == 0 {
        cur += 2;
    }
    let mut units = Vec::new();
    while cur + 1 < buf.len() && units.len() < 80 {
        let u = u16::from_le_bytes([buf[cur], buf[cur + 1]]);
        if u == 0 {
            break;
        }
        units.push(u);
        cur += 2;
    }
    let company = String::from_utf16_lossy(&units).trim().to_string();
    if company.len() >= 2 && !company.eq_ignore_ascii_case("TODO") {
        Some(normalize_vendor_name(&company))
    } else {
        None
    }
}

#[cfg(target_os = "macos")]
fn read_vendor_from_plist(bundle_path: &Path) -> Option<String> {
    let plist_path = bundle_path.join("Contents").join("Info.plist");
    let text = fs::read_to_string(plist_path).ok()?;
    if let Some(pos) = text.find("<key>name</key>") {
        let rest = &text[pos + 15..];
        if let Some(s1) = rest.find("<string>") {
            let after = &rest[s1 + 8..];
            if let Some(s2) = after.find("</string>") {
                let val = &after[..s2];
                if let Some(colon) = val.find(':') {
                    let v = val[..colon].trim();
                    if !v.is_empty() {
                        return Some(normalize_vendor_name(v));
                    }
                }
            }
        }
    }
    None
}

fn guess_vendor_from_name(plugin_name: &str) -> Option<String> {
    let l = plugin_name.to_lowercase();
    let rules: &[(&[&str], &str)] = &[
        (&["fabfilter", "pro-q", "pro-l", "pro-c", "pro-r", "pro-mb", "pro-ds", "pro-g", "saturn 2", "timeless", "volcano", "twin 3"], "FabFilter"),
        (&["uadx", "uad ", "uad-"], "Universal Audio"),
        (&["serum", "lfotool", "ott", "cthulhu", "nerve"], "Xfer Records"),
        (&["ozone", "neutron", "nectar", "rx ", "rx10", "rx11", "tonal balance", "neoverb", "vinyl", "trash"], "iZotope"),
        (&["valhalla"], "Valhalla DSP"),
        (&["shaperbox", "kickstart", "volumeshaper", "halftime", "filtershaper", "timeshaper"], "Cableguys"),
        (&["weiss", "softube", "tube-tech", "console 1", "tape", "harmonics"], "Softube"),
        (&["kontakt", "massive", "fm8", "absynth", "reaktor", "guitar rig", "raum", "replika", "supercharger", "solid bus", "transient master"], "Native Instruments"),
        (&["decapitator", "echoboy", "little alterboy", "microshift", "crystallizer", "panman", "filterfreak", "phase mistress", "devil-loc", "radiator", "sie-q", "superplate", "effect rack"], "Soundtoys"),
        (&["origami fairy", "slippery fairy", "sandpaper fairy", "choir fairy", "sine fairy", "kibitz fairy", "tube fairy", "sylredhel"], "Sylredhel"),
        (&["soothe", "spiff", "bloom"], "oeksound"),
        (&["arturia", "pigments", "analog lab", "mini v", "prophet", "jup-8", "cs-80", "jun-6", "dx7 v", "piano v"], "Arturia"),
        (&["waveshell", "waves ", "cla-", "l1 ", "l2 ", "c4 ", "c6 ", "rcomp", "rvox", "h-delay", "j37", "abbey road"], "Waves"),
        (&["kilohearts", "phase plant", "multipass", "snap heap", "khs "], "Kilohearts"),
        (&["tdr ", "tokyo dawn"], "Tokyo Dawn Labs"),
        (&["melda", "mauto", "mcompressor", "mequalizer", "mfreeform"], "MeldaProduction"),
        (&["bx_", "brainworx", "shadow hills", "elysia", "spl "], "Plugin Alliance"),
        (&["ssl ", "solid state logic"], "Solid State Logic"),
        (&["rc-20", "addictive", "xo"], "XLN Audio"),
        (&["diva", "zebra", "hive", "repro", "satin", "presswerk", "colour copy"], "u-he"),
        (&["eventide", "blackhole", "h3000", "micro pitch", "shimmerverb"], "Eventide"),
        (&["trackspacer", "spectre", "cassette"], "Wavesfactory"),
        (&["gullfoss"], "Soundtheory"),
        (&["span", "voxengo", "correlometer"], "Voxengo"),
        (&["omnisphere", "keyscape", "trilian", "stylus"], "Spectrasonics"),
        (&["vital"], "Vital Audio"),
        (&["portal", "thermal", "movement"], "Output"),
        (&["oxford", "sonnox"], "Sonnox"),
    ];
    for (keywords, vendor) in rules {
        if keywords.iter().any(|k| l.contains(k)) {
            return Some((*vendor).to_string());
        }
    }
    None
}

fn detect_plugin_vendor_fs(path: &Path, root_dir: &Path, clean_name: &str) -> String {
    if path.is_dir() {
        if let Some(v) = read_vendor_from_moduleinfo(path) {
            return v;
        }
    }
    #[cfg(target_os = "macos")]
    if path.is_dir() {
        if let Some(v) = read_vendor_from_plist(path) {
            return v;
        }
    }
    #[cfg(windows)]
    {
        if path.is_file() {
            if let Some(v) = read_vendor_from_pe_rsrc(path) {
                return v;
            }
        } else if path.is_dir() {
            let win_bin_dir = path.join("Contents").join("x86_64-win");
            if let Ok(entries) = fs::read_dir(&win_bin_dir) {
                for e in entries.flatten() {
                    let p = e.path();
                    if p.is_file() {
                        if let Some(v) = read_vendor_from_pe_rsrc(&p) {
                            return v;
                        }
                    }
                }
            }
        }
    }
    if let Some(v) = guess_vendor_from_name(clean_name) {
        return v;
    }
    if let Ok(rel) = path.strip_prefix(root_dir) {
        let comps: Vec<String> = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().to_string())
            .collect();
        if comps.len() >= 2 {
            let folder = comps[0].trim();
            let lower = folder.to_lowercase();
            if !folder.is_empty()
                && !matches!(
                    lower.as_str(),
                    "vst" | "vst2" | "vst3" | "plugins" | "plug-ins" | "au" | "components" | "64bit" | "x64"
                )
            {
                return normalize_vendor_name(folder);
            }
        }
    }
    "기타 (Other)".to_string()
}

// =========================================================================
// Ableton Live Collections (7-Color Tags) Reader (Plugin XMP + Folder XMP)
// =========================================================================

fn find_ableton_user_library(custom_path: Option<&str>) -> Option<PathBuf> {
    if let Some(c) = custom_path {
        let trimmed = c.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            if p.exists() {
                return Some(p);
            }
        }
    }

    let mut candidates: Vec<PathBuf> = Vec::new();
    #[cfg(windows)]
    {
        if let Some(doc) = dirs::document_dir() {
            candidates.push(doc.join("Ableton").join("User Library"));
        }
        if let Some(home) = dirs::home_dir() {
            candidates.push(home.join("Documents").join("Ableton").join("User Library"));
            candidates.push(
                home.join("OneDrive")
                    .join("Documents")
                    .join("Ableton")
                    .join("User Library"),
            );
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = dirs::home_dir() {
            candidates.push(home.join("Music").join("Ableton").join("User Library"));
        }
    }

    for p in candidates {
        if p.exists() {
            return Some(p);
        }
    }
    None
}

fn xml_unescape(input: &str) -> String {
    let mut s = input
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'");
    if s.contains('%') {
        let bytes = s.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'%' && i + 2 < bytes.len() {
                if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                    if let Ok(val) = u8::from_str_radix(hex, 16) {
                        out.push(val);
                        i += 3;
                        continue;
                    }
                }
            }
            out.push(bytes[i]);
            i += 1;
        }
        if let Ok(decoded) = String::from_utf8(out) {
            s = decoded;
        }
    }
    s
}

fn extract_tag_value(block: &str, tag_name: &str) -> Option<String> {
    let open = format!("<{}>", tag_name);
    let close = format!("</{}>", tag_name);
    if let Some(s) = block.find(&open) {
        let start = s + open.len();
        if let Some(e) = block[start..].find(&close) {
            return Some(xml_unescape(block[start..start + e].trim()));
        }
    }
    let attr = format!("{}=\"", tag_name);
    if let Some(s) = block.find(&attr) {
        let start = s + attr.len();
        if let Some(e) = block[start..].find('"') {
            return Some(xml_unescape(block[start..start + e].trim()));
        }
    }
    None
}

fn extract_top_level_rdf_li_blocks(content: &str) -> Vec<&str> {
    let region = if let Some(s) = content.find("<ablFR:items>") {
        let start = s + "<ablFR:items>".len();
        if let Some(e) = content[start..].find("</ablFR:items>") {
            &content[start..start + e]
        } else {
            &content[start..]
        }
    } else {
        content
    };

    let bytes = region.as_bytes();
    let n = bytes.len();
    let mut blocks = Vec::new();
    let mut depth: usize = 0;
    let mut item_start: Option<usize> = None;
    let mut i: usize = 0;

    while i < n {
        let open_rel = region[i..].find("<rdf:li");
        let close_rel = region[i..].find("</rdf:li>");

        let is_open = match (open_rel, close_rel) {
            (None, None) => break,
            (Some(_), None) => true,
            (None, Some(_)) => false,
            (Some(o), Some(c)) => o < c,
        };

        if is_open {
            let o = open_rel.unwrap();
            let open_idx = i + o;
            let after = open_idx + 7;
            let is_tag_boundary = after < n
                && matches!(bytes[after], b' ' | b'>' | b'/' | b'\t' | b'\r' | b'\n');
            if is_tag_boundary {
                if let Some(gt_rel) = region[after..].find('>') {
                    let gt = after + gt_rel;
                    let self_closing = gt > open_idx && bytes[gt - 1] == b'/';
                    if self_closing {
                        if depth == 0 {
                            blocks.push(&region[open_idx..=gt]);
                        }
                    } else {
                        if depth == 0 {
                            item_start = Some(open_idx);
                        }
                        depth += 1;
                    }
                    i = gt + 1;
                } else {
                    break;
                }
            } else {
                i = after;
            }
        } else {
            let c = close_rel.unwrap();
            let close_idx = i + c;
            if depth > 0 {
                depth -= 1;
                if depth == 0 {
                    if let Some(st) = item_start.take() {
                        blocks.push(&region[st..close_idx]);
                    }
                }
            }
            i = close_idx + "</rdf:li>".len();
        }
    }

    blocks
}

fn push_ableton_color_id(raw_id: u8, colors: &mut Vec<u8>) {
    if (1..=7).contains(&raw_id) {
        let zero_based = raw_id - 1;
        if !colors.contains(&zero_based) {
            colors.push(zero_based);
        }
    }
}

fn extract_colors_from_block(block: &str) -> Vec<u8> {
    let mut colors = Vec::new();
    if let Some(s) = block.find("<ablFR:colors>") {
        let rest = &block[s + "<ablFR:colors>".len()..];
        if let Some(e) = rest.find("</ablFR:colors>") {
            let inner = &rest[..e];
            let mut cur = 0;
            while let Some(li_s) = inner[cur..].find("<rdf:li>") {
                let val_s = cur + li_s + "<rdf:li>".len();
                if let Some(li_e) = inner[val_s..].find("</rdf:li>") {
                    if let Ok(raw_id) = inner[val_s..val_s + li_e].trim().parse::<u8>() {
                        push_ableton_color_id(raw_id, &mut colors);
                    }
                    cur = val_s + li_e + "</rdf:li>".len();
                } else {
                    break;
                }
            }
        }
    }
    if let Some(v) = extract_tag_value(block, "ablFR:color") {
        if let Ok(raw_id) = v.parse::<u8>() {
            push_ableton_color_id(raw_id, &mut colors);
        }
    }
    colors
}

fn classify_and_clean_ableton_file(raw_path: &str) -> (String, String) {
    let file_part = raw_path
        .trim()
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(raw_path)
        .trim();
    let lower = file_part.to_lowercase();
    for (ext, kind) in [
        (".vst3", "VST3"),
        (".component", "AU"),
        (".dll", "VST2"),
        (".vst", "VST2"),
        (".vstpreset", "Preset"),
        (".aupreset", "Preset"),
        (".fxp", "Preset"),
        (".amxd", "M4L"),
        (".adv", "Device"),
        (".adg", "Rack"),
    ] {
        if lower.ends_with(ext) {
            let clean = file_part[..file_part.len() - ext.len()].trim().to_string();
            return (clean, kind.to_string());
        }
    }
    (file_part.to_string(), "Item".to_string())
}

fn collect_xmp_files_in_dir(
    dir: &Path,
    depth: usize,
    out: &mut Vec<PathBuf>,
    seen_paths: &mut HashSet<PathBuf>,
) {
    if depth == 0 || !dir.exists() {
        return;
    }
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file() {
                if let Some(ext) = p.extension() {
                    if ext.to_string_lossy().eq_ignore_ascii_case("xmp")
                        && seen_paths.insert(p.clone())
                    {
                        out.push(p);
                    }
                }
            } else if p.is_dir() {
                collect_xmp_files_in_dir(&p, depth - 1, out, seen_paths);
            }
        }
    }
}

fn find_ableton_folder_info_xmps(
    root: &Path,
    depth: usize,
    out: &mut Vec<PathBuf>,
    seen_paths: &mut HashSet<PathBuf>,
) {
    if depth == 0 || !root.exists() {
        return;
    }
    if let Ok(entries) = fs::read_dir(root) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                let name = entry.file_name().to_string_lossy().to_string();
                if name.eq_ignore_ascii_case("Ableton Folder Info") {
                    collect_xmp_files_in_dir(&p, 4, out, seen_paths);
                } else if !name.starts_with('.') {
                    find_ableton_folder_info_xmps(&p, depth - 1, out, seen_paths);
                }
            }
        }
    }
}

fn build_ableton_collections_data(
    custom_user_library: Option<&str>,
) -> (
    AbletonCollectionsReport,
    Vec<DbPluginRecord>,
    HashMap<String, Vec<u8>>,
    HashMap<String, Vec<u8>>,
) {
    let (db_path_opt, db_plugins) = load_ableton_plugins_db();

    let mut db_by_dev_id: HashMap<String, &DbPluginRecord> = HashMap::new();
    for rec in &db_plugins {
        let key = rec.dev_identifier.to_lowercase();
        match db_by_dev_id.get(&key) {
            Some(existing) if existing.enabled && !rec.enabled => {}
            _ => {
                db_by_dev_id.insert(key, rec);
            }
        }
    }

    let mut groups: Vec<AbletonCollectionGroup> = (0..7)
        .map(|i| AbletonCollectionGroup {
            color_index: i as u8,
            name: ABLETON_COLOR_DEFAULT_NAMES[i].to_string(),
            hex: ABLETON_COLOR_HEX[i].to_string(),
            items: Vec::new(),
        })
        .collect();

    let user_lib = find_ableton_user_library(custom_user_library);
    let mut xmp_files = Vec::new();
    let mut seen_xmp_paths = HashSet::new();

    if let Some(ref lib_path) = user_lib {
        find_ableton_folder_info_xmps(lib_path, 4, &mut xmp_files, &mut seen_xmp_paths);
    }

    let mut seen_per_color: [HashSet<String>; 7] = Default::default();
    let mut dev_id_colors: HashMap<String, Vec<u8>> = HashMap::new();
    let mut name_colors: HashMap<String, Vec<u8>> = HashMap::new();
    let mut xmp_read = 0usize;

    for xmp in &xmp_files {
        if let Ok(content) = fs::read_to_string(xmp) {
            xmp_read += 1;
            let resource = extract_tag_value(&content, "ablFR:resource").unwrap_or_default();

            if resource.eq_ignore_ascii_case("plugin") || content.contains("<ablFR:deviceId>") {
                if let Some(dev_id) = extract_tag_value(&content, "ablFR:deviceId") {
                    let colors = extract_colors_from_block(&content);
                    if !colors.is_empty() {
                        let dev_key = dev_id.to_lowercase();
                        let entry = dev_id_colors.entry(dev_key.clone()).or_default();
                        for &c in &colors {
                            if !entry.contains(&c) {
                                entry.push(c);
                            }
                        }

                        if let Some(rec) = db_by_dev_id.get(&dev_key) {
                            let n_entry = name_colors.entry(rec.name.to_lowercase()).or_default();
                            for &c in &colors {
                                if !n_entry.contains(&c) {
                                    n_entry.push(c);
                                }
                            }
                            for &color_idx in &colors {
                                let dedup_key = format!("plugin:{}", rec.name.to_lowercase());
                                if seen_per_color[color_idx as usize].insert(dedup_key) {
                                    groups[color_idx as usize].items.push(AbletonTaggedItem {
                                        name: rec.name.clone(),
                                        search_query: rec.name.clone(),
                                        vendor: Some(rec.vendor.clone()),
                                        dev_id: Some(rec.dev_identifier.clone()),
                                        kind: rec.format.clone(),
                                        color_index: color_idx,
                                        color_hex: ABLETON_COLOR_HEX[color_idx as usize]
                                            .to_string(),
                                    });
                                }
                            }
                        }
                    }
                }
                continue;
            }

            if content.contains("<ablFR:items>") {
                let blocks = extract_top_level_rdf_li_blocks(&content);
                for block in blocks {
                    let raw_path = match extract_tag_value(block, "ablFR:filePath") {
                        Some(v) if !v.is_empty() => v,
                        _ => continue,
                    };
                    let low = raw_path.to_lowercase();
                    if low.ends_with(".wav")
                        || low.ends_with(".aif")
                        || low.ends_with(".aiff")
                        || low.ends_with(".mp3")
                        || low.ends_with(".flac")
                        || low.ends_with(".ogg")
                        || low.ends_with(".als")
                        || low.ends_with(".alc")
                        || low.ends_with(".mid")
                        || low.ends_with(".asd")
                    {
                        continue;
                    }

                    let colors = extract_colors_from_block(block);
                    if colors.is_empty() {
                        continue;
                    }

                    let (clean_name, kind) = classify_and_clean_ableton_file(&raw_path);
                    if clean_name.is_empty() {
                        continue;
                    }

                    let n_entry = name_colors.entry(clean_name.to_lowercase()).or_default();
                    for &c in &colors {
                        if !n_entry.contains(&c) {
                            n_entry.push(c);
                        }
                    }

                    for &color_idx in &colors {
                        let dedup_key = format!("file:{}", clean_name.to_lowercase());
                        if seen_per_color[color_idx as usize].insert(dedup_key) {
                            groups[color_idx as usize].items.push(AbletonTaggedItem {
                                name: clean_name.clone(),
                                search_query: clean_name.clone(),
                                vendor: None,
                                dev_id: None,
                                kind: kind.clone(),
                                color_index: color_idx,
                                color_hex: ABLETON_COLOR_HEX[color_idx as usize].to_string(),
                            });
                        }
                    }
                }
            }
        }
    }

    for g in &mut groups {
        g.items.sort_by(|a, b| {
            let a_is_plugin = a.vendor.is_some();
            let b_is_plugin = b.vendor.is_some();
            b_is_plugin
                .cmp(&a_is_plugin)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
    }

    let report = AbletonCollectionsReport {
        user_library_path: user_lib.map(|p| p.to_string_lossy().to_string()),
        plugins_db_path: db_path_opt.map(|p| p.to_string_lossy().to_string()),
        plugins_db_count: db_plugins.len(),
        xmp_files_read: xmp_read,
        collections: groups,
    };

    (report, db_plugins, dev_id_colors, name_colors)
}

// =========================================================================
// Plugin Scanner (Ableton Live-plugins-1.db Primary + Filesystem Fallback)
// =========================================================================

fn collect_plugins_in_dir_fs(
    dir: &Path,
    root_dir: &Path,
    ext: &str,
    format_label: &str,
    depth: usize,
    seen: &mut HashSet<String>,
    name_colors: &HashMap<String, Vec<u8>>,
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
                if !clean.is_empty() && seen.insert(key.clone()) {
                    let vendor = detect_plugin_vendor_fs(&path, root_dir, &clean);
                    let first_color = name_colors.get(&key).and_then(|v| v.first().copied());
                    out.push(ScannedPlugin {
                        name: clean,
                        vendor,
                        format: format_label.to_string(),
                        dev_id: None,
                        color_index: first_color,
                        color_hex: first_color.map(|c| ABLETON_COLOR_HEX[c as usize].to_string()),
                        collection_name: first_color
                            .map(|c| ABLETON_COLOR_DEFAULT_NAMES[c as usize].to_string()),
                        source: "filesystem".to_string(),
                    });
                }
            } else if path.is_dir() {
                collect_plugins_in_dir_fs(
                    &path,
                    root_dir,
                    ext,
                    format_label,
                    depth - 1,
                    seen,
                    name_colors,
                    out,
                );
            }
        }
    }
}

#[tauri::command]
fn scan_installed_plugins(state: tauri::State<'_, Arc<Mutex<SharedState>>>) -> Vec<ScannedPlugin> {
    let custom_lib = state.lock().unwrap().config.ableton_user_library.clone();
    let (_report, db_plugins, dev_id_colors, name_colors) =
        build_ableton_collections_data(custom_lib.as_deref());

    let mut results: Vec<ScannedPlugin> = Vec::new();

    if !db_plugins.is_empty() {
        let has_any_enabled = db_plugins.iter().any(|p| p.enabled);
        let mut seen_names: HashMap<String, usize> = HashMap::new();

        for rec in &db_plugins {
            if has_any_enabled && !rec.enabled {
                continue;
            }
            let dev_key = rec.dev_identifier.to_lowercase();
            let name_key = format!("{}::{}", rec.vendor.to_lowercase(), rec.name.to_lowercase());

            let first_color = dev_id_colors
                .get(&dev_key)
                .and_then(|v| v.first().copied())
                .or_else(|| {
                    name_colors
                        .get(&rec.name.to_lowercase())
                        .and_then(|v| v.first().copied())
                });

            let item = ScannedPlugin {
                name: rec.name.clone(),
                vendor: rec.vendor.clone(),
                format: rec.format.clone(),
                dev_id: Some(rec.dev_identifier.clone()),
                color_index: first_color,
                color_hex: first_color.map(|c| ABLETON_COLOR_HEX[c as usize].to_string()),
                collection_name: first_color
                    .map(|c| ABLETON_COLOR_DEFAULT_NAMES[c as usize].to_string()),
                source: "ableton_db".to_string(),
            };

            if let Some(&existing_idx) = seen_names.get(&name_key) {
                let existing_is_vst3 = results[existing_idx].format.starts_with("VST3");
                let new_is_vst3 = item.format.starts_with("VST3");
                if new_is_vst3 && !existing_is_vst3 {
                    results[existing_idx] = item;
                } else if results[existing_idx].color_index.is_none() && item.color_index.is_some()
                {
                    results[existing_idx].color_index = item.color_index;
                    results[existing_idx].color_hex = item.color_hex;
                    results[existing_idx].collection_name = item.collection_name;
                }
            } else {
                seen_names.insert(name_key, results.len());
                results.push(item);
            }
        }
    }

    if results.is_empty() {
        let mut seen = HashSet::new();
        #[cfg(windows)]
        {
            let vst3_dirs = [
                PathBuf::from(r"C:\Program Files\Common Files\VST3"),
                PathBuf::from(r"C:\Program Files (x86)\Common Files\VST3"),
            ];
            for d in &vst3_dirs {
                collect_plugins_in_dir_fs(d, d, ".vst3", "VST3", 4, &mut seen, &name_colors, &mut results);
            }
            let vst2_dirs = [
                PathBuf::from(r"C:\Program Files\VSTPlugins"),
                PathBuf::from(r"C:\Program Files\Steinberg\VSTPlugins"),
                PathBuf::from(r"C:\Program Files\Common Files\VST2"),
            ];
            for d in &vst2_dirs {
                collect_plugins_in_dir_fs(d, d, ".dll", "VST2", 3, &mut seen, &name_colors, &mut results);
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
                collect_plugins_in_dir_fs(d, d, ".vst3", "VST3", 4, &mut seen, &name_colors, &mut results);
            }
            for d in &au_dirs {
                collect_plugins_in_dir_fs(d, d, ".component", "AU", 2, &mut seen, &name_colors, &mut results);
            }
        }
    }

    results.sort_by(|a, b| {
        let va = if a.vendor.starts_with("기타") {
            "zzz".to_string()
        } else {
            a.vendor.to_lowercase()
        };
        let vb = if b.vendor.starts_with("기타") {
            "zzz".to_string()
        } else {
            b.vendor.to_lowercase()
        };
        va.cmp(&vb)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    results
}

#[tauri::command]
fn scan_ableton_collections(
    state: tauri::State<'_, Arc<Mutex<SharedState>>>,
    custom_path: Option<String>,
) -> AbletonCollectionsReport {
    let fallback = state.lock().unwrap().config.ableton_user_library.clone();
    let effective = custom_path
        .filter(|s| !s.trim().is_empty())
        .or(fallback);
    let (report, _, _, _) = build_ableton_collections_data(effective.as_deref());
    report
}

// =========================================================================
// Tauri Window & Command Handlers
// =========================================================================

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
    if new_config.load_mode != "bridge" && new_config.load_mode != "macro" {
        new_config.load_mode = "bridge".to_string();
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
fn get_bridge_status(state: tauri::State<'_, Arc<Mutex<SharedState>>>) -> BridgeStatus {
    let custom_lib = state.lock().unwrap().config.ableton_user_library.clone();
    compute_bridge_status(custom_lib.as_deref())
}

#[tauri::command]
fn install_ableton_bridge(
    state: tauri::State<'_, Arc<Mutex<SharedState>>>,
) -> Result<BridgeStatus, String> {
    let custom_lib = state.lock().unwrap().config.ableton_user_library.clone();
    let target = bridge_script_target_path(custom_lib.as_deref()).ok_or_else(|| {
        "Ableton User Library 폴더를 찾지 못했습니다. [동작 설정]에서 User Library 경로를 먼저 지정해 주세요."
            .to_string()
    })?;
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("폴더 생성 실패: {}", e))?;
    }
    fs::write(&target, BRIDGE_SCRIPT_PY).map_err(|e| format!("스크립트 저장 실패: {}", e))?;
    Ok(compute_bridge_status(custom_lib.as_deref()))
}

#[tauri::command]
fn refresh_bridge_cache() -> Result<u64, String> {
    let resp = bridge_udp_request(&serde_json::json!({ "cmd": "refresh_cache" }), 3000)?;
    if resp.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) {
        Ok(resp.get("count").and_then(|v| v.as_u64()).unwrap_or(0))
    } else {
        Err("캐시 갱신 실패".to_string())
    }
}

#[tauri::command]
fn hide_menu(app: AppHandle) {
    if let Some(win) = app.get_webview_window("radial") {
        let _ = win.hide();
    }
}

#[tauri::command]
fn hide_settings(app: AppHandle) {
    if let Some(win) = app.get_webview_window("settings") {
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
    label: Option<String>,
    dev_id: Option<String>,
    vendor: Option<String>,
    result_index: Option<u32>,
) {
    let (delay, load_mode, fallback) = {
        let st = state.lock().unwrap();
        (
            st.config.search_delay_ms,
            st.config.load_mode.clone(),
            st.config.fallback_to_macro,
        )
    };
    let idx = result_index.unwrap_or(1).clamp(1, 15);

    if let Some(win) = app.get_webview_window("radial") {
        let _ = win.hide();
    }

    thread::spawn(move || {
        let _ = execute_plugin_load(
            &query,
            label.as_deref(),
            dev_id.as_deref(),
            vendor.as_deref(),
            idx,
            &load_mode,
            fallback,
            delay,
        );
    });
}

#[tauri::command]
fn test_load_plugin(
    state: tauri::State<'_, Arc<Mutex<SharedState>>>,
    query: String,
    label: Option<String>,
    dev_id: Option<String>,
    vendor: Option<String>,
    result_index: Option<u32>,
) -> LoadOutcome {
    let (delay, load_mode, fallback) = {
        let st = state.lock().unwrap();
        (
            st.config.search_delay_ms,
            st.config.load_mode.clone(),
            st.config.fallback_to_macro,
        )
    };
    let idx = result_index.unwrap_or(1).clamp(1, 15);
    execute_plugin_load(
        &query,
        label.as_deref(),
        dev_id.as_deref(),
        vendor.as_deref(),
        idx,
        &load_mode,
        fallback,
        delay,
    )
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
            get_bridge_status,
            install_ableton_bridge,
            refresh_bridge_cache,
            hide_menu,
            hide_settings,
            open_settings,
            open_config_dir,
            load_plugin,
            test_load_plugin,
            scan_installed_plugins,
            scan_ableton_collections
        ])
        .on_window_event(|window, event| {
            if window.label() == "settings" {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .setup(move |app| {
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

            if open_manager_on_start {
                open_settings_window(app.handle());
            }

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
                            if let Some(win) = app_handle.get_webview_window("radial") {
                                if win.is_visible().unwrap_or(false) {
                                    let _ = win.hide();
                                    return;
                                }
                            }
                            if let Some(win) = app_handle.get_webview_window("settings") {
                                if win.is_visible().unwrap_or(false)
                                    && win.is_focused().unwrap_or(false)
                                {
                                    let _ = win.hide();
                                    return;
                                }
                            }
                            if st.config.esc_closes_plugin {
                                drop(st);
                                let _ = close_ableton_plugin_window_if_focused();
                            }
                        }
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
