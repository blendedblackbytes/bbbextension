use rdev::{listen, Button, Event, EventType, Key as RdevKey};
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::net::{TcpListener, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicU8, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use tauri::{
    image::Image,
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, DragDropEvent, Emitter, Manager, WindowEvent,
};

pub const MAX_ITEMS: usize = 12;
const LAYOUT_WIN_W: f64 = 600.0;
const LAYOUT_WIN_H: f64 = 620.0;
const LAYOUT_CENTER_X: f64 = 300.0;
const LAYOUT_CENTER_Y: f64 = 264.0;

const BRIDGE_ADDR: &str = "127.0.0.1:41955";
const INSTANCE_LOCK_ADDR: &str = "127.0.0.1:41956";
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

const STOCK_DEVICES: &[(&str, &str)] = &[
    ("Utility", "Audio Effect"),
    ("EQ Eight", "Audio Effect"),
    ("EQ Three", "Audio Effect"),
    ("Compressor", "Audio Effect"),
    ("Glue Compressor", "Audio Effect"),
    ("Multiband Dynamics", "Audio Effect"),
    ("Limiter", "Audio Effect"),
    ("Gate", "Audio Effect"),
    ("Auto Filter", "Audio Effect"),
    ("Auto Pan", "Audio Effect"),
    ("Saturator", "Audio Effect"),
    ("Overdrive", "Audio Effect"),
    ("Roar", "Audio Effect"),
    ("Pedal", "Audio Effect"),
    ("Drum Buss", "Audio Effect"),
    ("Erosion", "Audio Effect"),
    ("Redux", "Audio Effect"),
    ("Vinyl Distortion", "Audio Effect"),
    ("Reverb", "Audio Effect"),
    ("Hybrid Reverb", "Audio Effect"),
    ("Delay", "Audio Effect"),
    ("Echo", "Audio Effect"),
    ("Grain Delay", "Audio Effect"),
    ("Chorus-Ensemble", "Audio Effect"),
    ("Phaser-Flanger", "Audio Effect"),
    ("Shifter", "Audio Effect"),
    ("Resonators", "Audio Effect"),
    ("Corpus", "Audio Effect"),
    ("Spectral Resonator", "Audio Effect"),
    ("Spectral Time", "Audio Effect"),
    ("Vocoder", "Audio Effect"),
    ("Tuner", "Audio Effect"),
    ("Spectrum", "Audio Effect"),
    ("Audio Effect Rack", "Rack"),
    ("Instrument Rack", "Rack"),
    ("Drum Rack", "Rack"),
    ("MIDI Effect Rack", "Rack"),
    ("Simpler", "Instrument"),
    ("Sampler", "Instrument"),
    ("Wavetable", "Instrument"),
    ("Operator", "Instrument"),
    ("Analog", "Instrument"),
    ("Drift", "Instrument"),
    ("Meld", "Instrument"),
    ("Collision", "Instrument"),
    ("Electric", "Instrument"),
    ("Tension", "Instrument"),
    ("Arpeggiator", "MIDI Effect"),
    ("Chord", "MIDI Effect"),
    ("Note Length", "MIDI Effect"),
    ("Pitch", "MIDI Effect"),
    ("Random", "MIDI Effect"),
    ("Scale", "MIDI Effect"),
    ("Velocity", "MIDI Effect"),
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
fn default_close_all_shortcut() -> String {
    "shift_esc".to_string()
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
    #[serde(default)]
    pub uri: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub trigger: String, // "middle_click" | "alt_right_click"
    #[serde(default = "default_true")]
    pub flick_select: bool,
    pub esc_closes_plugin: bool,
    #[serde(default = "default_close_all_shortcut")]
    pub close_all_shortcut: String, // "shift_esc" | "hold_esc" | "disabled"
    pub search_delay_ms: u64,
    #[serde(default = "default_load_mode")]
    pub load_mode: String, // "bridge" | "macro"
    #[serde(default = "default_true")]
    pub fallback_to_macro: bool,
    #[serde(default = "default_true")]
    pub sync_with_ableton: bool,
    #[serde(default)]
    pub ableton_user_library: Option<String>,
    pub items: Vec<PluginItem>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            trigger: "middle_click".to_string(),
            flick_select: true,
            esc_closes_plugin: true,
            close_all_shortcut: "shift_esc".to_string(),
            search_delay_ms: 350,
            load_mode: "bridge".to_string(),
            fallback_to_macro: true,
            sync_with_ableton: true,
            ableton_user_library: None,
            items: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ActionResult {
    pub ok: bool,
    pub message: String,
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
pub struct CatalogItem {
    pub name: String,
    pub search_query: String,
    pub sub: String,
    pub kind: String,
    pub vendor: Option<String>,
    pub dev_id: Option<String>,
    pub uri: Option<String>,
    pub color_index: Option<u8>,
    pub color_hex: Option<String>,
}

#[derive(Debug, Clone)]
struct DbPluginRecord {
    dev_identifier: String,
    name: String,
    vendor: String,
    format: String,
    enabled: bool,
}

// =========================================================================
// Lock-Free Hook Atomics + Isolated Config & MRU States (Zero Deadlocks!)
// =========================================================================

struct HookAtomics {
    epoch: Instant,
    mouse_x: AtomicI64,
    mouse_y: AtomicI64,
    alt_pressed: AtomicBool,
    shift_pressed: AtomicBool,
    esc_is_down: AtomicBool,
    esc_press_seq: AtomicU64,
    esc_hold_fired: AtomicBool,
    editing_mode: AtomicBool,
    radial_visible: AtomicBool,
    settings_visible: AtomicBool,
    // Config mirrors for lock-free reads inside OS hook
    trigger_mode: AtomicU8, // 0 = middle_click, 1 = alt_right_click
    esc_closes_plugin: AtomicBool,
    close_all_mode: AtomicU8, // 0 = shift_esc, 1 = hold_esc, 2 = disabled
    sync_with_ableton: AtomicBool,
    // Click gesture tracking
    mid_down_active: AtomicBool,
    mid_down_x: AtomicI64,
    mid_down_y: AtomicI64,
    mid_down_ms: AtomicU64,
    right_down_active: AtomicBool,
    right_down_x: AtomicI64,
    right_down_y: AtomicI64,
    right_down_ms: AtomicU64,
}

impl HookAtomics {
    fn new(cfg: &AppConfig) -> Self {
        let s = Self {
            epoch: Instant::now(),
            mouse_x: AtomicI64::new(500),
            mouse_y: AtomicI64::new(500),
            alt_pressed: AtomicBool::new(false),
            shift_pressed: AtomicBool::new(false),
            esc_is_down: AtomicBool::new(false),
            esc_press_seq: AtomicU64::new(0),
            esc_hold_fired: AtomicBool::new(false),
            editing_mode: AtomicBool::new(false),
            radial_visible: AtomicBool::new(false),
            settings_visible: AtomicBool::new(false),
            trigger_mode: AtomicU8::new(0),
            esc_closes_plugin: AtomicBool::new(true),
            close_all_mode: AtomicU8::new(0),
            sync_with_ableton: AtomicBool::new(true),
            mid_down_active: AtomicBool::new(false),
            mid_down_x: AtomicI64::new(0),
            mid_down_y: AtomicI64::new(0),
            mid_down_ms: AtomicU64::new(0),
            right_down_active: AtomicBool::new(false),
            right_down_x: AtomicI64::new(0),
            right_down_y: AtomicI64::new(0),
            right_down_ms: AtomicU64::new(0),
        };
        s.sync_from_config(cfg);
        s
    }

    fn sync_from_config(&self, cfg: &AppConfig) {
        let tm = if cfg.trigger == "alt_right_click" { 1 } else { 0 };
        self.trigger_mode.store(tm, Ordering::Relaxed);
        self.esc_closes_plugin
            .store(cfg.esc_closes_plugin, Ordering::Relaxed);
        let cam = match cfg.close_all_shortcut.as_str() {
            "hold_esc" => 1,
            "disabled" => 2,
            _ => 0,
        };
        self.close_all_mode.store(cam, Ordering::Relaxed);
        self.sync_with_ableton.store(cfg.sync_with_ableton, Ordering::Relaxed);
    }

    fn elapsed_ms(&self) -> u64 {
        self.epoch.elapsed().as_millis() as u64
    }
}

#[derive(Default)]
struct MruState {
    stack: Vec<usize>,
    recently_closed: HashMap<usize, Instant>,
    last_close_action: Option<Instant>,
}

struct AppState {
    config: Mutex<AppConfig>,
    catalog_cache: Mutex<Option<(Instant, Vec<CatalogItem>)>>,
    radial_bounds: Arc<Mutex<Option<(i32, i32, u32, u32)>>>,
    atomics: Arc<HookAtomics>,
    mru: Arc<Mutex<MruState>>,
    _instance_guard: TcpListener,
}

enum HookAction {
    ToggleRadial { x: f64, y: f64 },
    EscPressed { shift: bool, seq: u64 },
    EscReleased { hold_fired: bool },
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

fn normalize_config(cfg: &mut AppConfig) {
    cfg.items.truncate(MAX_ITEMS);
    for item in &mut cfg.items {
        if item.result_index == 0 {
            item.result_index = 1;
        }
    }
    if cfg.load_mode != "bridge" && cfg.load_mode != "macro" {
        cfg.load_mode = "bridge".to_string();
    }
    if cfg.close_all_shortcut != "shift_esc"
        && cfg.close_all_shortcut != "hold_esc"
        && cfg.close_all_shortcut != "disabled"
    {
        cfg.close_all_shortcut = "shift_esc".to_string();
    }
    cfg.search_delay_ms = cfg.search_delay_ms.clamp(120, 1000);
}

fn load_or_create_config() -> (AppConfig, bool) {
    let path = config_path();
    if let Ok(content) = fs::read_to_string(&path) {
        if let Ok(mut cfg) = serde_json::from_str::<AppConfig>(&content) {
            normalize_config(&mut cfg);
            return (cfg, false);
        }
    }
    let default_cfg = AppConfig::default();
    let _ = save_config_to_disk(&default_cfg);
    (default_cfg, true)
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

fn sync_bridge_meta(cfg: &AppConfig) {
    if let Some(script_path) = bridge_script_target_path(cfg.ableton_user_library.as_deref()) {
        if let Some(dir) = script_path.parent() {
            if dir.exists() {
                if let Ok(exe) = std::env::current_exe() {
                    let meta = serde_json::json!({
                        "exe_path": exe.to_string_lossy().to_string(),
                        "sync_with_ableton": cfg.sync_with_ableton,
                    });
                    if let Ok(text) = serde_json::to_string_pretty(&meta) {
                        let _ = fs::write(dir.join("bridge_meta.json"), text);
                    }
                }
            }
        }
    }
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
    match bridge_udp_request(&ping_payload, 260) {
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
    uri: Option<&str>,
    result_index: u32,
    load_mode: &str,
    fallback_to_macro: bool,
    delay_ms: u64,
) {
    if load_mode == "bridge" {
        let payload = serde_json::json!({
            "cmd": "load",
            "uri": uri.unwrap_or(""),
            "query": query,
            "label": label.unwrap_or(query),
            "dev_id": dev_id.unwrap_or(""),
            "vendor": vendor.unwrap_or(""),
            "result_index": result_index,
        });

        match bridge_udp_request(&payload, 1400) {
            Ok(resp) if resp.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) => {
                focus_ableton_main_window();
                return;
            }
            _ => {
                if !fallback_to_macro {
                    return;
                }
            }
        }
    }

    if !query.is_empty() {
        trigger_ableton_browser_load(query, delay_ms, result_index);
    }
}

// =========================================================================
// OS-Specific Window Detection, MRU Stack & Fallback Keyboard Input
// =========================================================================

#[cfg(windows)]
fn is_ableton_running() -> bool {
    use std::mem::{size_of, zeroed};
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE || snap.is_null() {
            return false;
        }
        let mut entry: PROCESSENTRY32W = zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut found = false;

        if Process32FirstW(snap, &mut entry) != 0 {
            loop {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let name = String::from_utf16_lossy(&entry.szExeFile[..len]).to_lowercase();
                if name.starts_with("ableton live") && name.ends_with(".exe") {
                    found = true;
                    break;
                }
                if Process32NextW(snap, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
        found
    }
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
fn is_shift_physically_down() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_SHIFT};
    unsafe { (GetAsyncKeyState(VK_SHIFT as i32) as u16 & 0x8000) != 0 }
}

#[cfg(windows)]
fn is_ableton_modal_dialog_focused() -> bool {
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
        if class_name == "#32770" {
            return true;
        }

        let mut title_buf = [0u16; 256];
        let tlen = GetWindowTextW(hwnd, title_buf.as_mut_ptr(), title_buf.len() as i32);
        let title = String::from_utf16_lossy(&title_buf[..tlen as usize]);
        let tl = title.trim().to_lowercase();
        matches!(
            tl.as_str(),
            "preferences"
                | "options"
                | "export audio/video"
                | "about ableton live"
                | "ableton live"
        )
    }
}

#[cfg(windows)]
fn is_ableton_plugin_hwnd(hwnd: windows_sys::Win32::Foundation::HWND, ableton_pid: u32) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetWindowLongW, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
        GWL_STYLE, WS_CAPTION, WS_CHILD,
    };
    unsafe {
        if hwnd.is_null() || IsWindowVisible(hwnd) == 0 {
            return false;
        }
        let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
        if (style & WS_CHILD) != 0 {
            return false;
        }

        let mut class_buf = [0u16; 256];
        let clen = GetClassNameW(hwnd, class_buf.as_mut_ptr(), class_buf.len() as i32);
        let class_name = String::from_utf16_lossy(&class_buf[..clen as usize]);

        let mut title_buf = [0u16; 256];
        let tlen = GetWindowTextW(hwnd, title_buf.as_mut_ptr(), title_buf.len() as i32);
        let title = String::from_utf16_lossy(&title_buf[..tlen as usize]);
        let title_trimmed = title.trim();

        if title_trimmed.contains("Ableton Live") || class_name == "#32770" {
            return false;
        }
        if class_name.contains("Vst") {
            return true;
        }

        if ableton_pid != 0 {
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid == ableton_pid {
                let has_caption = (style & WS_CAPTION) == WS_CAPTION;
                if !has_caption || title_trimmed.is_empty() {
                    return false;
                }
                let cl = class_name.to_lowercase();
                if cl.starts_with("tooltips")
                    || cl.contains("ime")
                    || cl.contains("gdi+")
                    || cl == "ableton live window class"
                {
                    return false;
                }
                let tl = title_trimmed.to_lowercase();
                if matches!(
                    tl.as_str(),
                    "preferences"
                        | "options"
                        | "export audio/video"
                        | "about ableton live"
                        | "live"
                ) {
                    return false;
                }
                return true;
            }
        }
        false
    }
}

#[cfg(windows)]
fn enumerate_ableton_plugin_hwnds() -> (Vec<usize>, Option<usize>) {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetForegroundWindow, GetWindow, GetWindowTextW, GetWindowThreadProcessId,
        IsWindowVisible, GW_OWNER,
    };

    unsafe extern "system" fn find_pid_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        if IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        let mut buf = [0u16; 256];
        let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if len > 0 {
            let title = String::from_utf16_lossy(&buf[..len as usize]);
            if title.contains("Ableton Live") {
                let mut pid: u32 = 0;
                GetWindowThreadProcessId(hwnd, &mut pid);
                if pid != 0 {
                    *(lparam as *mut u32) = pid;
                    return 0;
                }
            }
        }
        1
    }

    struct CollectCtx {
        ableton_pid: u32,
        hwnds: Vec<usize>,
    }

    unsafe extern "system" fn collect_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam as *mut CollectCtx);
        if is_ableton_plugin_hwnd(hwnd, ctx.ableton_pid) {
            ctx.hwnds.push(hwnd as usize);
        }
        1
    }

    unsafe {
        let mut ableton_pid: u32 = 0;
        EnumWindows(Some(find_pid_cb), (&mut ableton_pid as *mut u32) as LPARAM);

        let mut ctx = CollectCtx {
            ableton_pid,
            hwnds: Vec::new(),
        };
        EnumWindows(Some(collect_cb), (&mut ctx as *mut CollectCtx) as LPARAM);

        let fg = GetForegroundWindow();
        let fg_plugin = if !fg.is_null() {
            let fg_id = fg as usize;
            if ctx.hwnds.contains(&fg_id) {
                Some(fg_id)
            } else {
                let owner = GetWindow(fg, GW_OWNER);
                let owner_id = owner as usize;
                if !owner.is_null() && ctx.hwnds.contains(&owner_id) {
                    Some(owner_id)
                } else {
                    None
                }
            }
        } else {
            None
        };

        (ctx.hwnds, fg_plugin)
    }
}

