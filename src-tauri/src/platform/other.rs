use crate::state::MruState;
use std::path::Path;
use std::sync::{Arc, Mutex};

pub fn is_ableton_running() -> bool {
    false
}

pub fn is_ableton_active() -> bool {
    true
}

pub fn focus_ableton_main_window() {}

pub fn is_shift_physically_down() -> bool {
    false
}

pub fn close_top_plugin_window_mru(_mru: &Arc<Mutex<MruState>>) -> bool {
    false
}

pub fn close_all_plugin_windows(_mru: &Arc<Mutex<MruState>>) -> usize {
    0
}

pub fn trigger_ableton_browser_load(_query: &str, _delay_ms: u64, _result_index: u32) {}

pub fn open_path_in_file_manager(dir: &Path) {
    let _ = std::process::Command::new("xdg-open").arg(dir).spawn();
}
