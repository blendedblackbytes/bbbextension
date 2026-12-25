use crate::platform;
use crate::state::{HookAction, HookAtomics, MruState};
use crate::window;
use rdev::{listen, Button, Event, EventType, Key as RdevKey};
use std::sync::atomic::Ordering;
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

/// Spawns the background Action Worker thread and the pure lock-free `rdev` OS hook thread.
pub fn spawn_input_pipeline(
    app: AppHandle,
    atomics: Arc<HookAtomics>,
    radial_bounds: Arc<Mutex<Option<(i32, i32, u32, u32)>>>,
    mru: Arc<Mutex<MruState>>,
) {
    let (tx, rx) = mpsc::channel::<HookAction>();

    // 1. Action Worker Thread (handles OS window actions completely off the hook thread)
    let app_worker = app;
    let atomics_worker = Arc::clone(&atomics);
    let bounds_worker = radial_bounds;
    let mru_worker = mru;

    thread::spawn(move || {
        while let Ok(action) = rx.recv() {
            match action {
                HookAction::ToggleRadial { x, y } => {
                    if atomics_worker.radial_visible.load(Ordering::Relaxed) {
                        window::request_close_radial(&app_worker, &atomics_worker);
                    } else if platform::is_ableton_active() {
                        thread::sleep(Duration::from_millis(20));
                        window::show_radial_at_cursor(
                            &app_worker,
                            &atomics_worker,
                            &bounds_worker,
                            x,
                            y,
                        );
                    }
                }
                HookAction::EscPressed { shift, seq } => {
                    if atomics_worker.radial_visible.load(Ordering::Relaxed) {
                        atomics_worker.claim_esc_suppression(seq);
                        if atomics_worker.editing_mode.load(Ordering::Relaxed) {
                            // If radial WebView has focus, its own keydown("Escape") handles Esc
                            // (avoids double-firing). Emit fallback event only when unfocused.
                            let focused = app_worker
                                .get_webview_window("radial")
                                .and_then(|w| w.is_focused().ok())
                                .unwrap_or(false);
                            if !focused {
                                let _ = app_worker.emit("radial-esc", ());
                            }
                        } else {
                            window::request_close_radial(&app_worker, &atomics_worker);
                        }
                        continue;
                    }

                    if atomics_worker.settings_visible.load(Ordering::Relaxed) {
                        if let Some(win) = app_worker.get_webview_window("settings") {
                            if win.is_focused().unwrap_or(false) {
                                // Let settings WebView handle Escape natively (cleanly dismisses
                                // open <select> dropdowns and avoids closing Ableton plugins).
                                atomics_worker.claim_esc_suppression(seq);
                                continue;
                            }
                        }
                    }

                    let cam = atomics_worker.close_all_mode.load(Ordering::Relaxed);
                    let esc_on = atomics_worker.esc_closes_plugin.load(Ordering::Relaxed);
                    let shift_now = shift || platform::is_shift_physically_down();

                    if cam == 0 && shift_now {
                        atomics_worker.claim_esc_suppression(seq);
                        let _ = platform::close_all_plugin_windows(&mru_worker);
                    } else if cam == 1 {
                        let a = Arc::clone(&atomics_worker);
                        let m = Arc::clone(&mru_worker);
                        thread::spawn(move || {
                            thread::sleep(Duration::from_millis(400));
                            if a.esc_is_down.load(Ordering::Acquire)
                                && a.esc_press_seq.load(Ordering::Acquire) == seq
                                && a.claim_esc_suppression(seq)
                            {
                                let _ = platform::close_all_plugin_windows(&m);
                            }
                        });
                    } else if esc_on {
                        atomics_worker.claim_esc_suppression(seq);
                        let _ = platform::close_top_plugin_window_mru(&mru_worker);
                    }
                }
                HookAction::EscReleased { seq } => {
                    let cam = atomics_worker.close_all_mode.load(Ordering::Relaxed);
                    let esc_on = atomics_worker.esc_closes_plugin.load(Ordering::Relaxed);
                    if cam == 1
                        && esc_on
                        && !atomics_worker.is_esc_suppressed(seq)
                        && atomics_worker.claim_esc_suppression(seq)
                    {
                        let _ = platform::close_top_plugin_window_mru(&mru_worker);
                    }
                }
            }
        }
    });

    // 2. Pure Lock-Free OS Global Input Hook (NEVER locks a Mutex, NEVER calls slow OS APIs)
    let atomics_hook = atomics;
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
            EventType::KeyPress(RdevKey::ShiftLeft) | EventType::KeyPress(RdevKey::ShiftRight) => {
                atomics_hook.shift_pressed.store(true, Ordering::Relaxed);
            }
            EventType::KeyRelease(RdevKey::ShiftLeft)
            | EventType::KeyRelease(RdevKey::ShiftRight) => {
                atomics_hook.shift_pressed.store(false, Ordering::Relaxed);
            }
            EventType::KeyPress(RdevKey::Escape) => {
                if atomics_hook.esc_is_down.swap(true, Ordering::AcqRel) {
                    return; // Ignore OS auto-repeat
                }
                let seq = atomics_hook
                    .esc_press_seq
                    .fetch_add(1, Ordering::AcqRel)
                    .wrapping_add(1);
                let shift = atomics_hook.shift_pressed.load(Ordering::Relaxed);
                let _ = tx.send(HookAction::EscPressed { shift, seq });
            }
            EventType::KeyRelease(RdevKey::Escape) => {
                if !atomics_hook.esc_is_down.swap(false, Ordering::AcqRel) {
                    return;
                }
                let seq = atomics_hook.esc_press_seq.load(Ordering::Acquire);
                let _ = tx.send(HookAction::EscReleased { seq });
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
                    atomics_hook
                        .right_down_active
                        .store(true, Ordering::Relaxed);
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
}
