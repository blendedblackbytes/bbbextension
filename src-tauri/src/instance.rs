use crate::state::HookAtomics;
use crate::window;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::thread;
use std::time::Duration;
use tauri::AppHandle;

pub const INSTANCE_LOCK_ADDR: &str = "127.0.0.1:41956";
const WAKE_TOKEN: &[u8] = b"WAKE\n";

/// Binds the single-instance TCP guard.
/// If another instance is already running and this process was launched by the user
/// (not via `--from-ableton`), notifies the existing instance to surface its UI.
pub fn acquire_or_wake(launched_from_ableton: bool) -> Option<TcpListener> {
    match TcpListener::bind(INSTANCE_LOCK_ADDR) {
        Ok(listener) => Some(listener),
        Err(_) => {
            if !launched_from_ableton {
                if let Ok(addr) = INSTANCE_LOCK_ADDR.parse::<SocketAddr>() {
                    if let Ok(mut stream) =
                        TcpStream::connect_timeout(&addr, Duration::from_millis(250))
                    {
                        let _ = stream.set_write_timeout(Some(Duration::from_millis(250)));
                        let _ = stream.write_all(WAKE_TOKEN);
                        let _ = stream.flush();
                    }
                }
            }
            None
        }
    }
}

/// Holds the single-instance listener open for the lifetime of the app.
/// Note: BBB_Bridge probes port 41956 by connecting and immediately closing without writing,
/// so only connections sending `WAKE` open the settings window.
pub fn spawn_wake_listener(listener: TcpListener, app: AppHandle, atomics: Arc<HookAtomics>) {
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut s = stream;
            let _ = s.set_read_timeout(Some(Duration::from_millis(150)));
            let mut buf = [0u8; 16];
            if let Ok(n) = s.read(&mut buf) {
                if n >= 4 && &buf[..4] == b"WAKE" {
                    window::open_settings_window(&app, &atomics);
                }
            }
        }
    });
}
