// Beam — a pure-Rust desktop app for peer-to-peer file transfer. No webview, no JS,
// no cloud: one self-contained binary. The GUI is egui/eframe; all the networking is
// the same transfer core (src/transfer.rs) — a plain TCP socket between two machines.
//
// The UI runs on the main thread; each transfer runs on a background thread and
// reports back over a channel (progress / metadata / done / error), which the UI
// drains every frame. Nothing blocks the window.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod transfer;

use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::thread;

use eframe::egui;

/// Messages a worker thread sends back to the UI.
enum Msg {
    Progress(u64, u64),            // done, total
    Incoming(String, u64),         // receiver learned name + size
    Done(String),                  // a human "where it went" line
    Error(String),
}

#[derive(PartialEq)]
enum Tab { Send, Receive }

struct Beam {
    tab: Tab,
    // send
    send_file: Option<PathBuf>,
    address: String,               // shown to the sender / typed by the receiver
    // receive
    recv_address: String,
    out_dir: PathBuf,
    // shared live state
    status: String,
    sub: String,
    progress: f32,
    rx: Option<Receiver<Msg>>,     // the current transfer's channel
}

impl Default for Beam {
    fn default() -> Self {
        let out_dir = dirs_download().unwrap_or_else(|| PathBuf::from("."));
        Beam {
            tab: Tab::Send,
            send_file: None,
            address: String::new(),
            recv_address: String::new(),
            out_dir,
            status: String::new(),
            sub: String::new(),
            progress: 0.0,
            rx: None,
        }
    }
}

impl Beam {
    /// SENDER: bind a socket, show the address, serve the file on a worker thread.
    fn start_send(&mut self, ctx: &egui::Context) {
        let Some(path) = self.send_file.clone() else { return };
        let listener = match TcpListener::bind("0.0.0.0:0") {
            Ok(l) => l,
            Err(e) => { self.status = "Couldn't open a socket".into(); self.sub = e.to_string(); return }
        };
        let port = listener.local_addr().map(|a| a.port()).unwrap_or(0);
        let ip = local_ip().unwrap_or_else(|| "127.0.0.1".into());
        self.address = format!("{ip}:{port}");
        self.status = "Waiting for the other machine to connect…".into();
        self.sub = "share the address above — they enter it in Receive.".into();
        self.progress = 0.0;

        let (tx, rx) = std::sync::mpsc::channel();
        self.rx = Some(rx);
        let ctx = ctx.clone();
        thread::spawn(move || {
            let res = transfer::send_file(&listener, &path, &|d, t| {
                let _ = tx.send(Msg::Progress(d, t));
                ctx.request_repaint();
            });
            match res {
                Ok(()) => { let _ = tx.send(Msg::Done("the other machine has it.".into())); }
                Err(e) => { let _ = tx.send(Msg::Error(e.to_string())); }
            }
            ctx.request_repaint();
        });
    }

    /// RECEIVER: connect to the sender's address, pull + verify the file on a worker.
    fn start_receive(&mut self, ctx: &egui::Context) {
        let address = self.recv_address.trim().to_string();
        if address.is_empty() { self.status = "Enter the sender's address first".into(); return }
        let out = self.out_dir.clone();
        self.status = "Connecting…".into();
        self.sub = address.clone();
        self.progress = 0.0;

        let (tx, rx) = std::sync::mpsc::channel();
        self.rx = Some(rx);
        let ctx = ctx.clone();
        let tx2 = tx.clone();
        thread::spawn(move || {
            let ctx2 = ctx.clone();
            let res = transfer::receive_file(
                &address, &out,
                &move |m| { let _ = tx2.send(Msg::Incoming(m.name.clone(), m.size)); ctx2.request_repaint(); },
                &|d, t| { let _ = tx.send(Msg::Progress(d, t)); ctx.request_repaint(); },
            );
            match res {
                Ok(p) => { let _ = tx.send(Msg::Done(format!("saved to {}", p.display()))); }
                Err(e) => { let _ = tx.send(Msg::Error(e.to_string())); }
            }
            ctx.request_repaint();
        });
    }

    /// Drain any messages the worker has sent since last frame.
    fn pump(&mut self) {
        if let Some(rx) = &self.rx {
            while let Ok(msg) = rx.try_recv() {
                match msg {
                    Msg::Progress(d, t) => {
                        self.progress = if t > 0 { d as f32 / t as f32 } else { 0.0 };
                        self.status = "Transferring…".into();
                        self.sub = format!("{} of {}", fmt_bytes(d), fmt_bytes(t));
                    }
                    Msg::Incoming(name, size) => {
                        self.status = format!("Receiving {name}");
                        self.sub = fmt_bytes(size);
                    }
                    Msg::Done(where_) => { self.progress = 1.0; self.status = "Done ✓".into(); self.sub = where_; }
                    Msg::Error(e) => { self.status = "Transfer failed".into(); self.sub = e; }
                }
            }
        }
    }
}

