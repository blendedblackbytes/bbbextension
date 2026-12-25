use crate::config::{AppConfig, CatalogItem};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

pub fn lock_unpoison<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

// =========================================================================
// Lock-Free Hook Atomics + Isolated Config & MRU States (Zero Deadlocks!)
// =========================================================================

pub struct HookAtomics {
    epoch: Instant,
    pub mouse_x: AtomicI64,
    pub mouse_y: AtomicI64,
    pub alt_pressed: AtomicBool,
    pub shift_pressed: AtomicBool,
    pub esc_is_down: AtomicBool,
    pub esc_press_seq: AtomicU64,
    pub esc_suppressed_seq: AtomicU64,
    pub editing_mode: AtomicBool,
    pub radial_visible: AtomicBool,
    pub settings_visible: AtomicBool,
    // Config mirrors for lock-free reads inside OS hook
    pub trigger_mode: AtomicU8, // 0 = middle_click, 1 = alt_right_click
    pub esc_closes_plugin: AtomicBool,
    pub close_all_mode: AtomicU8, // 0 = shift_esc, 1 = hold_esc, 2 = disabled
    pub sync_with_ableton: AtomicBool,
    // Click gesture tracking
    pub mid_down_active: AtomicBool,
    pub mid_down_x: AtomicI64,
    pub mid_down_y: AtomicI64,
    pub mid_down_ms: AtomicU64,
    pub right_down_active: AtomicBool,
    pub right_down_x: AtomicI64,
    pub right_down_y: AtomicI64,
    pub right_down_ms: AtomicU64,
}

impl HookAtomics {
    pub fn new(cfg: &AppConfig) -> Self {
        let s = Self {
            epoch: Instant::now(),
            mouse_x: AtomicI64::new(500),
            mouse_y: AtomicI64::new(500),
            alt_pressed: AtomicBool::new(false),
            shift_pressed: AtomicBool::new(false),
            esc_is_down: AtomicBool::new(false),
            esc_press_seq: AtomicU64::new(0),
            esc_suppressed_seq: AtomicU64::new(0),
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

    pub fn sync_from_config(&self, cfg: &AppConfig) {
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
        self.sync_with_ableton
            .store(cfg.sync_with_ableton, Ordering::Relaxed);
    }

    pub fn elapsed_ms(&self) -> u64 {
        self.epoch.elapsed().as_millis() as u64
    }

    /// Marks `seq` as suppressed (handled by app UI or hold-to-close-all).
    /// Returns `true` if this call was the first to claim suppression for `seq`.
    pub fn claim_esc_suppression(&self, seq: u64) -> bool {
        self.esc_suppressed_seq.swap(seq, Ordering::AcqRel) != seq
    }

    pub fn is_esc_suppressed(&self, seq: u64) -> bool {
        self.esc_suppressed_seq.load(Ordering::Acquire) == seq
    }
}

#[derive(Default)]
pub struct MruState {
    pub stack: Vec<usize>,
    pub recently_closed: HashMap<usize, Instant>,
    pub last_close_action: Option<Instant>,
}

pub struct AppState {
    pub config: Mutex<AppConfig>,
    pub catalog_cache: Mutex<Option<(Instant, Vec<CatalogItem>)>>,
    pub catalog_build_lock: Mutex<()>,
    pub radial_bounds: Arc<Mutex<Option<(i32, i32, u32, u32)>>>,
    pub atomics: Arc<HookAtomics>,
    pub mru: Arc<Mutex<MruState>>,
}

pub enum HookAction {
    ToggleRadial { x: f64, y: f64 },
    EscPressed { shift: bool, seq: u64 },
    EscReleased { seq: u64 },
}