#[cfg(windows)]
fn apply_mru_snapshot(
    mru: &mut MruState,
    open_z_order: &[usize],
    fg_plugin: Option<usize>,
    allow_focus_promote: bool,
) {
    let now = Instant::now();
    mru.recently_closed
        .retain(|_, closed_at| now.duration_since(*closed_at) < Duration::from_millis(750));

    let open_set: HashSet<usize> = open_z_order
        .iter()
        .copied()
        .filter(|id| !mru.recently_closed.contains_key(id))
        .collect();

    mru.stack.retain(|id| open_set.contains(id));

    for &id in open_z_order.iter().rev() {
        if open_set.contains(&id) && !mru.stack.contains(&id) {
            mru.stack.push(id);
        }
    }

    let in_post_close_grace = mru
        .last_close_action
        .map(|t| now.duration_since(t) < Duration::from_millis(180))
        .unwrap_or(false);

    if allow_focus_promote && !in_post_close_grace {
        if let Some(fg_id) = fg_plugin {
            if open_set.contains(&fg_id) && mru.stack.last().copied() != Some(fg_id) {
                mru.stack.retain(|&id| id != fg_id);
                mru.stack.push(fg_id);
            }
        }
    }
}

#[cfg(windows)]
fn post_close_hwnd(hwnd_id: usize) {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{IsWindow, PostMessageW, WM_CLOSE};
    unsafe {
        let hwnd = hwnd_id as HWND;
        if !hwnd.is_null() && IsWindow(hwnd) != 0 {
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
        }
    }
}

