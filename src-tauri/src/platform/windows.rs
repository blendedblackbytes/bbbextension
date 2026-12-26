use crate::state::{lock_unpoison, MruState};
use std::collections::HashSet;
use std::mem::{size_of, zeroed};
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{CloseHandle, BOOL, HWND, INVALID_HANDLE_VALUE, LPARAM};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
    KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, VK_BACK, VK_CONTROL, VK_DOWN, VK_RETURN, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, EnumWindows, GetClassNameW, GetForegroundWindow, GetWindow,
    GetWindowLongW, GetWindowTextW, GetWindowThreadProcessId, IsWindow, IsWindowVisible,
    PostMessageW, SetForegroundWindow, GWL_STYLE, GW_OWNER, WM_CLOSE, WS_CAPTION, WS_CHILD,
};

const PID_CACHE_TTL: Duration = Duration::from_millis(750);

static ABLETON_PID_CACHE: OnceLock<Mutex<(Instant, Vec<u32>)>> = OnceLock::new();

fn snapshot_ableton_pids() -> Vec<u32> {
    let mut pids = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE || snap.is_null() {
            return pids;
        }
        let mut entry: PROCESSENTRY32W = zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;

        if Process32FirstW(snap, &mut entry) != 0 {
            loop {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let name = String::from_utf16_lossy(&entry.szExeFile[..len]).to_lowercase();
                if name.starts_with("ableton live") && name.ends_with(".exe") {
                    pids.push(entry.th32ProcessID);
                }
                if Process32NextW(snap, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
    }
    pids
}

fn cached_ableton_pids(force_refresh: bool) -> Vec<u32> {
    let cache = ABLETON_PID_CACHE.get_or_init(|| {
        Mutex::new((
            Instant::now()
                .checked_sub(Duration::from_secs(10))
                .unwrap_or_else(Instant::now),
            Vec::new(),
        ))
    });
    if !force_refresh {
        let guard = lock_unpoison(cache);
        if guard.0.elapsed() < PID_CACHE_TTL {
            return guard.1.clone();
        }
    }
    let fresh = snapshot_ableton_pids();
    let mut guard = lock_unpoison(cache);
    guard.0 = Instant::now();
    guard.1 = fresh.clone();
    fresh
}

unsafe fn get_hwnd_class(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let len = GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..len as usize])
}

unsafe fn get_hwnd_title(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..len as usize])
}

pub fn is_ableton_running() -> bool {
    !cached_ableton_pids(true).is_empty()
}

pub fn is_ableton_active() -> bool {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return false;
        }

        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);

        let pids = cached_ableton_pids(false);
        if pid != 0 && pids.contains(&pid) {
            return true;
        }

        let class_name = get_hwnd_class(hwnd);
        if class_name == "Ableton Live Window Class" || class_name.contains("Ableton") {
            let _ = cached_ableton_pids(true);
            return true;
        }
        // Out-of-process bridged VST hosts (only when Ableton is actually running)
        if class_name.contains("Vst") && !pids.is_empty() {
            return true;
        }

        // Handle newly launched Ableton process before PID cache TTL expires
        if pid != 0 && pids.is_empty() {
            let title = get_hwnd_title(hwnd);
            if title.contains("Ableton Live") {
                let fresh = cached_ableton_pids(true);
                return fresh.contains(&pid);
            }
        }

        false
    }
}

pub fn focus_ableton_main_window() {
    let mut pids = cached_ableton_pids(false);
    if pids.is_empty() {
        pids = cached_ableton_pids(true);
    }
    if pids.is_empty() {
        return;
    }

    struct FocusCtx {
        pids: Vec<u32>,
        exact_main: HWND,
        fallback: HWND,
    }

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        if IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        let ctx = &mut *(lparam as *mut FocusCtx);
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 || !ctx.pids.contains(&pid) {
            return 1;
        }

        let class_name = get_hwnd_class(hwnd);
        if class_name == "Ableton Live Window Class" {
            ctx.exact_main = hwnd;
            return 0;
        }
        if ctx.fallback.is_null() {
            let title = get_hwnd_title(hwnd);
            if title.contains("Ableton Live") {
                ctx.fallback = hwnd;
            }
        }
        1
    }

    unsafe {
        let mut ctx = FocusCtx {
            pids,
            exact_main: std::ptr::null_mut(),
            fallback: std::ptr::null_mut(),
        };
        EnumWindows(Some(enum_cb), (&mut ctx as *mut FocusCtx) as LPARAM);
        let target = if !ctx.exact_main.is_null() {
            ctx.exact_main
        } else {
            ctx.fallback
        };
        if !target.is_null() {
            let mut target_pid: u32 = 0;
            GetWindowThreadProcessId(target, &mut target_pid);
            if target_pid != 0 {
                AllowSetForegroundWindow(target_pid);
            }
            SetForegroundWindow(target);
        }
    }
}

