use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

pub const MAX_ITEMS: usize = 12;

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
fn default_search_delay_ms() -> u64 {
    350
}
fn default_trigger() -> String {
    "middle_click".to_string()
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
    #[serde(default = "default_trigger")]
    pub trigger: String, // "middle_click" | "alt_right_click"
    #[serde(default = "default_true")]
    pub esc_closes_plugin: bool,
    #[serde(default = "default_close_all_shortcut")]
    pub close_all_shortcut: String, // "shift_esc" | "hold_esc" | "disabled"
    #[serde(default = "default_search_delay_ms")]
    pub search_delay_ms: u64,
    #[serde(default = "default_load_mode")]
    pub load_mode: String, // "bridge" | "macro"
    #[serde(default = "default_true")]
    pub fallback_to_macro: bool,
    #[serde(default = "default_true")]
    pub sync_with_ableton: bool,
    #[serde(default)]
    pub ableton_user_library: Option<String>,
    #[serde(default)]
    pub items: Vec<PluginItem>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            trigger: default_trigger(),
            esc_closes_plugin: true,
            close_all_shortcut: default_close_all_shortcut(),
            search_delay_ms: default_search_delay_ms(),
            load_mode: default_load_mode(),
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

pub fn config_dir_path() -> PathBuf {
    let mut dir = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
    dir.push("bbb-extension");
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn config_path() -> PathBuf {
    let mut dir = config_dir_path();
    dir.push("config.json");
    dir
}

pub fn save_config_to_disk(cfg: &AppConfig) -> Result<(), String> {
    let path = config_path();
    let json = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    let tmp_path = path.with_extension("json.tmp");
    if fs::write(&tmp_path, &json).is_ok() && fs::rename(&tmp_path, &path).is_ok() {
        return Ok(());
    }
    let _ = fs::remove_file(&tmp_path);
    fs::write(&path, json).map_err(|e| e.to_string())
}

pub fn normalize_config(cfg: &mut AppConfig) {
    cfg.items.truncate(MAX_ITEMS);
    for item in &mut cfg.items {
        if item.result_index == 0 {
            item.result_index = 1;
        }
    }
    if cfg.trigger != "middle_click" && cfg.trigger != "alt_right_click" {
        cfg.trigger = "middle_click".to_string();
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

pub fn load_or_create_config() -> (AppConfig, bool) {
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
