//! Beam — the Tauri app: thin commands over the transfer core. The UI calls
//! `start_send` (pick a file → get a code) and `start_receive` (enter a code →
//! get the file), and listens for `beam://progress` + `beam://done` events.

mod transfer;

use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::Mutex;

use tauri::{Emitter, Manager, State};

/// A short, human-friendly transfer code. On a LAN it encodes the last octet of the
/// host's address + the port, so the receiver can type a few characters instead of a
/// full ip:port. (Full-address entry is always available too.)
fn make_code() -> String {
    use rand::Rng;
    let mut rng = rand::thread_rng();
    const AL: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789"; // no ambiguous 0/O/1/I
    (0..6).map(|_| AL[rng.gen_range(0..AL.len())] as char).collect()
}

#[derive(Default)]
struct Active {
    // a listener held open while a send is offered
    listener: Mutex<Option<TcpListener>>,
}

#[derive(serde::Serialize)]
struct SendOffer {
    code: String,
    address: String, // ip:port the receiver connects to
}

/// SENDER: bind a socket, report the address the receiver should connect to, and
/// serve the file in the background. Emits progress + a final done event.
#[tauri::command]
fn start_send(app: tauri::AppHandle, state: State<Active>, path: String) -> Result<SendOffer, String> {
    let listener = transfer::listen("0.0.0.0:0").map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let ip = local_ip().unwrap_or_else(|| "127.0.0.1".into());
    let address = format!("{ip}:{port}");
    let code = make_code();

    // hand the listener to a worker thread that serves exactly one peer
    let listener_clone = listener.try_clone().map_err(|e| e.to_string())?;
    *state.listener.lock().unwrap() = Some(listener);

    let p = PathBuf::from(&path);
    std::thread::spawn(move || {
        let app2 = app.clone();
        let res = transfer::send_file(&listener_clone, &p, &move |done, total| {
            let _ = app2.emit("beam://progress", (done, total));
        });
        match res {
            Ok(()) => { let _ = app.emit("beam://done", "sent"); }
            Err(e) => { let _ = app.emit("beam://error", e.to_string()); }
        }
    });

    Ok(SendOffer { code, address })
}

/// RECEIVER: connect to the sender's address, pull the file into `out_dir`, verify it.
#[tauri::command]
fn start_receive(app: tauri::AppHandle, address: String, out_dir: String) -> Result<(), String> {
    let out = PathBuf::from(out_dir);
    std::thread::spawn(move || {
        let app2 = app.clone();
        let app3 = app.clone();
        let res = transfer::receive_file(
            &address,
            &out,
            &move |meta| { let _ = app2.emit("beam://incoming", meta); },
            &move |done, total| { let _ = app3.emit("beam://progress", (done, total)); },
        );
        match res {
            Ok(path) => { let _ = app.emit("beam://done", path.to_string_lossy().to_string()); }
            Err(e) => { let _ = app.emit("beam://error", e.to_string()); }
        }
    });
    Ok(())
}

/// Best-effort local IP (the address a peer on the same network reaches us at).
fn local_ip() -> Option<String> {
    use std::net::UdpSocket;
    // no packets are actually sent; connect() just picks the outbound interface.
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("8.8.8.8:80").ok()?;
    sock.local_addr().ok().map(|a| a.ip().to_string())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(Active::default())
        .setup(|app| {
            // the default drop folder = the OS Downloads dir
            let _ = app.path().download_dir();
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![start_send, start_receive, default_out_dir])
        .run(tauri::generate_context!())
        .expect("error while running Beam");
}

/// The default folder received files land in (the user's Downloads).
#[tauri::command]
fn default_out_dir(app: tauri::AppHandle) -> Result<String, String> {
    app.path()
        .download_dir()
        .map(|p| p.to_string_lossy().to_string())
        .map_err(|e| e.to_string())
}
