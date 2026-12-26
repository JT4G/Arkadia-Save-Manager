//! Arkadia Save Manager, a deliberately restricted Windows preview.
#![cfg_attr(windows, windows_subsystem = "windows")]

use eframe::egui;
use gta6save::{arkadia, victory::Emu};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};

const APP_TITLE: &str = concat!("Arkadia Save Manager v", env!("CARGO_PKG_VERSION_MAJOR"), ".", env!("CARGO_PKG_VERSION_MINOR"));
const WINDOW_TITLE: &str = concat!("Arkadia Save Manager v", env!("CARGO_PKG_VERSION_MAJOR"), ".", env!("CARGO_PKG_VERSION_MINOR"), " - Created by JT4G");
const JT4G_URL: &str = "https://jt4g.com";

/// Open the fixed homepage in the default browser only when the user clicks the link.
fn open_homepage() -> std::io::Result<()> {
    #[cfg(windows)]
    {
        let root = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        std::process::Command::new(root.join("explorer.exe")).arg(JT4G_URL).spawn().map(|_| ())
    }
    #[cfg(not(windows))]
    {
        std::process::Command::new("xdg-open").arg(JT4G_URL).spawn().map(|_| ())
    }
}

enum Event {
    Log(String),
    Done(gta6save::Result<arkadia::Export>),
}

struct Arkadia {
    gamertag: String,
    folder: Option<PathBuf>,
    target: Emu,
    agreed: bool,
    rx: Option<Receiver<Event>>,
    log: Vec<String>,
    status: String,
    output: Option<PathBuf>,
}

impl Default for Arkadia {
    fn default() -> Self {
        Self {
            gamertag: String::new(), folder: None, target: Emu::Vodka, agreed: false,
            rx: None, log: Vec::new(), status: "Ready".into(), output: None,
        }
    }
}

impl Arkadia {
    fn start(&mut self) {
        let Some(out) = self.folder.clone() else { return; };
        let expected = self.gamertag.trim().to_string();
        let target = self.target;
        let (tx, rx) = channel();
        self.rx = Some(rx);
        self.log.clear();
        self.output = None;
        self.status = "Reading Xbox cloud saves...".into();
        std::thread::spawn(move || {
            let result = arkadia::download_and_export(&expected, &out, target, &mut |s| {
                let _ = tx.send(Event::Log(s.to_owned()));
            });
            let _ = tx.send(Event::Done(result));
        });
    }
    fn poll(&mut self) {
        let mut end = false;
        if let Some(rx) = &self.rx {
            loop {
                match rx.try_recv() {
                    Ok(Event::Log(s)) => self.log.push(s),
                    Ok(Event::Done(Ok(out))) => {
                        self.status = format!("Exported {} verified story save(s); {} skipped.", out.count, out.skipped.len());
                        self.log.extend(out.skipped);
                        self.output = Some(out.dir);
                        end = true;
                        break;
                    }
                    Ok(Event::Done(Err(e))) => {
                        self.status = "Stopped without changing Xbox or emulator saves.".into();
                        self.log.push(e.to_string());
                        end = true;
                        break;
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        self.status = "Worker stopped. Check the log and backup folder.".into();
                        end = true;
                        break;
                    }
                }
            }
        }
        if end { self.rx = None; }
    }
}

impl eframe::App for Arkadia {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.poll();
        let busy = self.rx.is_some();
        ui.horizontal_wrapped(|ui| {
            ui.heading(format!("{APP_TITLE} - Created by"));
            if ui.link(egui::RichText::new("JT4G").heading()).on_hover_text(JT4G_URL).clicked() {
                if let Err(e) = open_homepage() {
                    self.log.push(format!("Could not open {JT4G_URL}: {e}"));
                }
            }
        });
        ui.label(egui::RichText::new("Xbox retail → PC emulator • preview").color(egui::Color32::from_rgb(95, 205, 180)));
        ui.separator();
        ui.label("Download your own GTA VI story saves. The Xbox cloud is read-only; output goes to a new folder.");
        ui.label("Unofficial Xbox app sign-in. Account/service compatibility is not guaranteed. No password or device code is requested.");
        ui.add_space(8.0);
        ui.add_enabled_ui(!busy, |ui| {
            ui.label("Expected Xbox gamertag");
            ui.text_edit_singleline(&mut self.gamertag);
            ui.label("Sign into the official Xbox app first. Arkadia stops if the gamertag differs.");
            ui.add_space(8.0);
            ui.label("PC emulator");
            egui::ComboBox::from_id_salt("emulator").selected_text(self.target.display()).show_ui(ui, |ui| {
                for emu in Emu::ALL { ui.selectable_value(&mut self.target, emu, emu.display()); }
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("Choose backup folder").clicked() {
                    if let Some(p) = rfd::FileDialog::new().pick_folder() { self.folder = Some(p); }
                }
                if let Some(p) = &self.folder { ui.label(p.display().to_string()); }
            });
            ui.label("Choose a private local folder, not your emulator data directory.");
            ui.checkbox(&mut self.agreed, "I understand this is an unofficial, read-only cloud download.");
            let able = self.agreed && !self.gamertag.trim().is_empty() && self.folder.is_some() && cfg!(windows);
            if ui.add_enabled(able, egui::Button::new("Download and verify saves")).clicked() { self.start(); }
        });
        ui.separator();
        if busy {
            ui.spinner();
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(150));
        }
        ui.strong(&self.status);
        if let Some(p) = &self.output {
            ui.label(format!("Output: {}", p.display()));
            ui.label("Keep Xbox-original-backup.zip private. PC-story-saves.zip is a staging archive. Read READ-ME.txt before importing.");
        }
        egui::ScrollArea::vertical().stick_to_bottom(true).show(ui, |ui| {
            for line in &self.log { ui.label(line); }
        });

    }
}

fn main() -> eframe::Result {
    // Non-network smoke test used by the Windows build, never signs in or reads saves.
    if std::env::args_os().len() > 1 {
        if std::env::args_os().nth(1).is_some_and(|x| x == "--self-test") {
            // The full synthetic export tests run separately under cargo test.
            assert_eq!(gta6save::victory::Emu::Vodka.display(), "VODKA");
            assert_eq!(gta6save::xbox::random_bytes(32).len(), 32);
            return Ok(());
        }
        std::process::exit(2);
    }
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([700.0, 640.0]).with_min_inner_size([560.0, 480.0]),
        ..Default::default()
    };
    eframe::run_native(WINDOW_TITLE, opts, Box::new(|_| Ok(Box::new(Arkadia::default()))))
}