#[cfg(windows)]
fn close_top_plugin_window_mru(mru_lock: &Arc<Mutex<MruState>>) -> bool {
    if !is_ableton_active() || is_ableton_modal_dialog_focused() {
        return false;
    }
    // Enumerate Win32 windows OUTSIDE any mutex lock!
    let (open_z, fg) = enumerate_ableton_plugin_hwnds();
    let target = {
        let mut mru = mru_lock.lock().unwrap();
        apply_mru_snapshot(&mut mru, &open_z, fg, true);
        if let Some(id) = mru.stack.pop() {
            let now = Instant::now();
            mru.recently_closed.insert(id, now);
            mru.last_close_action = Some(now);
            Some(id)
        } else {
            None
        }
    };
    if let Some(id) = target {
        post_close_hwnd(id);
        return true;
    }
    false
}

#[cfg(windows)]
fn close_all_plugin_windows(mru_lock: &Arc<Mutex<MruState>>) -> usize {
    if !is_ableton_active() || is_ableton_modal_dialog_focused() {
        return 0;
    }
    let (open_z, fg) = enumerate_ableton_plugin_hwnds();
    let targets: Vec<usize> = {
        let mut mru = mru_lock.lock().unwrap();
        apply_mru_snapshot(&mut mru, &open_z, fg, false);
        let list: Vec<usize> = mru.stack.drain(..).rev().collect();
        let now = Instant::now();
        for &id in &list {
            mru.recently_closed.insert(id, now);
        }
        if !list.is_empty() {
            mru.last_close_action = Some(now);
        }
        list
    };
    let count = targets.len();
    for id in targets {
        post_close_hwnd(id);
    }
    if count > 0 {
        focus_ableton_main_window();
    }
    count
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
fn is_ableton_running() -> bool {
    use std::process::Command;
    Command::new("pgrep")
        .args(["-x", "Live"])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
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
        return String::from_utf8_lossy(&out.stdout).trim().contains("Live");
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
fn is_shift_physically_down() -> bool {
    false
}

#[cfg(target_os = "macos")]
fn close_top_plugin_window_mru(_mru: &Arc<Mutex<MruState>>) -> bool {
    use std::process::Command;
    let script = r#"
    tell application "System Events"
        set frontApp to name of first application process whose frontmost is true
        if frontApp contains "Live" then
            tell process frontApp
                set idx to 0
                repeat with w in (every window)
                    set idx to idx + 1
                    set winTitle to ""
                    try
                        set winTitle to name of w
                    end try
                    if winTitle does not contain "Ableton Live" and winTitle is not "Settings" and winTitle is not "Preferences" and winTitle is not "" then
                        try
                            click (first button of w whose subrole is "AXCloseButton")
                            return "closed"
                        on error
                            if idx is 1 then
                                keystroke "w" using command down
                                return "closed"
                            end if
                        end try
                    end if
                end repeat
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
fn close_all_plugin_windows(_mru: &Arc<Mutex<MruState>>) -> usize {
    use std::process::Command;
    let script = r#"
    tell application "System Events"
        set frontApp to name of first application process whose frontmost is true
        set closedCount to 0
        if frontApp contains "Live" then
            tell process frontApp
                repeat with w in (every window)
                    set winTitle to ""
                    try
                        set winTitle to name of w
                    end try
                    if winTitle does not contain "Ableton Live" and winTitle is not "Settings" and winTitle is not "Preferences" and winTitle is not "" then
                        try
                            click (first button of w whose subrole is "AXCloseButton")
                            set closedCount to closedCount + 1
                        end try
                    end if
                end repeat
            end tell
        end if
        return closedCount as text
    end tell
    "#;
    if let Ok(out) = Command::new("osascript").args(["-e", script]).output() {
        return String::from_utf8_lossy(&out.stdout)
            .trim()
            .parse::<usize>()
            .unwrap_or(0);
    }
    0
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
fn is_ableton_running() -> bool {
    false
}
#[cfg(not(any(windows, target_os = "macos")))]
fn is_ableton_active() -> bool {
    true
}
#[cfg(not(any(windows, target_os = "macos")))]
fn focus_ableton_main_window() {}
#[cfg(not(any(windows, target_os = "macos")))]
fn is_shift_physically_down() -> bool {
    false
}
#[cfg(not(any(windows, target_os = "macos")))]
fn close_top_plugin_window_mru(_mru: &Arc<Mutex<MruState>>) -> bool {
    false
}
#[cfg(not(any(windows, target_os = "macos")))]
fn close_all_plugin_windows(_mru: &Arc<Mutex<MruState>>) -> usize {
    0
}
#[cfg(not(any(windows, target_os = "macos")))]
fn trigger_ableton_browser_load(_query: &str, _delay_ms: u64, _result_index: u32) {}

// =========================================================================
// Ableton DB + 7-Color Tags + Stock Catalog Builder (Cached in Memory)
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

fn normalize_vendor_name(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    for suffix in [
        ", Inc.", " Inc.", ", Inc", " Inc", ", LLC", " LLC", ", Ltd.", " Ltd.", ", Ltd", " Ltd",
        " GmbH & Co. KG", " GmbH", " Co., Ltd.", " Co.", " S.A.S.", " B.V.", " AB", " AG",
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
    if lower.contains("solid state logic") {
        return "Solid State Logic".to_string();
    }
    if lower.contains("plugin alliance") || lower.contains("brainworx") {
        return "Plugin Alliance".to_string();
    }
    s
}

fn find_ableton_plugins_db() -> Option<PathBuf> {
    let mut db_dirs: Vec<PathBuf> = Vec::new();
    #[cfg(windows)]
    if let Some(local) = dirs::data_local_dir() {
        db_dirs.push(local.join("Ableton").join("Live Database"));
    }
    #[cfg(target_os = "macos")]
    if let Some(home) = dirs::home_dir() {
        db_dirs.push(
            home.join("Library")
                .join("Application Support")
                .join("Ableton")
                .join("Live Database"),
        );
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
            for (dev_id, name, vendor_opt, enabled) in rows.flatten() {
                let clean_name = name.trim().to_string();
                if clean_name.is_empty() {
                    continue;
                }
                let raw_vendor = vendor_opt.unwrap_or_default().trim().to_string();
                let vendor = if raw_vendor.is_empty() {
                    "Plugin".to_string()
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

fn load_ableton_plugins_db() -> Vec<DbPluginRecord> {
    let db_path = match find_ableton_plugins_db() {
        Some(p) => p,
        None => return Vec::new(),
    };

    if let Ok(conn) = Connection::open_with_flags(
        &db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    ) {
        let _ = conn.busy_timeout(Duration::from_millis(300));
        let rows = read_rows_from_sqlite_conn(&conn);
        if !rows.is_empty() {
            return rows;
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
            return read_rows_from_sqlite_conn(&conn);
        }
    }

    Vec::new()
}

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

    candidates.into_iter().find(|p| p.exists())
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

fn classify_and_clean_ableton_file(raw_path: &str) -> Option<(String, String)> {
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
            if !clean.is_empty() {
                return Some((clean, kind.to_string()));
            }
        }
    }
    None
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

fn collect_user_library_presets(
    dir: &Path,
    depth: usize,
    seen: &mut HashSet<String>,
    name_colors: &HashMap<String, u8>,
    out: &mut Vec<CatalogItem>,
) {
    if depth == 0 || !dir.exists() || out.len() > 2500 {
        return;
    }
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            let fname = entry.file_name().to_string_lossy().to_string();
            let low = fname.to_lowercase();
            if p.is_dir() {
                if low.starts_with('.')
                    || matches!(
                        low.as_str(),
                        "samples"
                            | "clips"
                            | "projects"
                            | "backup"
                            | "ableton project info"
                            | "ableton folder info"
                            | "remote scripts"
                            | "grooves"
                            | "templates"
                    )
                {
                    continue;
                }
                collect_user_library_presets(&p, depth - 1, seen, name_colors, out);
            } else if p.is_file() {
                if let Some((clean, kind)) = classify_and_clean_ableton_file(&fname) {
                    if matches!(kind.as_str(), "Rack" | "Device" | "M4L" | "Preset") {
                        let key = format!("preset:{}", clean.to_lowercase());
                        if seen.insert(key) {
                            let c_idx = name_colors.get(&clean.to_lowercase()).copied();
                            out.push(CatalogItem {
                                name: clean.clone(),
                                search_query: clean,
                                sub: "User Library".to_string(),
                                kind,
                                vendor: None,
                                dev_id: None,
                                uri: None,
                                color_index: c_idx,
                                color_hex: c_idx.map(|c| ABLETON_COLOR_HEX[c as usize].to_string()),
                            });
                        }
                    }
                }
            }
        }
    }
}

fn build_local_catalog(custom_user_library: Option<&str>) -> Vec<CatalogItem> {
    let db_plugins = load_ableton_plugins_db();
    let user_lib = find_ableton_user_library(custom_user_library);

    let mut xmp_files = Vec::new();
    let mut seen_xmps = HashSet::new();
    if let Some(ref lib_path) = user_lib {
        find_ableton_folder_info_xmps(lib_path, 4, &mut xmp_files, &mut seen_xmps);
    }

    let mut dev_id_colors: HashMap<String, u8> = HashMap::new();
    let mut name_colors: HashMap<String, u8> = HashMap::new();
    let mut xmp_file_items: Vec<(String, String, u8)> = Vec::new();

    for xmp in &xmp_files {
        if let Ok(content) = fs::read_to_string(xmp) {
            let resource = extract_tag_value(&content, "ablFR:resource").unwrap_or_default();
            if resource.eq_ignore_ascii_case("plugin") || content.contains("<ablFR:deviceId>") {
                if let Some(dev_id) = extract_tag_value(&content, "ablFR:deviceId") {
                    let colors = extract_colors_from_block(&content);
                    if let Some(&first_c) = colors.first() {
                        dev_id_colors
                            .entry(dev_id.to_lowercase())
                            .or_insert(first_c);
                    }
                }
                continue;
            }
            if content.contains("<ablFR:items>") {
                for block in extract_top_level_rdf_li_blocks(&content) {
                    if let Some(raw_path) = extract_tag_value(block, "ablFR:filePath") {
                        let colors = extract_colors_from_block(block);
                        if let Some(&first_c) = colors.first() {
                            if let Some((clean, kind)) = classify_and_clean_ableton_file(&raw_path) {
                                name_colors
                                    .entry(clean.to_lowercase())
                                    .or_insert(first_c);
                                xmp_file_items.push((clean, kind, first_c));
                            }
                        }
                    }
                }
            }
        }
    }

    let mut out: Vec<CatalogItem> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    // 1. Ableton Live-plugins-1.db plugins
    if !db_plugins.is_empty() {
        let has_any_enabled = db_plugins.iter().any(|p| p.enabled);
        let mut by_key: HashMap<String, usize> = HashMap::new();

        for rec in &db_plugins {
            if has_any_enabled && !rec.enabled {
                continue;
            }
            let dev_key = rec.dev_identifier.to_lowercase();
            let name_key = format!("plugin:{}::{}", rec.vendor.to_lowercase(), rec.name.to_lowercase());
            let c_idx = dev_id_colors
                .get(&dev_key)
                .copied()
                .or_else(|| name_colors.get(&rec.name.to_lowercase()).copied());

            let item = CatalogItem {
                name: rec.name.clone(),
                search_query: rec.name.clone(),
                sub: rec.vendor.clone(),
                kind: rec.format.clone(),
                vendor: Some(rec.vendor.clone()),
                dev_id: Some(rec.dev_identifier.clone()),
                uri: None,
                color_index: c_idx,
                color_hex: c_idx.map(|c| ABLETON_COLOR_HEX[c as usize].to_string()),
            };

            if let Some(&idx) = by_key.get(&name_key) {
                if item.kind.starts_with("VST3") && !out[idx].kind.starts_with("VST3") {
                    out[idx] = item;
                } else if out[idx].color_index.is_none() && item.color_index.is_some() {
                    out[idx].color_index = item.color_index;
                    out[idx].color_hex = item.color_hex;
                }
            } else {
                by_key.insert(name_key, out.len());
                seen.insert(format!("name:{}", rec.name.to_lowercase()));
                out.push(item);
            }
        }
    }

    // 2. XMP tagged racks/presets/devices
    for (clean, kind, c_idx) in xmp_file_items {
        let key = format!("preset:{}", clean.to_lowercase());
        if seen.insert(key) {
            out.push(CatalogItem {
                name: clean.clone(),
                search_query: clean,
                sub: "User Library".to_string(),
                kind,
                vendor: None,
                dev_id: None,
                uri: None,
                color_index: Some(c_idx),
                color_hex: Some(ABLETON_COLOR_HEX[c_idx as usize].to_string()),
            });
        }
    }

    // 3. Ableton stock devices
    for &(name, kind) in STOCK_DEVICES {
        let low = name.to_lowercase();
        let c_idx = name_colors.get(&low).copied();
        if seen.insert(format!("stock:{}", low)) {
            out.push(CatalogItem {
                name: name.to_string(),
                search_query: name.to_string(),
                sub: "Ableton".to_string(),
                kind: kind.to_string(),
                vendor: Some("Ableton".to_string()),
                dev_id: None,
                uri: None,
                color_index: c_idx,
                color_hex: c_idx.map(|c| ABLETON_COLOR_HEX[c as usize].to_string()),
            });
        }
    }

    // 4. User Library racks / presets / M4L
    if let Some(ref lib_path) = user_lib {
        collect_user_library_presets(lib_path, 4, &mut seen, &name_colors, &mut out);
    }

    out.sort_by(|a, b| {
        b.color_index
            .is_some()
            .cmp(&a.color_index.is_some())
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    out
}

// =========================================================================
// Window Control Helpers
// =========================================================================

fn open_settings_window(app: &AppHandle, atomics: &HookAtomics) {
    if let Some(rad) = app.get_webview_window("radial") {
        let _ = rad.hide();
        atomics.radial_visible.store(false, Ordering::Relaxed);
        atomics.editing_mode.store(false, Ordering::Relaxed);
    }
    if let Some(win) = app.get_webview_window("settings") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
        atomics.settings_visible.store(true, Ordering::Relaxed);
    }
}

fn hide_radial_window(app: &AppHandle, atomics: &HookAtomics) {
    atomics.radial_visible.store(false, Ordering::Relaxed);
    atomics.editing_mode.store(false, Ordering::Relaxed);
    if let Some(win) = app.get_webview_window("radial") {
        let _ = win.hide();
    }
}

fn find_monitor_for_cursor(
    win: &tauri::WebviewWindow,
    x: f64,
    y: f64,
) -> Option<(i32, i32, u32, u32, f64)> {
    if let Ok(monitors) = win.available_monitors() {
        for m in &monitors {
            let pos = m.position();
            let size = m.size();
            let scale = m.scale_factor();
            #[cfg(target_os = "macos")]
            {
                let mx = pos.x as f64 / scale;
                let my = pos.y as f64 / scale;
                let mw = size.width as f64 / scale;
                let mh = size.height as f64 / scale;
                if x >= mx && x < mx + mw && y >= my && y < my + mh {
                    return Some((pos.x, pos.y, size.width, size.height, scale));
                }
            }
            #[cfg(not(target_os = "macos"))]
            {
                let mx = pos.x as f64;
                let my = pos.y as f64;
                let mw = size.width as f64;
                let mh = size.height as f64;
                if x >= mx && x < mx + mw && y >= my && y < my + mh {
                    return Some((pos.x, pos.y, size.width, size.height, scale));
                }
            }
        }
    }
    let fallback = win
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| win.primary_monitor().ok().flatten());
    fallback.map(|m| {
        let pos = m.position();
        let size = m.size();
        (pos.x, pos.y, size.width, size.height, m.scale_factor())
    })
}

fn show_radial_at_cursor(
    app: &AppHandle,
    atomics: &HookAtomics,
    radial_bounds: &Mutex<Option<(i32, i32, u32, u32)>>,
    x: f64,
    y: f64,
) {
    if let Some(win) = app.get_webview_window("radial") {
        atomics.editing_mode.store(false, Ordering::Relaxed);

        let (win_w, win_h, cx, cy) =
            if let Some((mx, my, mw, mh, scale)) = find_monitor_for_cursor(&win, x, y) {
                // Keep 1px shorter on Windows so DWM never activates exclusive fullscreen (black bg)
                #[cfg(windows)]
                let mh_safe = mh.saturating_sub(1).max(1);
                #[cfg(not(windows))]
                let mh_safe = mh;

                let desired = (mx, my, mw, mh_safe);
                let mut bounds_guard = radial_bounds.lock().unwrap();
                if *bounds_guard != Some(desired) {
                    #[cfg(target_os = "macos")]
                    {
                        let _ = win.set_position(tauri::LogicalPosition::new(
                            mx as f64 / scale,
                            my as f64 / scale,
                        ));
                        let _ = win.set_size(tauri::LogicalSize::new(
                            mw as f64 / scale,
                            mh_safe as f64 / scale,
                        ));
                    }
                    #[cfg(not(target_os = "macos"))]
                    {
                        let _ = win.set_position(tauri::PhysicalPosition::new(mx, my));
                        let _ = win.set_size(tauri::PhysicalSize::new(mw, mh_safe));
                    }
                    *bounds_guard = Some(desired);
                }
                drop(bounds_guard);

                let lw = mw as f64 / scale;
                let lh = mh_safe as f64 / scale;
                #[cfg(target_os = "macos")]
                let (lcx, lcy) = (x - (mx as f64 / scale), y - (my as f64 / scale));
                #[cfg(not(target_os = "macos"))]
                let (lcx, lcy) = ((x - mx as f64) / scale, (y - my as f64) / scale);

                (lw, lh, lcx, lcy)
            } else {
                // Fallback to compact 600x620 at cursor if monitor info is unavailable
                *radial_bounds.lock().unwrap() = None;
                let _ = win.set_size(tauri::LogicalSize::new(LAYOUT_WIN_W, LAYOUT_WIN_H));
                #[cfg(target_os = "macos")]
                let _ = win.set_position(tauri::LogicalPosition::new(
                    x - LAYOUT_CENTER_X,
                    y - LAYOUT_CENTER_Y,
                ));
                #[cfg(not(target_os = "macos"))]
                {
                    let scale = win.scale_factor().unwrap_or(1.0);
                    let _ = win.set_position(tauri::PhysicalPosition::new(
                        (x - LAYOUT_CENTER_X * scale) as i32,
                        (y - LAYOUT_CENTER_Y * scale) as i32,
                    ));
                }
                (LAYOUT_WIN_W, LAYOUT_WIN_H, LAYOUT_CENTER_X, LAYOUT_CENTER_Y)
            };

        let _ = app.emit(
            "radial-opened",
            serde_json::json!({
                "edit": false,
                "cx": cx,
                "cy": cy,
                "winW": win_w,
                "winH": win_h,
            }),
        );
        let _ = win.show();
        let _ = win.set_focus();
        atomics.radial_visible.store(true, Ordering::Relaxed);
    }
}

fn show_radial_layout_mode(
    app: &AppHandle,
    atomics: &HookAtomics,
    radial_bounds: &Mutex<Option<(i32, i32, u32, u32)>>,
) {
    if let Some(set_win) = app.get_webview_window("settings") {
        let _ = set_win.hide();
        atomics.settings_visible.store(false, Ordering::Relaxed);
    }
    if let Some(win) = app.get_webview_window("radial") {
        atomics.editing_mode.store(true, Ordering::Relaxed);
        *radial_bounds.lock().unwrap() = None;
        let _ = win.set_size(tauri::LogicalSize::new(LAYOUT_WIN_W, LAYOUT_WIN_H));
        let _ = win.center();
        let _ = app.emit(
            "radial-opened",
            serde_json::json!({
                "edit": true,
                "cx": LAYOUT_CENTER_X,
                "cy": LAYOUT_CENTER_Y,
                "winW": LAYOUT_WIN_W,
                "winH": LAYOUT_WIN_H,
            }),
        );
        let _ = win.show();
        let _ = win.set_focus();
        atomics.radial_visible.store(true, Ordering::Relaxed);
    }
}

// =========================================================================
// Tauri Commands (All blocking/network calls are async spawn_blocking!)
// =========================================================================

#[tauri::command]
fn get_config(state: tauri::State<'_, Arc<AppState>>) -> AppConfig {
    state.config.lock().unwrap().clone()
}

#[tauri::command]
fn save_config(
    app: AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    mut new_config: AppConfig,
) -> Result<AppConfig, String> {
    if new_config.items.len() > MAX_ITEMS {
        return Err(format!("최대 {}개", MAX_ITEMS));
    }
    normalize_config(&mut new_config);
    save_config_to_disk(&new_config)?;
    {
        let mut cfg = state.config.lock().unwrap();
        *cfg = new_config.clone();
    }
    state.atomics.sync_from_config(&new_config);
    sync_bridge_meta(&new_config);
    *state.catalog_cache.lock().unwrap() = None;
    let _ = app.emit("config-updated", new_config.clone());
    Ok(new_config)
}

#[tauri::command]
fn set_editing_mode(
    app: AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    editing: bool,
) {
    state.atomics.editing_mode.store(editing, Ordering::Relaxed);
    if editing {
        *state.radial_bounds.lock().unwrap() = None;
        if let Some(win) = app.get_webview_window("radial") {
            let _ = win.set_size(tauri::LogicalSize::new(LAYOUT_WIN_W, LAYOUT_WIN_H));
            let _ = win.center();
            let _ = win.set_focus();
        }
    }
}

#[tauri::command]
fn hide_menu(app: AppHandle, state: tauri::State<'_, Arc<AppState>>) {
    hide_radial_window(&app, &state.atomics);
}

#[tauri::command]
fn hide_settings(app: AppHandle, state: tauri::State<'_, Arc<AppState>>) {
    state.atomics.settings_visible.store(false, Ordering::Relaxed);
    if let Some(win) = app.get_webview_window("settings") {
        let _ = win.hide();
    }
}

#[tauri::command]
fn open_settings(app: AppHandle, state: tauri::State<'_, Arc<AppState>>) {
    open_settings_window(&app, &state.atomics);
}

#[tauri::command]
fn open_layout_mode(app: AppHandle, state: tauri::State<'_, Arc<AppState>>) {
    show_radial_layout_mode(&app, &state.atomics, &state.radial_bounds);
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
async fn get_bridge_status(state: tauri::State<'_, Arc<AppState>>) -> Result<BridgeStatus, String> {
    let custom_lib = state.config.lock().unwrap().ableton_user_library.clone();
    tauri::async_runtime::spawn_blocking(move || compute_bridge_status(custom_lib.as_deref()))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn install_ableton_bridge(
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<BridgeStatus, String> {
    let cfg_snapshot = state.config.lock().unwrap().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let custom_lib = cfg_snapshot.ableton_user_library.as_deref();
        let target = bridge_script_target_path(custom_lib)
            .ok_or_else(|| "User Library 경로를 찾을 수 없습니다.".to_string())?;
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        fs::write(&target, BRIDGE_SCRIPT_PY).map_err(|e| e.to_string())?;
        sync_bridge_meta(&cfg_snapshot);
        Ok(compute_bridge_status(custom_lib))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn split_drum_rack(
    app: AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<ActionResult, String> {
    let atomics = Arc::clone(&state.atomics);
    let res = tauri::async_runtime::spawn_blocking(move || {
        match bridge_udp_request(&serde_json::json!({ "cmd": "split_drum_rack" }), 12000) {
            Ok(resp) => {
                let ok = resp.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
                if ok {
                    let count = resp.get("count").and_then(|v| v.as_u64()).unwrap_or(0);
                    ActionResult {
                        ok: true,
                        message: format!("{}개 트랙 분리 완료", count),
                    }
                } else {
                    let msg = resp
                        .get("message")
                        .and_then(|v| v.as_str())
                        .unwrap_or("드럼 랙을 분리할 수 없습니다.");
                    ActionResult {
                        ok: false,
                        message: msg.to_string(),
                    }
                }
            }
            Err(_) => ActionResult {
                ok: false,
                message: "Ableton 브릿지 미연결".to_string(),
            },
        }
    })
    .await
    .map_err(|e| e.to_string())?;

    if res.ok {
        hide_radial_window(&app, &atomics);
        focus_ableton_main_window();
    }
    Ok(res)
}

#[tauri::command]
async fn refresh_bridge_cache() -> Result<u64, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let resp = bridge_udp_request(&serde_json::json!({ "cmd": "refresh_cache" }), 2500)?;
        if resp.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) {
            Ok(resp.get("count").and_then(|v| v.as_u64()).unwrap_or(0))
        } else {
            Err("캐시 갱신 실패".to_string())
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn search_catalog(
    state: tauri::State<'_, Arc<AppState>>,
    query: String,
    color_index: Option<u8>,
) -> Result<Vec<CatalogItem>, String> {
    let state_arc = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || {
        // 1. Get or build local catalog (cached 120s)
        let local_items = {
            let mut cache = state_arc.catalog_cache.lock().unwrap();
            let valid = cache
                .as_ref()
                .map(|(t, _)| t.elapsed() < Duration::from_secs(120))
                .unwrap_or(false);
            if valid {
                cache.as_ref().unwrap().1.clone()
            } else {
                drop(cache);
                let custom_lib = state_arc.config.lock().unwrap().ableton_user_library.clone();
                let built = build_local_catalog(custom_lib.as_deref());
                *state_arc.catalog_cache.lock().unwrap() = Some((Instant::now(), built.clone()));
                built
            }
        };

        let q_low = query.trim().to_lowercase();
        let tokens: Vec<&str> = q_low.split_whitespace().collect();

        let mut results: Vec<(i32, CatalogItem)> = Vec::new();
        let mut seen_names: HashSet<String> = HashSet::new();

        for item in &local_items {
            if let Some(ci) = color_index {
                if item.color_index != Some(ci) {
                    continue;
                }
            }
            let n_low = item.name.to_lowercase();
            let s_low = item.sub.to_lowercase();
            let k_low = item.kind.to_lowercase();

            let score = if q_low.is_empty() {
                if item.color_index.is_some() { 500 } else { 100 }
            } else if n_low == q_low {
                1000
            } else if n_low.starts_with(&q_low) {
                700
            } else if n_low.contains(&q_low) {
                450
            } else if s_low.contains(&q_low) {
                300
            } else if tokens.len() >= 2
                && tokens
                    .iter()
                    .all(|t| n_low.contains(t) || s_low.contains(t) || k_low.contains(t))
            {
                280
            } else {
                continue;
            };

            seen_names.insert(n_low);
            results.push((score, item.clone()));
        }

        // 2. If user typed a query (and not filtering by a specific color tag), also query live BBB_Bridge
        if !q_low.is_empty() && color_index.is_none() {
            if let Ok(resp) = bridge_udp_request(
                &serde_json::json!({ "cmd": "search", "query": query.trim(), "limit": 24 }),
                260,
            ) {
                if let Some(arr) = resp.get("items").and_then(|v| v.as_array()) {
                    for entry in arr {
                        let name = match entry.get("name").and_then(|v| v.as_str()) {
                            Some(n) if !n.trim().is_empty() => n.trim().to_string(),
                            _ => continue,
                        };
                        let uri = entry
                            .get("uri")
                            .and_then(|v| v.as_str())
                            .map(|s| s.to_string());
                        let root = entry
                            .get("root")
                            .and_then(|v| v.as_str())
                            .unwrap_or("Live");
                        let sub = entry
                            .get("sub")
                            .and_then(|v| v.as_str())
                            .unwrap_or(root)
                            .to_string();

                        let n_low = name.to_lowercase();
                        // Enrich existing local match with exact Ableton URI if found
                        if let Some((_, existing)) =
                            results.iter_mut().find(|(_, it)| it.name.to_lowercase() == n_low)
                        {
                            if existing.uri.is_none() {
                                existing.uri = uri;
                            }
                            continue;
                        }
                        if seen_names.insert(n_low.clone()) {
                            let sc = if n_low == q_low {
                                980
                            } else if n_low.starts_with(&q_low) {
                                680
                            } else {
                                410
                            };
                            let kind = match root {
                                "plugins" => "Plugin",
                                "audio_effects" => "Audio Effect",
                                "instruments" => "Instrument",
                                "midi_effects" => "MIDI Effect",
                                "max_for_live" => "M4L",
                                "user_library" => "Preset",
                                _ => "Live",
                            }
                            .to_string();
                            results.push((
                                sc,
                                CatalogItem {
                                    name: name.clone(),
                                    search_query: name,
                                    sub,
                                    kind,
                                    vendor: None,
                                    dev_id: None,
                                    uri,
                                    color_index: None,
                                    color_hex: None,
                                },
                            ));
                        }
                    }
                }
            }
        }

        results.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| a.1.name.len().cmp(&b.1.name.len()))
                .then_with(|| a.1.name.to_lowercase().cmp(&b.1.name.to_lowercase()))
        });
        results.into_iter().take(40).map(|(_, it)| it).collect()
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
fn load_plugin(
    app: AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    query: String,
    label: Option<String>,
    dev_id: Option<String>,
    vendor: Option<String>,
    uri: Option<String>,
    result_index: Option<u32>,
) {
    let (delay, load_mode, fallback) = {
        let cfg = state.config.lock().unwrap();
        (
            cfg.search_delay_ms,
            cfg.load_mode.clone(),
            cfg.fallback_to_macro,
        )
    };
    let idx = result_index.unwrap_or(1).clamp(1, 15);

    hide_radial_window(&app, &state.atomics);

    thread::spawn(move || {
        execute_plugin_load(
            &query,
            label.as_deref(),
            dev_id.as_deref(),
            vendor.as_deref(),
            uri.as_deref(),
            idx,
            &load_mode,
            fallback,
            delay,
        );
    });
}

// =========================================================================
// Main Entry & Lock-Free Event Pipeline
// =========================================================================

pub fn run() {
    // Single-instance guard so Ableton auto-launch never creates duplicate processes
    let instance_guard = match TcpListener::bind(INSTANCE_LOCK_ADDR) {
        Ok(l) => l,
        Err(_) => return,
    };

    let launched_from_ableton = std::env::args().any(|a| a == "--from-ableton");
    let (initial_config, is_first_run) = load_or_create_config();
    sync_bridge_meta(&initial_config);

    let bridge_installed_at_start =
        bridge_script_target_path(initial_config.ableton_user_library.as_deref())
            .map(|p| p.exists())
            .unwrap_or(false);
    let open_settings_on_start =
        !launched_from_ableton && (is_first_run || !bridge_installed_at_start);
    let open_layout_on_start =
        !launched_from_ableton && !open_settings_on_start && initial_config.items.is_empty();

    let atomics = Arc::new(HookAtomics::new(&initial_config));
    let mru = Arc::new(Mutex::new(MruState::default()));
    let radial_bounds = Arc::new(Mutex::new(None));

    let state = Arc::new(AppState {
        config: Mutex::new(initial_config),
        catalog_cache: Mutex::new(None),
        radial_bounds: Arc::clone(&radial_bounds),
        atomics: Arc::clone(&atomics),
        mru: Arc::clone(&mru),
        _instance_guard: instance_guard,
    });

    let state_for_win = Arc::clone(&state);
    let state_for_setup = Arc::clone(&state);

    tauri::Builder::default()
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            get_config,
            save_config,
            set_editing_mode,
            get_bridge_status,
            install_ableton_bridge,
            refresh_bridge_cache,
            split_drum_rack,
            search_catalog,
            hide_menu,
            hide_settings,
            open_settings,
            open_layout_mode,
            open_config_dir,
            load_plugin
        ])
        .on_window_event(move |window, event| {
            let label = window.label();
            if label == "settings" {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    state_for_win
                        .atomics
                        .settings_visible
                        .store(false, Ordering::Relaxed);
                    let _ = window.hide();
                }
            } else if label == "radial" {
                if let WindowEvent::DragDrop(DragDropEvent::Drop { paths, .. }) = event {
                    if state_for_win.atomics.editing_mode.load(Ordering::Relaxed) {
                        let dropped: Vec<(String, String)> = paths
                            .iter()
                            .filter_map(|p| {
                                classify_and_clean_ableton_file(&p.to_string_lossy())
                            })
                            .collect();
                        if !dropped.is_empty() {
                            let _ = window.emit("files-dropped", dropped);
                        }
                    }
                }
            }
        })
        .setup(move |app| {
            let layout_i =
                MenuItem::with_id(app, "layout", "배치 모드", true, None::<&str>)?;
            let settings_i =
                MenuItem::with_id(app, "settings", "설정", true, None::<&str>)?;
            let folder_i =
                MenuItem::with_id(app, "folder", "설정 폴더", true, None::<&str>)?;
            let sep = PredefinedMenuItem::separator(app)?;
            let quit_i = MenuItem::with_id(app, "quit", "종료", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&layout_i, &settings_i, &folder_i, &sep, &quit_i])?;

            let tray_icon = Image::from_bytes(include_bytes!("../icons/tray.png"))
                .expect("failed to load BBB tray icon");

            let atomics_tray_click = Arc::clone(&state_for_setup.atomics);
            let bounds_tray_click = Arc::clone(&state_for_setup.radial_bounds);
            let atomics_tray_menu = Arc::clone(&state_for_setup.atomics);
            let bounds_tray_menu = Arc::clone(&state_for_setup.radial_bounds);

            let _tray = TrayIconBuilder::with_id("bbb-tray")
                .icon(tray_icon)
                .menu(&menu)
                .tooltip("BBB Extension")
                .show_menu_on_left_click(false)
                .on_tray_icon_event(move |tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        show_radial_layout_mode(tray.app_handle(), &atomics_tray_click, &bounds_tray_click);
                    }
                })
                .on_menu_event(move |app, event| match event.id.as_ref() {
                    "layout" => show_radial_layout_mode(app, &atomics_tray_menu, &bounds_tray_menu),
                    "settings" => open_settings_window(app, &atomics_tray_menu),
                    "folder" => open_config_dir(),
                    "quit" => app.exit(0),
                    _ => {}
                })
                .build(app)?;

            if open_settings_on_start {
                open_settings_window(app.handle(), &state_for_setup.atomics);
            } else if open_layout_on_start {
                show_radial_layout_mode(app.handle(), &state_for_setup.atomics, &state_for_setup.radial_bounds);
            }

            // 0. Ableton Live process watchdog (auto-exit when Ableton closes)
            {
                let app_watchdog = app.handle().clone();
                let atomics_watchdog = Arc::clone(&state_for_setup.atomics);
                thread::spawn(move || {
                    let mut saw_ableton = launched_from_ableton;
                    let mut absent_ticks: u8 = 0;
                    loop {
                        thread::sleep(Duration::from_millis(1500));
                        let running = is_ableton_running();
                        if running {
                            saw_ableton = true;
                            absent_ticks = 0;
                        } else if saw_ableton
                            && atomics_watchdog.sync_with_ableton.load(Ordering::Relaxed)
                        {
                            let busy = atomics_watchdog.settings_visible.load(Ordering::Relaxed)
                                || atomics_watchdog.editing_mode.load(Ordering::Relaxed);
                            if !busy {
                                absent_ticks = absent_ticks.saturating_add(1);
                                if absent_ticks >= 2 {
                                    app_watchdog.exit(0);
                                    break;
                                }
                            } else {
                                absent_ticks = 0;
                            }
                        }
                    }
                });
            }

            // 1. Background MRU plugin tracker (Windows): EnumWindows runs OUTSIDE all locks
            #[cfg(windows)]
            {
                let mru_arc = Arc::clone(&state_for_setup.mru);
                let atomics_mru = Arc::clone(&state_for_setup.atomics);
                thread::spawn(move || loop {
                    let enabled = atomics_mru.esc_closes_plugin.load(Ordering::Relaxed)
                        || atomics_mru.close_all_mode.load(Ordering::Relaxed) != 2;
                    if enabled && is_ableton_active() {
                        let (open_z, fg) = enumerate_ableton_plugin_hwnds();
                        let mut mru = mru_arc.lock().unwrap();
                        apply_mru_snapshot(&mut mru, &open_z, fg, true);
                    }
                    thread::sleep(Duration::from_millis(150));
                });
            }

            // 2. Action Worker Thread (handles OS window actions completely off the hook thread!)
            let (tx, rx) = mpsc::channel::<HookAction>();
            let app_worker = app.handle().clone();
            let atomics_worker = Arc::clone(&state_for_setup.atomics);
            let bounds_worker = Arc::clone(&state_for_setup.radial_bounds);
            let mru_worker = Arc::clone(&state_for_setup.mru);

            thread::spawn(move || {
                while let Ok(action) = rx.recv() {
                    match action {
                        HookAction::ToggleRadial { x, y } => {
                            if atomics_worker.radial_visible.load(Ordering::Relaxed) {
                                hide_radial_window(&app_worker, &atomics_worker);
                            } else if is_ableton_active() {
                                thread::sleep(Duration::from_millis(20));
                                show_radial_at_cursor(&app_worker, &atomics_worker, &bounds_worker, x, y);
                            }
                        }
                        HookAction::EscPressed { shift, seq } => {
                            if atomics_worker.radial_visible.load(Ordering::Relaxed) {
                                if atomics_worker.editing_mode.load(Ordering::Relaxed) {
                                    // Let WebView handle Esc in Layout Mode (cancel drag/search first)
                                    let _ = app_worker.emit("radial-esc", ());
                                } else {
                                    hide_radial_window(&app_worker, &atomics_worker);
                                }
                                atomics_worker.esc_hold_fired.store(true, Ordering::Relaxed);
                                continue;
                            }
                            if atomics_worker.settings_visible.load(Ordering::Relaxed) {
                                if let Some(win) = app_worker.get_webview_window("settings") {
                                    if win.is_focused().unwrap_or(false) {
                                        let _ = win.hide();
                                        atomics_worker
                                            .settings_visible
                                            .store(false, Ordering::Relaxed);
                                        atomics_worker
                                            .esc_hold_fired
                                            .store(true, Ordering::Relaxed);
                                        continue;
                                    }
                                }
                            }

                            let cam = atomics_worker.close_all_mode.load(Ordering::Relaxed);
                            let esc_on = atomics_worker.esc_closes_plugin.load(Ordering::Relaxed);
                            let shift_now = shift || is_shift_physically_down();

                            if cam == 0 && shift_now {
                                atomics_worker.esc_hold_fired.store(true, Ordering::Relaxed);
                                let _ = close_all_plugin_windows(&mru_worker);
                            } else if cam == 1 {
                                let a = Arc::clone(&atomics_worker);
                                let m = Arc::clone(&mru_worker);
                                thread::spawn(move || {
                                    thread::sleep(Duration::from_millis(400));
                                    if a.esc_is_down.load(Ordering::Relaxed)
                                        && a.esc_press_seq.load(Ordering::Relaxed) == seq
                                        && !a.esc_hold_fired.swap(true, Ordering::Relaxed)
                                    {
                                        let _ = close_all_plugin_windows(&m);
                                    }
                                });
                            } else if esc_on {
                                let _ = close_top_plugin_window_mru(&mru_worker);
                            }
                        }
                        HookAction::EscReleased { hold_fired } => {
                            let cam = atomics_worker.close_all_mode.load(Ordering::Relaxed);
                            let esc_on = atomics_worker.esc_closes_plugin.load(Ordering::Relaxed);
                            if !hold_fired && cam == 1 && esc_on {
                                let _ = close_top_plugin_window_mru(&mru_worker);
                            }
                        }
                    }
                }
            });

            // 3. Pure Lock-Free OS Global Input Hook (NEVER locks a Mutex, NEVER calls slow Win32 APIs!)
            let atomics_hook = Arc::clone(&state_for_setup.atomics);
            thread::spawn(move || {
                let _ = listen(move |event: Event| match event.event_type {
                    EventType::MouseMove { x, y } => {
                        atomics_hook.mouse_x.store(x.round() as i64, Ordering::Relaxed);
                        atomics_hook.mouse_y.store(y.round() as i64, Ordering::Relaxed);
                    }
                    EventType::KeyPress(RdevKey::Alt) | EventType::KeyPress(RdevKey::AltGr) => {
                        atomics_hook.alt_pressed.store(true, Ordering::Relaxed);
                    }
                    EventType::KeyRelease(RdevKey::Alt) | EventType::KeyRelease(RdevKey::AltGr) => {
                        atomics_hook.alt_pressed.store(false, Ordering::Relaxed);
                    }
                    EventType::KeyPress(RdevKey::ShiftLeft)
                    | EventType::KeyPress(RdevKey::ShiftRight) => {
                        atomics_hook.shift_pressed.store(true, Ordering::Relaxed);
                    }
                    EventType::KeyRelease(RdevKey::ShiftLeft)
                    | EventType::KeyRelease(RdevKey::ShiftRight) => {
                        atomics_hook.shift_pressed.store(false, Ordering::Relaxed);
                    }
                    EventType::KeyPress(RdevKey::Escape) => {
                        if atomics_hook.esc_is_down.swap(true, Ordering::Relaxed) {
                            return; // Ignore OS auto-repeat
                        }
                        let seq = atomics_hook
                            .esc_press_seq
                            .fetch_add(1, Ordering::Relaxed)
                            .wrapping_add(1);
                        atomics_hook.esc_hold_fired.store(false, Ordering::Relaxed);
                        let shift = atomics_hook.shift_pressed.load(Ordering::Relaxed);
                        let _ = tx.send(HookAction::EscPressed { shift, seq });
                    }
                    EventType::KeyRelease(RdevKey::Escape) => {
                        if !atomics_hook.esc_is_down.swap(false, Ordering::Relaxed) {
                            return;
                        }
                        let hold_fired = atomics_hook.esc_hold_fired.swap(false, Ordering::Relaxed);
                        let _ = tx.send(HookAction::EscReleased { hold_fired });
                    }
                    EventType::ButtonPress(Button::Middle) => {
                        let x = atomics_hook.mouse_x.load(Ordering::Relaxed);
                        let y = atomics_hook.mouse_y.load(Ordering::Relaxed);
                        atomics_hook.mid_down_x.store(x, Ordering::Relaxed);
                        atomics_hook.mid_down_y.store(y, Ordering::Relaxed);
                        atomics_hook
                            .mid_down_ms
                            .store(atomics_hook.elapsed_ms(), Ordering::Relaxed);
                        atomics_hook.mid_down_active.store(true, Ordering::Relaxed);
                    }
                    EventType::ButtonRelease(Button::Middle) => {
                        if !atomics_hook.mid_down_active.swap(false, Ordering::Relaxed) {
                            return;
                        }
                        if atomics_hook.trigger_mode.load(Ordering::Relaxed) != 0 {
                            return;
                        }
                        let dx = (atomics_hook.mouse_x.load(Ordering::Relaxed)
                            - atomics_hook.mid_down_x.load(Ordering::Relaxed))
                            as f64;
                        let dy = (atomics_hook.mouse_y.load(Ordering::Relaxed)
                            - atomics_hook.mid_down_y.load(Ordering::Relaxed))
                            as f64;
                        let dt = atomics_hook
                            .elapsed_ms()
                            .saturating_sub(atomics_hook.mid_down_ms.load(Ordering::Relaxed));
                        if (dx * dx + dy * dy).sqrt() <= 10.0 && dt <= 350 {
                            let x = atomics_hook.mouse_x.load(Ordering::Relaxed) as f64;
                            let y = atomics_hook.mouse_y.load(Ordering::Relaxed) as f64;
                            let _ = tx.send(HookAction::ToggleRadial { x, y });
                        }
                    }
                    EventType::ButtonPress(Button::Right) => {
                        if atomics_hook.alt_pressed.load(Ordering::Relaxed) {
                            let x = atomics_hook.mouse_x.load(Ordering::Relaxed);
                            let y = atomics_hook.mouse_y.load(Ordering::Relaxed);
                            atomics_hook.right_down_x.store(x, Ordering::Relaxed);
                            atomics_hook.right_down_y.store(y, Ordering::Relaxed);
                            atomics_hook
                                .right_down_ms
                                .store(atomics_hook.elapsed_ms(), Ordering::Relaxed);
                            atomics_hook.right_down_active.store(true, Ordering::Relaxed);
                        }
                    }
                    EventType::ButtonRelease(Button::Right) => {
                        if !atomics_hook.right_down_active.swap(false, Ordering::Relaxed) {
                            return;
                        }
                        if atomics_hook.trigger_mode.load(Ordering::Relaxed) != 1
                            || !atomics_hook.alt_pressed.load(Ordering::Relaxed)
                        {
                            return;
                        }
                        let dx = (atomics_hook.mouse_x.load(Ordering::Relaxed)
                            - atomics_hook.right_down_x.load(Ordering::Relaxed))
                            as f64;
                        let dy = (atomics_hook.mouse_y.load(Ordering::Relaxed)
                            - atomics_hook.right_down_y.load(Ordering::Relaxed))
                            as f64;
                        let dt = atomics_hook
                            .elapsed_ms()
                            .saturating_sub(atomics_hook.right_down_ms.load(Ordering::Relaxed));
                        if (dx * dx + dy * dy).sqrt() <= 10.0 && dt <= 400 {
                            let x = atomics_hook.mouse_x.load(Ordering::Relaxed) as f64;
                            let y = atomics_hook.mouse_y.load(Ordering::Relaxed) as f64;
                            let _ = tx.send(HookAction::ToggleRadial { x, y });
                        }
                    }
                    _ => {}
                });
            });

            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running BBB Extension");
}