pub fn is_shift_physically_down() -> bool {
    unsafe { (GetAsyncKeyState(VK_SHIFT as i32) as u16 & 0x8000) != 0 }
}

fn is_ableton_modal_dialog_focused() -> bool {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return false;
        }
        let class_name = get_hwnd_class(hwnd);
        if class_name == "#32770" {
            return true;
        }

        let title = get_hwnd_title(hwnd);
        let tl = title.trim().to_lowercase();
        matches!(
            tl.as_str(),
            "preferences"
                | "options"
                | "export audio/video"
                | "about ableton live"
                | "ableton live"
        )
    }
}

fn is_ableton_plugin_hwnd(hwnd: HWND, ableton_pids: &[u32]) -> bool {
    unsafe {
        if hwnd.is_null() || IsWindowVisible(hwnd) == 0 {
            return false;
        }
        let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
        if (style & WS_CHILD) != 0 {
            return false;
        }

        let class_name = get_hwnd_class(hwnd);
        let title = get_hwnd_title(hwnd);
        let title_trimmed = title.trim();

        if title_trimmed.contains("Ableton Live") || class_name == "#32770" {
            return false;
        }
        if class_name == "Ableton Live Window Class" {
            return false;
        }
        if class_name.contains("Vst") && !ableton_pids.is_empty() {
            return true;
        }

        if !ableton_pids.is_empty() {
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if ableton_pids.contains(&pid) {
                let has_caption = (style & WS_CAPTION) == WS_CAPTION;
                if !has_caption || title_trimmed.is_empty() {
                    return false;
                }
                let cl = class_name.to_lowercase();
                if cl.starts_with("tooltips") || cl.contains("ime") || cl.contains("gdi+") {
                    return false;
                }
                let tl = title_trimmed.to_lowercase();
                if matches!(
                    tl.as_str(),
                    "preferences"
                        | "options"
                        | "export audio/video"
                        | "about ableton live"
                        | "live"
                ) {
                    return false;
                }
                return true;
            }
        }
        false
    }
}

pub fn enumerate_ableton_plugin_hwnds() -> (Vec<usize>, Option<usize>) {
    let ableton_pids = cached_ableton_pids(false);
    if ableton_pids.is_empty() {
        return (Vec::new(), None);
    }

    struct CollectCtx {
        ableton_pids: Vec<u32>,
        hwnds: Vec<usize>,
    }

    unsafe extern "system" fn collect_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam as *mut CollectCtx);
        if is_ableton_plugin_hwnd(hwnd, &ctx.ableton_pids) {
            ctx.hwnds.push(hwnd as usize);
        }
        1
    }

    unsafe {
        let mut ctx = CollectCtx {
            ableton_pids,
            hwnds: Vec::new(),
        };
        EnumWindows(Some(collect_cb), (&mut ctx as *mut CollectCtx) as LPARAM);

        let fg = GetForegroundWindow();
        let fg_plugin = if !fg.is_null() {
            let fg_id = fg as usize;
            if ctx.hwnds.contains(&fg_id) {
                Some(fg_id)
            } else {
                let owner = GetWindow(fg, GW_OWNER);
                let owner_id = owner as usize;
                if !owner.is_null() && ctx.hwnds.contains(&owner_id) {
                    Some(owner_id)
                } else {
                    None
                }
            }
        } else {
            None
        };

        (ctx.hwnds, fg_plugin)
    }
}

pub fn apply_mru_snapshot(
    mru: &mut MruState,
    open_z_order: &[usize],
    fg_plugin: Option<usize>,
    allow_focus_promote: bool,
) {
    let now = Instant::now();
    mru.recently_closed
        .retain(|_, closed_at| now.duration_since(*closed_at) < Duration::from_millis(750));

    let open_set: HashSet<usize> = open_z_order
        .iter()
        .copied()
        .filter(|id| !mru.recently_closed.contains_key(id))
        .collect();

    mru.stack.retain(|id| open_set.contains(id));

    for &id in open_z_order.iter().rev() {
        if open_set.contains(&id) && !mru.stack.contains(&id) {
            mru.stack.push(id);
        }
    }

    let in_post_close_grace = mru
        .last_close_action
        .map(|t| now.duration_since(t) < Duration::from_millis(180))
        .unwrap_or(false);

    if allow_focus_promote && !in_post_close_grace {
        if let Some(fg_id) = fg_plugin {
            if open_set.contains(&fg_id) && mru.stack.last().copied() != Some(fg_id) {
                mru.stack.retain(|&id| id != fg_id);
                mru.stack.push(fg_id);
            }
        }
    }
}

