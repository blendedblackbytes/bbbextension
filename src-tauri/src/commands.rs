use crate::bridge::{
    bridge_script_target_path, bridge_udp_request, compute_bridge_status, execute_plugin_load,
    sync_bridge_meta, BRIDGE_SCRIPT_PY,
};
use crate::catalog::get_or_build_local_catalog;
use crate::config::{
    config_dir_path, normalize_config, save_config_to_disk, ActionResult, AppConfig, BridgeStatus,
    CatalogItem, MAX_ITEMS,
};
use crate::platform;
use crate::state::{lock_unpoison, AppState};
use crate::window;
use std::collections::HashSet;
use std::fs;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::thread;
use tauri::{AppHandle, Emitter, Manager};

#[tauri::command]
pub fn get_app_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

#[tauri::command]
pub fn get_config(state: tauri::State<'_, Arc<AppState>>) -> AppConfig {
    lock_unpoison(&state.config).clone()
}

#[tauri::command]
pub fn save_config(
    app: AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    mut new_config: AppConfig,
) -> Result<AppConfig, String> {
    if new_config.items.len() > MAX_ITEMS {
        return Err(format!("Max {} items", MAX_ITEMS));
    }
    normalize_config(&mut new_config);
    save_config_to_disk(&new_config)?;
    {
        let mut cfg = lock_unpoison(&state.config);
        *cfg = new_config.clone();
    }
    state.atomics.sync_from_config(&new_config);
    sync_bridge_meta(&new_config);
    *lock_unpoison(&state.catalog_cache) = None;
    let _ = app.emit("config-updated", new_config.clone());
    Ok(new_config)
}

#[tauri::command]
pub fn set_editing_mode(
    app: AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    editing: bool,
) {
    window::set_radial_editing_window(&app, &state.atomics, &state.radial_bounds, editing);
}

#[tauri::command]
pub fn hide_menu(app: AppHandle, state: tauri::State<'_, Arc<AppState>>) {
    window::hide_radial_window(&app, &state.atomics);
}

#[tauri::command]
pub fn hide_settings(app: AppHandle, state: tauri::State<'_, Arc<AppState>>) {
    state
        .atomics
        .settings_visible
        .store(false, Ordering::Relaxed);
    if let Some(win) = app.get_webview_window("settings") {
        let _ = win.hide();
    }
}

#[tauri::command]
pub fn open_settings(app: AppHandle, state: tauri::State<'_, Arc<AppState>>) {
    window::open_settings_window(&app, &state.atomics);
}

#[tauri::command]
pub fn open_layout_mode(app: AppHandle, state: tauri::State<'_, Arc<AppState>>) {
    window::show_radial_layout_mode(&app, &state.atomics, &state.radial_bounds);
}

#[tauri::command]
pub fn open_config_dir() {
    let dir = config_dir_path();
    platform::open_path_in_file_manager(&dir);
}

#[tauri::command]
pub async fn get_bridge_status(
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<BridgeStatus, String> {
    let custom_lib = lock_unpoison(&state.config).ableton_user_library.clone();
    tauri::async_runtime::spawn_blocking(move || compute_bridge_status(custom_lib.as_deref()))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn install_ableton_bridge(
    state: tauri::State<'_, Arc<AppState>>,
) -> Result<BridgeStatus, String> {
    let cfg_snapshot = lock_unpoison(&state.config).clone();
    tauri::async_runtime::spawn_blocking(move || {
        let custom_lib = cfg_snapshot.ableton_user_library.as_deref();
        let target = bridge_script_target_path(custom_lib)
            .ok_or_else(|| "User Library not found".to_string())?;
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
pub async fn split_drum_rack(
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
                        message: format!("{} tracks split", count),
                    }
                } else {
                    let msg = resp
                        .get("message")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Unable to split Drum Rack");
                    ActionResult {
                        ok: false,
                        message: msg.to_string(),
                    }
                }
            }
            Err(_) => ActionResult {
                ok: false,
                message: "Bridge offline".to_string(),
            },
        }
    })
    .await
    .map_err(|e| e.to_string())?;

    if res.ok {
        window::request_close_radial(&app, &atomics);
        platform::focus_ableton_main_window();
    }
    Ok(res)
}

#[tauri::command]
pub async fn refresh_bridge_cache() -> Result<u64, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let resp = bridge_udp_request(&serde_json::json!({ "cmd": "refresh_cache" }), 3500)?;
        if resp.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) {
            Ok(resp.get("count").and_then(|v| v.as_u64()).unwrap_or(0))
        } else {
            Err("Cache refresh failed".to_string())
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn search_catalog(
    state: tauri::State<'_, Arc<AppState>>,
    query: String,
    color_index: Option<u8>,
) -> Result<Vec<CatalogItem>, String> {
    let state_arc = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || {
        let local_items = get_or_build_local_catalog(&state_arc);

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

        // If user typed a query (and not filtering by a specific color tag), also query live BBB_Bridge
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
                        if let Some((_, existing)) = results
                            .iter_mut()
                            .find(|(_, it)| it.name.to_lowercase() == n_low)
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
pub fn load_plugin(
    _app: AppHandle,
    state: tauri::State<'_, Arc<AppState>>,
    query: String,
    label: Option<String>,
    dev_id: Option<String>,
    vendor: Option<String>,
    uri: Option<String>,
    result_index: Option<u32>,
) {
    let (delay, load_mode, fallback) = {
        let cfg = lock_unpoison(&state.config);
        (
            cfg.search_delay_ms,
            cfg.load_mode.clone(),
            cfg.fallback_to_macro,
        )
    };
    let idx = result_index.unwrap_or(1).clamp(1, 15);

    // Hand foreground focus back to Ableton immediately while radial still owns foreground rights
    // (critical for slower-loading plugins like ShaperBox so Ableton doesn't lose focus mid-load)
    state.atomics.radial_visible.store(false, Ordering::Relaxed);
    state.atomics.editing_mode.store(false, Ordering::Relaxed);
    platform::focus_ableton_main_window();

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
