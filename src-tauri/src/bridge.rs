use crate::catalog::find_ableton_user_library;
use crate::config::{AppConfig, BridgeStatus};
use crate::platform;
use std::fs;
use std::net::UdpSocket;
use std::path::PathBuf;
use std::time::Duration;

const BRIDGE_ADDR: &str = "127.0.0.1:41955";
pub const BRIDGE_SCRIPT_PY: &str = include_str!("../bridge/BBB_Bridge/__init__.py");

pub fn bridge_udp_request(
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

pub fn bridge_script_target_path(custom_user_library: Option<&str>) -> Option<PathBuf> {
    find_ableton_user_library(custom_user_library).map(|lib| {
        lib.join("Remote Scripts")
            .join("BBB_Bridge")
            .join("__init__.py")
    })
}

pub fn sync_bridge_meta(cfg: &AppConfig) {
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

pub fn compute_bridge_status(custom_user_library: Option<&str>) -> BridgeStatus {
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

pub fn execute_plugin_load(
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

        match bridge_udp_request(&payload, 2600) {
            Ok(resp) if resp.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) => {
                if !platform::is_ableton_active() {
                    platform::focus_ableton_main_window();
                }
                return;
            }
            Ok(_) => {
                // Bridge responded cleanly with not_found/error; fallback to macro only if enabled
                if !fallback_to_macro {
                    return;
                }
            }
            Err(_) => {
                if !fallback_to_macro {
                    return;
                }
                // Guard against double-loading when Live's bridge was alive and busy indexing/loading
                if let Ok(ping) = bridge_udp_request(&serde_json::json!({ "cmd": "ping" }), 200) {
                    if ping.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) {
                        platform::focus_ableton_main_window();
                        return;
                    }
                }
            }
        }
    }

    if !query.is_empty() {
        platform::trigger_ableton_browser_load(query, delay_ms, result_index);
    }
}