fn post_close_hwnd(hwnd_id: usize) {
    unsafe {
        let hwnd = hwnd_id as HWND;
        if !hwnd.is_null() && IsWindow(hwnd) != 0 {
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
        }
    }
}

fn is_focus_vacuum_with_ableton_running() -> bool {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() || IsWindowVisible(hwnd) == 0 {
            return !cached_ableton_pids(false).is_empty();
        }
        false
    }
}

pub fn close_top_plugin_window_mru(mru_lock: &Arc<Mutex<MruState>>) -> bool {
    if (!is_ableton_active() && !is_focus_vacuum_with_ableton_running())
        || is_ableton_modal_dialog_focused()
    {
        return false;
    }
    // Enumerate Win32 windows OUTSIDE any mutex lock
    let (open_z, fg) = enumerate_ableton_plugin_hwnds();
    let target = {
        let mut mru = lock_unpoison(mru_lock);
        apply_mru_snapshot(&mut mru, &open_z, fg, true);
        if let Some(id) = mru.stack.pop() {
            let now = Instant::now();
            mru.recently_closed.insert(id, now);
            mru.last_close_action = Some(now);
            Some(id)
        } else {
            None
        }
    };
    if let Some(id) = target {
        post_close_hwnd(id);
        return true;
    }
    false
}

pub fn close_all_plugin_windows(mru_lock: &Arc<Mutex<MruState>>) -> usize {
    if (!is_ableton_active() && !is_focus_vacuum_with_ableton_running())
        || is_ableton_modal_dialog_focused()
    {
        return 0;
    }
    let (open_z, fg) = enumerate_ableton_plugin_hwnds();
    let targets: Vec<usize> = {
        let mut mru = lock_unpoison(mru_lock);
        apply_mru_snapshot(&mut mru, &open_z, fg, false);
        let list: Vec<usize> = mru.stack.drain(..).rev().collect();
        let now = Instant::now();
        for &id in &list {
            mru.recently_closed.insert(id, now);
        }
        if !list.is_empty() {
            mru.last_close_action = Some(now);
        }
        list
    };
    let count = targets.len();
    for id in targets {
        post_close_hwnd(id);
    }
    if count > 0 {
        focus_ableton_main_window();
    }
    count
}

fn win_send_inputs(inputs: &[INPUT]) {
    unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            size_of::<INPUT>() as i32,
        );
    }
}

fn win_vk_input(vk: u16, key_up: bool) -> INPUT {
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

fn win_unicode_input(code_unit: u16, key_up: bool) -> INPUT {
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

pub fn trigger_ableton_browser_load(query: &str, delay_ms: u64, result_index: u32) {
    focus_ableton_main_window();
    thread::sleep(Duration::from_millis(95));

    win_send_inputs(&[
        win_vk_input(VK_CONTROL, false),
        win_vk_input(0x46, false),
        win_vk_input(0x46, true),
        win_vk_input(VK_CONTROL, true),
    ]);
    thread::sleep(Duration::from_millis(120));

    win_send_inputs(&[
        win_vk_input(VK_CONTROL, false),
        win_vk_input(0x41, false),
        win_vk_input(0x41, true),
        win_vk_input(VK_CONTROL, true),
    ]);
    thread::sleep(Duration::from_millis(30));

    win_send_inputs(&[win_vk_input(VK_BACK, false), win_vk_input(VK_BACK, true)]);
    thread::sleep(Duration::from_millis(40));

    for unit in query.encode_utf16() {
        win_send_inputs(&[
            win_unicode_input(unit, false),
            win_unicode_input(unit, true),
        ]);
        thread::sleep(Duration::from_millis(4));
    }

    thread::sleep(Duration::from_millis(delay_ms));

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

pub fn open_path_in_file_manager(dir: &Path) {
    let _ = std::process::Command::new("explorer").arg(dir).spawn();
}