impl eframe::App for Beam {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.pump();

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.add_space(14.0);
            ui.vertical_centered(|ui| {
                ui.label(egui::RichText::new("⤳").size(30.0).color(egui::Color32::from_rgb(110, 168, 255)));
                ui.label(egui::RichText::new("Beam").size(26.0).italics());
                ui.label(egui::RichText::new("send a file straight to another machine · no cloud, no account")
                    .size(11.0).color(egui::Color32::from_gray(130)));
            });
            ui.add_space(16.0);

            // tabs
            ui.horizontal(|ui| {
                ui.add_space((ui.available_width() - 200.0) / 2.0);
                if ui.selectable_label(self.tab == Tab::Send, "  Send  ").clicked() { self.tab = Tab::Send; }
                if ui.selectable_label(self.tab == Tab::Receive, "  Receive  ").clicked() { self.tab = Tab::Receive; }
            });
            ui.add_space(14.0);

            match self.tab {
                Tab::Send => self.ui_send(ui, ctx),
                Tab::Receive => self.ui_receive(ui, ctx),
            }

            // shared status + progress
            if !self.status.is_empty() {
                ui.add_space(18.0);
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.label(&self.status);
                    ui.add(egui::ProgressBar::new(self.progress).desired_height(6.0));
                    if !self.sub.is_empty() {
                        ui.label(egui::RichText::new(&self.sub).size(11.0).color(egui::Color32::from_gray(120)));
                    }
                });
            }

            // footer
            ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| {
                ui.add_space(8.0);
                ui.label(egui::RichText::new("peer to peer · your files never touch a server")
                    .size(10.0).color(egui::Color32::from_gray(95)));
                ui.label(egui::RichText::new("© 2026 Ankur Sinha").size(10.0).color(egui::Color32::from_gray(95)));
            });
        });
    }
}

impl Beam {
    fn ui_send(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let label = match &self.send_file {
            Some(p) => format!("Sending  {}", p.file_name().and_then(|n| n.to_str()).unwrap_or("file")),
            None => "Choose a file to send".into(),
        };
        if ui.add_sized([ui.available_width(), 56.0], egui::Button::new(label)).clicked() {
            if let Some(p) = rfd::FileDialog::new().set_title("Choose a file to send").pick_file() {
                self.send_file = Some(p);
                self.start_send(ctx);
            }
        }
        if !self.address.is_empty() {
            ui.add_space(12.0);
            ui.vertical_centered(|ui| {
                ui.label(egui::RichText::new("the other machine connects to").size(10.0).color(egui::Color32::from_gray(120)));
                ui.label(egui::RichText::new(&self.address).size(20.0).monospace().color(egui::Color32::from_rgb(110, 168, 255)));
                if ui.button("Copy address").clicked() {
                    ctx.copy_text(self.address.clone());
                }
            });
        }
    }

    fn ui_receive(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.label(egui::RichText::new("Sender's address").size(12.0).color(egui::Color32::from_gray(130)));
        ui.add(egui::TextEdit::singleline(&mut self.recv_address).hint_text("e.g. 192.168.1.42:54213").desired_width(f32::INFINITY));
        ui.add_space(10.0);
        ui.label(egui::RichText::new("Save into").size(12.0).color(egui::Color32::from_gray(130)));
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(self.out_dir.display().to_string()).monospace().size(12.0));
            if ui.button("Change").clicked() {
                if let Some(d) = rfd::FileDialog::new().set_title("Where should received files go?").pick_folder() {
                    self.out_dir = d;
                }
            }
        });
        ui.add_space(14.0);
        if ui.add_sized([ui.available_width(), 42.0], egui::Button::new("Receive file")).clicked() {
            self.start_receive(ctx);
        }
    }
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([460.0, 620.0])
            .with_min_inner_size([380.0, 520.0])
            .with_title("Beam"),
        ..Default::default()
    };
    eframe::run_native("Beam", options, Box::new(|cc| {
        // a calm dark theme
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        Ok(Box::new(Beam::default()))
    }))
}

// ---- helpers ----------------------------------------------------------------

/// Best-effort local IP (the address a peer on the same network reaches us at).
fn local_ip() -> Option<String> {
    use std::net::UdpSocket;
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("8.8.8.8:80").ok()?; // no packets sent; just picks the outbound interface
    sock.local_addr().ok().map(|a| a.ip().to_string())
}

/// The OS Downloads folder, cross-platform, without pulling in the `dirs` crate.
fn dirs_download() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    { std::env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join("Downloads")) }
    #[cfg(not(target_os = "windows"))]
    { std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Downloads")) }
}

fn fmt_bytes(n: u64) -> String {
    if n < 1024 { return format!("{n} B"); }
    let units = ["KB", "MB", "GB", "TB"];
    let mut v = n as f64; let mut i = 0;
    while v >= 1024.0 && i < units.len() - 1 { v /= 1024.0; i += 1; }
    format!("{v:.1} {}", units[i])
}
