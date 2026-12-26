use crate::platform;
use crate::state::{lock_unpoison, HookAtomics};
use std::sync::atomic::Ordering;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager};

pub const LAYOUT_WIN_W: f64 = 600.0;
pub const LAYOUT_WIN_H: f64 = 620.0;
pub const LAYOUT_CENTER_X: f64 = 300.0;
pub const LAYOUT_CENTER_Y: f64 = 264.0;

pub fn open_settings_window(app: &AppHandle, atomics: &HookAtomics) {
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

pub fn hide_radial_window(app: &AppHandle, atomics: &HookAtomics) {
    atomics.radial_visible.store(false, Ordering::Relaxed);
    atomics.editing_mode.store(false, Ordering::Relaxed);
    if let Some(win) = app.get_webview_window("radial") {
        // If radial currently owns focus, cleanly hand foreground back to Ableton before hiding
        if win.is_focused().unwrap_or(false) {
            platform::focus_ableton_main_window();
        }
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

pub fn show_radial_at_cursor(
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
                let mut bounds_guard = lock_unpoison(radial_bounds);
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
                *lock_unpoison(radial_bounds) = None;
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

pub fn show_radial_layout_mode(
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

        let cur_x = atomics.mouse_x.load(Ordering::Relaxed) as f64;
        let cur_y = atomics.mouse_y.load(Ordering::Relaxed) as f64;

        let (win_w, win_h, cx, cy) =
            if let Some((mx, my, mw, mh, scale)) = find_monitor_for_cursor(&win, cur_x, cur_y) {
                #[cfg(windows)]
                let mh_safe = mh.saturating_sub(1).max(1);
                #[cfg(not(windows))]
                let mh_safe = mh;

                let desired = (mx, my, mw, mh_safe);
                let mut bounds_guard = lock_unpoison(radial_bounds);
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
                (lw, lh, lw / 2.0, lh / 2.0)
            } else {
                *lock_unpoison(radial_bounds) = None;
                let _ = win.set_size(tauri::LogicalSize::new(LAYOUT_WIN_W, LAYOUT_WIN_H));
                let _ = win.center();
                (LAYOUT_WIN_W, LAYOUT_WIN_H, LAYOUT_CENTER_X, LAYOUT_CENTER_Y)
            };

        let _ = app.emit(
            "radial-opened",
            serde_json::json!({
                "edit": true,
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

pub fn set_radial_editing_window(
    app: &AppHandle,
    atomics: &HookAtomics,
    _radial_bounds: &Mutex<Option<(i32, i32, u32, u32)>>,
    editing: bool,
) {
    // Keep the full-monitor overlay in place so Edit Mode transitions seamlessly at (CX, CY)
    atomics.editing_mode.store(editing, Ordering::Relaxed);
    if editing {
        if let Some(win) = app.get_webview_window("radial") {
            let _ = win.set_focus();
        }
    }
}

pub fn request_close_radial(app: &AppHandle, atomics: &HookAtomics) {
    atomics.radial_visible.store(false, Ordering::Relaxed);
    atomics.editing_mode.store(false, Ordering::Relaxed);
    let _ = app.emit("radial-close", ());
}
