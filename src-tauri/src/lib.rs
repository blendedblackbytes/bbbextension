use rdev::{listen, Button, Event, EventType, Key as RdevKey};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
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

const ABLETON_COLOR_HEX: [&str; 7] = [
    "#f87171", // 0 Red
    "#fb923c", // 1 Orange
    "#facc15", // 2 Yellow
    "#4ade80", // 3 Green
    "#60a5fa", // 4 Blue
    "#c084fc", // 5 Purple
    "#94a3b8", // 6 Grey
];

const ABLETON_COLOR_DEFAULT_NAMES: [&str; 7] = [
    "Red", "Orange", "Yellow", "Green", "Blue", "Purple", "Grey",
];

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
            ableton_user_library: None,
            items: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ScannedPlugin {
    pub name: String,
    pub vendor: String,
    pub format: String,
    pub color_index: Option<u8>,
    pub color_hex: Option<String>,
    pub collection_name: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AbletonTaggedItem {
    pub name: String,
    pub search_query: String,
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
            return cfg;
        }
    }
    let default_cfg = AppConfig::default();
    let _ = save_config_to_disk(&default_cfg);
    default_cfg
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

    // Ctrl + F (real Virtual Key codes, immune to IME and never touches clipboard)
    win_send_inputs(&[
        win_vk_input(VK_CONTROL, false),
        win_vk_input(0x46, false), // 'F'
        win_vk_input(0x46, true),
        win_vk_input(VK_CONTROL, true),
    ]);
    thread::sleep(Duration::from_millis(120));

    // Ctrl + A then Backspace to clear any prior query cleanly
    win_send_inputs(&[
        win_vk_input(VK_CONTROL, false),
        win_vk_input(0x41, false), // 'A'
        win_vk_input(0x41, true),
        win_vk_input(VK_CONTROL, true),
    ]);
    thread::sleep(Duration::from_millis(30));

    win_send_inputs(&[win_vk_input(VK_BACK, false), win_vk_input(VK_BACK, true)]);
    thread::sleep(Duration::from_millis(40));

    // Direct KEYEVENTF_UNICODE typing: never touches clipboard & ignores Korean IME state!
    for unit in query.encode_utf16() {
        win_send_inputs(&[
            win_unicode_input(unit, false),
            win_unicode_input(unit, true),
        ]);
        thread::sleep(Duration::from_millis(4));
    }

    // Wait for Ableton browser filter results
    thread::sleep(Duration::from_millis(delay_ms));

    // Select N-th search result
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
        // Cmd + F
        let _ = enigo.key(Key::Meta, Direction::Press);
        let _ = enigo.key(Key::Unicode('f'), Direction::Click);
        let _ = enigo.key(Key::Meta, Direction::Release);
        thread::sleep(Duration::from_millis(120));

        // Cmd + A, Backspace
        let _ = enigo.key(Key::Meta, Direction::Press);
        let _ = enigo.key(Key::Unicode('a'), Direction::Click);
        let _ = enigo.key(Key::Meta, Direction::Release);
        thread::sleep(Duration::from_millis(30));
        let _ = enigo.key(Key::Backspace, Direction::Click);
        thread::sleep(Duration::from_millis(40));

        // Direct CGEvent Unicode string input (zero clipboard, IME-safe)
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
fn close_ableton_plugin_window_if_focused() -> bool {
    false
}
#[cfg(not(any(windows, target_os = "macos")))]
fn trigger_ableton_browser_load(_query: &str, _delay_ms: u64, _result_index: u32) {}

