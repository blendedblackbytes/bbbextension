mod bridge;
mod catalog;
mod commands;
mod config;
mod hook;
mod instance;
mod platform;
mod state;
mod window;

use crate::bridge::{bridge_script_target_path, sync_bridge_meta};
use crate::catalog::classify_and_clean_ableton_file;
use crate::config::load_or_create_config;
use crate::state::{AppState, HookAtomics, MruState};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use tauri::{
    image::Image,
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    DragDropEvent, Emitter, WindowEvent,
};

pub fn run() {
    let launched_from_ableton = std::env::args().any(|a| a == "--from-ableton");

    // Single-instance guard (wakes existing instance if launched manually by user)
    let instance_listener = match instance::acquire_or_wake(launched_from_ableton) {
        Some(l) => l,
        None => return,
    };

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
        catalog_build_lock: Mutex::new(()),
        radial_bounds: Arc::clone(&radial_bounds),
        atomics: Arc::clone(&atomics),
        mru: Arc::clone(&mru),
    });

    let state_for_win = Arc::clone(&state);
    let state_for_setup = Arc::clone(&state);

    tauri::Builder::default()
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            commands::get_app_version,
            commands::get_config,
            commands::save_config,
            commands::set_editing_mode,
            commands::get_bridge_status,
            commands::install_ableton_bridge,
            commands::refresh_bridge_cache,
            commands::split_drum_rack,
            commands::search_catalog,
            commands::hide_menu,
            commands::hide_settings,
            commands::open_settings,
            commands::open_layout_mode,
            commands::open_config_dir,
            commands::load_plugin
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
                            .filter_map(|p| classify_and_clean_ableton_file(&p.to_string_lossy()))
                            .collect();
                        if !dropped.is_empty() {
                            let _ = window.emit("files-dropped", dropped);
                        }
                    }
                }
            }
        })
        .setup(move |app| {
            let layout_i = MenuItem::with_id(app, "layout", "Layout", true, None::<&str>)?;
            let settings_i = MenuItem::with_id(app, "settings", "Settings", true, None::<&str>)?;
            let folder_i = MenuItem::with_id(app, "folder", "Config Folder", true, None::<&str>)?;
            let sep = PredefinedMenuItem::separator(app)?;
            let quit_i = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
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
                        window::show_radial_layout_mode(
                            tray.app_handle(),
                            &atomics_tray_click,
                            &bounds_tray_click,
                        );
                    }
                })
                .on_menu_event(move |app, event| match event.id.as_ref() {
                    "layout" => window::show_radial_layout_mode(
                        app,
                        &atomics_tray_menu,
                        &bounds_tray_menu,
                    ),
                    "settings" => window::open_settings_window(app, &atomics_tray_menu),
                    "folder" => commands::open_config_dir(),
                    "quit" => app.exit(0),
                    _ => {}
                })
                .build(app)?;

            if open_settings_on_start {
                window::open_settings_window(app.handle(), &state_for_setup.atomics);
            } else if open_layout_on_start {
                window::show_radial_layout_mode(
                    app.handle(),
                    &state_for_setup.atomics,
                    &state_for_setup.radial_bounds,
                );
            }

            // 0. Single-instance wake listener (holds TCP 41956 open for app lifetime)
            instance::spawn_wake_listener(
                instance_listener,
                app.handle().clone(),
                Arc::clone(&state_for_setup.atomics),
            );

            // 1. Ableton Live process watchdog (auto-exit when Ableton closes)
            {
                let app_watchdog = app.handle().clone();
                let atomics_watchdog = Arc::clone(&state_for_setup.atomics);
                thread::spawn(move || {
                    let mut saw_ableton = launched_from_ableton;
                    let mut absent_ticks: u8 = 0;
                    loop {
                        thread::sleep(Duration::from_millis(1500));
                        let running = platform::is_ableton_running();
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

            // 2. Background MRU plugin tracker (Windows): EnumWindows runs OUTSIDE all locks
            #[cfg(windows)]
            {
                let mru_arc = Arc::clone(&state_for_setup.mru);
                let atomics_mru = Arc::clone(&state_for_setup.atomics);
                thread::spawn(move || loop {
                    let enabled = atomics_mru.esc_closes_plugin.load(Ordering::Relaxed)
                        || atomics_mru.close_all_mode.load(Ordering::Relaxed) != 2;
                    if enabled && platform::is_ableton_active() {
                        let (open_z, fg) = platform::enumerate_ableton_plugin_hwnds();
                        let mut mru = state::lock_unpoison(&mru_arc);
                        platform::apply_mru_snapshot(&mut mru, &open_z, fg, true);
                    }
                    thread::sleep(Duration::from_millis(150));
                });
            }

            // 3. Global Input Hook & Action Worker Pipeline
            hook::spawn_input_pipeline(
                app.handle().clone(),
                Arc::clone(&state_for_setup.atomics),
                Arc::clone(&state_for_setup.radial_bounds),
                Arc::clone(&state_for_setup.mru),
            );

            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running BBB Extension");
}
