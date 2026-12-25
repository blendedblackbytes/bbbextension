use crate::state::MruState;
use enigo::{Direction, Enigo, Key, Keyboard, Settings};
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

pub fn is_ableton_running() -> bool {
    Command::new("pgrep")
        .args(["-x", "Live"])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

pub fn is_ableton_active() -> bool {
    if let Ok(out) = Command::new("osascript")
        .args([
            "-e",
            "tell application \"System Events\" to get name of first application process whose frontmost is true",
        ])
        .output()
    {
        let name = String::from_utf8_lossy(&out.stdout);
        let trimmed = name.trim();
        return trimmed == "Live" || trimmed.starts_with("Ableton Live");
    }
    false
}

pub fn focus_ableton_main_window() {
    let script = r#"
    tell application "System Events"
        repeat with p in (every application process whose name is "Live" or name starts with "Ableton Live")
            set frontmost of p to true
            exit repeat
        end repeat
    end tell
    "#;
    let _ = Command::new("osascript").args(["-e", script]).output();
}

pub fn is_shift_physically_down() -> bool {
    false
}

pub fn close_top_plugin_window_mru(_mru: &Arc<Mutex<MruState>>) -> bool {
    let script = r#"
    tell application "System Events"
        set frontApp to name of first application process whose frontmost is true
        if frontApp is "Live" or frontApp starts with "Ableton Live" then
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

pub fn close_all_plugin_windows(_mru: &Arc<Mutex<MruState>>) -> usize {
    let script = r#"
    tell application "System Events"
        set frontApp to name of first application process whose frontmost is true
        set closedCount to 0
        if frontApp is "Live" or frontApp starts with "Ableton Live" then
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

pub fn trigger_ableton_browser_load(query: &str, delay_ms: u64, result_index: u32) {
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

pub fn open_path_in_file_manager(dir: &Path) {
    let _ = Command::new("open").arg(dir).spawn();
}