// =========================================================================
// Vendor / Company Detection (moduleinfo.json + PE .rsrc + Plist + Smart Map)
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
            s = s[..s.len() - suffix.len()].trim_end_matches([',', ' ']).to_string();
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
        bundle_path.join("Contents").join("Resources").join("moduleinfo.json"),
        bundle_path.join("Contents").join("moduleinfo.json"),
    ];
    for p in &candidates {
        if let Ok(text) = fs::read_to_string(p) {
            // Simple robust extraction of "Vendor": "..." inside "Factory Info"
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
            rsrc_size = raw_size.min(1024 * 1024); // Cap at 1MB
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

    // Search for UTF-16LE "CompanyName\0"
    let needle: Vec<u8> = "CompanyName\0"
        .encode_utf16()
        .flat_map(|u| u.to_le_bytes())
        .collect();

    let pos = buf.windows(needle.len()).position(|w| w == needle.as_slice())?;
    let mut cur = pos + needle.len();
    // Skip zero-padding (VS_VERSIONINFO aligns value to 4-byte boundary)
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

fn read_vendor_from_plist(bundle_path: &Path) -> Option<String> {
    let plist_path = bundle_path.join("Contents").join("Info.plist");
    let text = fs::read_to_string(plist_path).ok()?;
    // 1. AudioComponents <key>name</key><string>Vendor: Plugin</string>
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
    // 2. CFBundleIdentifier com.<vendor>.<plugin>
    if let Some(pos) = text.find("<key>CFBundleIdentifier</key>") {
        let rest = &text[pos + 29..];
        if let Some(s1) = rest.find("<string>") {
            let after = &rest[s1 + 8..];
            if let Some(s2) = after.find("</string>") {
                let parts: Vec<&str> = after[..s2].split('.').collect();
                if parts.len() >= 2 && !parts[1].is_empty() {
                    let v = parts[1];
                    let mut chars = v.chars();
                    let cap = match chars.next() {
                        None => String::new(),
                        Some(f) => f.to_uppercase().collect::<String>() + chars.as_str(),
                    };
                    return Some(normalize_vendor_name(&cap));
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
        (&["diva", "tyrell"], "u-he"),
        (&["portal", "thermal", "movement"], "Output"),
        (&["devious", "infiltrator"], "Devious Machines"),
        (&["serumfx"], "Xfer Records"),
    ];
    for (keywords, vendor) in rules {
        if keywords.iter().any(|k| l.contains(k)) {
            return Some((*vendor).to_string());
        }
    }
    None
}

fn detect_plugin_vendor(path: &Path, root_dir: &Path, clean_name: &str) -> String {
    // 1. VST3 moduleinfo.json
    if path.is_dir() {
        if let Some(v) = read_vendor_from_moduleinfo(path) {
            return v;
        }
    }
    // 2. macOS Info.plist
    #[cfg(target_os = "macos")]
    if path.is_dir() {
        if let Some(v) = read_vendor_from_plist(path) {
            return v;
        }
    }
    // 3. Windows PE VersionInfo CompanyName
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
    // 4. Smart known-vendor dictionary
    if let Some(v) = guess_vendor_from_name(clean_name) {
        return v;
    }
    // 5. Parent subfolder name under plugin root (e.g., VST3/FabFilter/Pro-Q.vst3)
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
// Ableton Live Collections (7-Color Tags) Reader (.xmp + Library.cfg)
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

fn read_ableton_collection_names() -> [String; 7] {
    let mut names: [String; 7] = std::array::from_fn(|i| ABLETON_COLOR_DEFAULT_NAMES[i].to_string());

    // Look for latest Ableton Live Library.cfg to read custom collection labels if UTF-8/ASCII
    let pref_root: Option<PathBuf> = {
        #[cfg(windows)]
        {
            dirs::config_dir().map(|d| d.join("Ableton"))
        }
        #[cfg(target_os = "macos")]
        {
            dirs::home_dir().map(|d| d.join("Library").join("Preferences").join("Ableton"))
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            None
        }
    };

    if let Some(root) = pref_root {
        if let Ok(entries) = fs::read_dir(&root) {
            let mut live_dirs: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.is_dir()
                        && p.file_name()
                            .map(|n| n.to_string_lossy().starts_with("Live "))
                            .unwrap_or(false)
                })
                .collect();
            live_dirs.sort();
            if let Some(latest) = live_dirs.last() {
                let cfg_path = latest.join("Preferences").join("Library.cfg");
                let alt_cfg_path = latest.join("Library.cfg");
                let target = if cfg_path.exists() {
                    cfg_path
                } else {
                    alt_cfg_path
                };
                if let Ok(bytes) = fs::read(&target) {
                    // Best-effort extraction if XML/text representation exists
                    if let Ok(text) = String::from_utf8(bytes) {
                        let mut found_idx = 0usize;
                        let mut search_from = 0usize;
                        while found_idx < 7 {
                            if let Some(pos) = text[search_from..].find("CollectionLabel") {
                                let abs = search_from + pos;
                                if let Some(vpos) = text[abs..].find("Value=\"") {
                                    let val_start = abs + vpos + 7;
                                    if let Some(vend) = text[val_start..].find('"') {
                                        let label = text[val_start..val_start + vend].trim();
                                        if !label.is_empty() {
                                            names[found_idx] = label.to_string();
                                        }
                                        found_idx += 1;
                                        search_from = val_start + vend;
                                        continue;
                                    }
                                }
                                search_from = abs + 15;
                            } else {
                                break;
                            }
                        }
                    }
                }
            }
        }
    }
    names
}

fn xml_unescape(input: &str) -> String {
    let mut s = input
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'");
    // Simple URL %XX decoding (UTF-8 aware)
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
    // Attribute form: ablFR:filePath="..."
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

        match (open_rel, close_rel) {
            (None, None) => break,
            (Some(o), c_opt) if c_opt.map_or(true, |c| o < c) => {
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
            }
            (_, Some(c)) => {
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
    }

    blocks
}

fn push_ableton_color_id(raw_id: u8, colors: &mut Vec<u8>) {
    // Ableton Live XMP stores 1-based collection numbers:
    // 1=Red(0), 2=Orange(1), 3=Yellow(2), 4=Green(3), 5=Blue(4), 6=Purple(5), 7=Grey(6)
    if (1..=7).contains(&raw_id) {
        let zero_based = raw_id - 1;
        if !colors.contains(&zero_based) {
            colors.push(zero_based);
        }
    }
}

fn extract_colors_from_block(block: &str) -> Vec<u8> {
    let mut colors = Vec::new();
    // Pattern 1: <ablFR:colors> <rdf:Bag> <rdf:li>1</rdf:li> ... </rdf:Bag> </ablFR:colors>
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
    // Pattern 2: <ablFR:color>N</ablFR:color> or ablFR:color="N"
    if let Some(v) = extract_tag_value(block, "ablFR:color") {
        if let Ok(raw_id) = v.parse::<u8>() {
            push_ableton_color_id(raw_id, &mut colors);
        }
    }
    colors
}

fn classify_and_clean_ableton_item(raw_path: &str) -> (String, String) {
    let trimmed = raw_path.trim();
    let lower_full = trimmed.to_lowercase();

    // Handle Ableton URI entries (e.g. query:Plugins#VST3:Vendor:Name or device:audiofx:Eq8)
    if lower_full.starts_with("query:")
        || lower_full.starts_with("device:")
        || lower_full.starts_with("ableton:")
        || lower_full.starts_with("vst3:")
        || lower_full.starts_with("au:")
    {
        let after_hash = trimmed.split('#').last().unwrap_or(trimmed);
        let kind = if lower_full.contains("vst3") {
            "VST3"
        } else if lower_full.contains("#au:") || lower_full.starts_with("au:") {
            "AU"
        } else if lower_full.contains("#vst:") || lower_full.contains("vst2") {
            "VST2"
        } else if lower_full.contains("device") {
            "Device"
        } else {
            "Plugin"
        };
        let last_seg = after_hash
            .rsplit(':')
            .next()
            .unwrap_or(after_hash)
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(after_hash)
            .trim();
        return (last_seg.to_string(), kind.to_string());
    }

    let file_part = trimmed
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(trimmed)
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

fn collect_xmp_files_in_dir(dir: &Path, depth: usize, out: &mut Vec<PathBuf>, seen_paths: &mut HashSet<PathBuf>) {
    if depth == 0 || !dir.exists() {
        return;
    }
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file() {
                if let Some(ext) = p.extension() {
                    if ext.to_string_lossy().eq_ignore_ascii_case("xmp") && seen_paths.insert(p.clone()) {
                        out.push(p);
                    }
                }
            } else if p.is_dir() {
                collect_xmp_files_in_dir(&p, depth - 1, out, seen_paths);
            }
        }
    }
}

fn find_ableton_folder_info_xmps(root: &Path, depth: usize, out: &mut Vec<PathBuf>, seen_paths: &mut HashSet<PathBuf>) {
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

fn build_ableton_collections_report(custom_user_library: Option<&str>) -> AbletonCollectionsReport {
    let col_names = read_ableton_collection_names();
    let mut groups: Vec<AbletonCollectionGroup> = (0..7)
        .map(|i| AbletonCollectionGroup {
            color_index: i as u8,
            name: col_names[i].clone(),
            hex: ABLETON_COLOR_HEX[i].to_string(),
            items: Vec::new(),
        })
        .collect();

    let user_lib = find_ableton_user_library(custom_user_library);
    let mut xmp_files = Vec::new();
    let mut seen_xmp_paths = HashSet::new();

    if let Some(ref lib_path) = user_lib {
        // Scan User Library\Ableton Folder Info and any nested Ableton Folder Info (e.g. Presets)
        find_ableton_folder_info_xmps(lib_path, 4, &mut xmp_files, &mut seen_xmp_paths);
    }

    // Also check Ableton Folder Info inside standard plugin directories (if Ableton wrote sidecars there)
    #[cfg(windows)]
    {
        for p in [
            PathBuf::from(r"C:\Program Files\Common Files\VST3\Ableton Folder Info"),
            PathBuf::from(r"C:\Program Files\VSTPlugins\Ableton Folder Info"),
            PathBuf::from(r"C:\Program Files\Steinberg\VSTPlugins\Ableton Folder Info"),
        ] {
            if p.exists() {
                collect_xmp_files_in_dir(&p, 3, &mut xmp_files, &mut seen_xmp_paths);
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        let mut extra = vec![
            PathBuf::from("/Library/Audio/Plug-Ins/VST3/Ableton Folder Info"),
            PathBuf::from("/Library/Audio/Plug-Ins/Components/Ableton Folder Info"),
        ];
        if let Some(home) = dirs::home_dir() {
            extra.push(home.join("Library/Audio/Plug-Ins/VST3/Ableton Folder Info"));
            extra.push(home.join("Library/Audio/Plug-Ins/Components/Ableton Folder Info"));
        }
        for p in extra {
            if p.exists() {
                collect_xmp_files_in_dir(&p, 3, &mut xmp_files, &mut seen_xmp_paths);
            }
        }
    }

    let mut seen_per_color: [HashSet<String>; 7] = Default::default();
    let mut xmp_read = 0usize;

    for xmp in &xmp_files {
        if let Ok(content) = fs::read_to_string(xmp) {
            xmp_read += 1;
            let blocks = extract_top_level_rdf_li_blocks(&content);
            for block in blocks {
                let raw_path = match extract_tag_value(block, "ablFR:filePath") {
                    Some(v) if !v.is_empty() => v,
                    _ => continue,
                };
                // Skip pure audio sample & project extensions so plugin/preset/device list stays clean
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

                let (clean_name, kind) = classify_and_clean_ableton_item(&raw_path);
                if clean_name.is_empty() {
                    continue;
                }

                for color_idx in colors {
                    let key = clean_name.to_lowercase();
                    if seen_per_color[color_idx as usize].insert(key) {
                        groups[color_idx as usize].items.push(AbletonTaggedItem {
                            name: clean_name.clone(),
                            search_query: clean_name.clone(),
                            kind: kind.clone(),
                            color_index: color_idx,
                            color_hex: ABLETON_COLOR_HEX[color_idx as usize].to_string(),
                        });
                    }
                }
            }
        }
    }

    for g in &mut groups {
        g.items.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    }

    AbletonCollectionsReport {
        user_library_path: user_lib.map(|p| p.to_string_lossy().to_string()),
        xmp_files_read: xmp_read,
        collections: groups,
    }
}

// =========================================================================
// Plugin Scanner (Grouped by Company + Cross-referenced with Ableton Colors)
// =========================================================================

fn collect_plugins_in_dir(
    dir: &Path,
    root_dir: &Path,
    ext: &str,
    format_label: &str,
    depth: usize,
    seen: &mut HashSet<String>,
    color_map: &HashMap<String, (u8, String, String)>,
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
                    let vendor = detect_plugin_vendor(&path, root_dir, &clean);
                    let color_info = color_map.get(&key);
                    out.push(ScannedPlugin {
                        name: clean,
                        vendor,
                        format: format_label.to_string(),
                        color_index: color_info.map(|c| c.0),
                        color_hex: color_info.map(|c| c.1.clone()),
                        collection_name: color_info.map(|c| c.2.clone()),
                    });
                }
            } else if path.is_dir() {
                collect_plugins_in_dir(
                    &path,
                    root_dir,
                    ext,
                    format_label,
                    depth - 1,
                    seen,
                    color_map,
                    out,
                );
            }
        }
    }
}

#[tauri::command]
fn scan_installed_plugins(state: tauri::State<'_, Arc<Mutex<SharedState>>>) -> Vec<ScannedPlugin> {
    let custom_lib = state.lock().unwrap().config.ableton_user_library.clone();
    let report = build_ableton_collections_report(custom_lib.as_deref());

    let mut color_map: HashMap<String, (u8, String, String)> = HashMap::new();
    for col in &report.collections {
        for item in &col.items {
            color_map
                .entry(item.name.to_lowercase())
                .or_insert_with(|| (col.color_index, col.hex.clone(), col.name.clone()));
        }
    }

    let mut seen = HashSet::new();
    let mut results = Vec::new();

    #[cfg(windows)]
    {
        let vst3_dirs = [
            PathBuf::from(r"C:\Program Files\Common Files\VST3"),
            PathBuf::from(r"C:\Program Files (x86)\Common Files\VST3"),
        ];
        for d in &vst3_dirs {
            collect_plugins_in_dir(d, d, ".vst3", "VST3", 4, &mut seen, &color_map, &mut results);
        }
        let vst2_dirs = [
            PathBuf::from(r"C:\Program Files\VSTPlugins"),
            PathBuf::from(r"C:\Program Files\Steinberg\VSTPlugins"),
            PathBuf::from(r"C:\Program Files\Common Files\VST2"),
        ];
        for d in &vst2_dirs {
            collect_plugins_in_dir(d, d, ".dll", "VST2", 3, &mut seen, &color_map, &mut results);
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
            collect_plugins_in_dir(d, d, ".vst3", "VST3", 4, &mut seen, &color_map, &mut results);
        }
        for d in &au_dirs {
            collect_plugins_in_dir(d, d, ".component", "AU", 2, &mut seen, &color_map, &mut results);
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
    build_ableton_collections_report(effective.as_deref())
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
    result_index: Option<u32>,
) {
    let delay = state.lock().unwrap().config.search_delay_ms;
    let idx = result_index.unwrap_or(1).clamp(1, 15);

    if let Some(win) = app.get_webview_window("radial") {
        let _ = win.hide();
    }

    thread::spawn(move || {
        trigger_ableton_browser_load(&query, delay, idx);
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
            hide_settings,
            open_settings,
            open_config_dir,
            load_plugin,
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
