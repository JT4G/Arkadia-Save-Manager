//! Arkadia Save Manager v0.2: read-only Xbox export and explicit local VODKA management.
#![cfg_attr(windows, windows_subsystem = "windows")]
use eframe::egui::{self, Color32, Frame, Margin, CornerRadius, RichText, Stroke};
use gta6save::{arkadia, vodka, victory::Emu};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

const APP_TITLE: &str = concat!("Arkadia Save Manager v", env!("CARGO_PKG_VERSION_MAJOR"), ".", env!("CARGO_PKG_VERSION_MINOR"));
const WINDOW_TITLE: &str = concat!("Arkadia Save Manager v", env!("CARGO_PKG_VERSION_MAJOR"), ".", env!("CARGO_PKG_VERSION_MINOR"), " - Created by JT4G");
const JT4G_URL: &str = "https://jt4g.com";
const BG: Color32 = Color32::from_rgb(14, 19, 25);
const SURFACE: Color32 = Color32::from_rgb(23, 31, 40);
const BORDER: Color32 = Color32::from_rgb(45, 59, 72);
const ACCENT: Color32 = Color32::from_rgb(104, 221, 194);
const MUTED: Color32 = Color32::from_rgb(157, 175, 190);

fn open_target(target: &std::ffi::OsStr) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        let root = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        std::process::Command::new(root.join("explorer.exe")).arg(target).spawn().map(|_| ())
    }
    #[cfg(not(windows))]
    {
        std::process::Command::new("xdg-open").arg(target).spawn().map(|_| ())
    }
}

fn panel(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui)) {
    Frame::new().fill(SURFACE).stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(10)).inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 8.0;
            content(ui);
        });
}
fn hint(ui: &mut egui::Ui, text: impl Into<String>) {
    ui.label(RichText::new(text.into()).color(MUTED).size(13.0));
}
fn primary(ui: &mut egui::Ui, enabled: bool, label: &str) -> bool {
    ui.add_enabled(enabled, egui::Button::new(RichText::new(label).color(BG).strong()).fill(ACCENT).min_size(egui::vec2(0.0, 34.0))).clicked()
}
fn path_label(ui: &mut egui::Ui, path: Option<&Path>, empty: &str) {
    hint(ui, path.map(|p| p.display().to_string()).unwrap_or_else(|| empty.into()));
}

enum Event {
    Log(String),
    Download(gta6save::Result<arkadia::Export>),
    Local(gta6save::Result<vodka::LocalResult>),
}
enum LocalJob { Import(PathBuf), Backup, Restore(PathBuf) }
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab { Download, Import, Backups }

struct Arkadia {
    tab: Tab,
    gamertag: String,
    folder: Option<PathBuf>,
    target: Emu,
    agreed: bool,
    rx: Option<Receiver<Event>>,
    log: Vec<String>,
    status: String,
    success: Option<bool>,
    output: Option<PathBuf>,
    archive: Option<PathBuf>,
    candidates: Vec<PathBuf>,
    data: Option<PathBuf>,
    backup_list: Vec<PathBuf>,
    restore_source: Option<PathBuf>,
    last_backup: Option<PathBuf>,
    import_confirm: bool,
    restore_confirm: bool,
}

impl Default for Arkadia {
    fn default() -> Self {
        let candidates = vodka::detect();
        let data = if candidates.len() == 1 { candidates.first().cloned() } else { None };
        let backup_list = data.as_deref().and_then(|p| vodka::backups(p).ok()).unwrap_or_default();
        Self {
            tab: Tab::Download, gamertag: String::new(), folder: None, target: Emu::Vodka,
            agreed: false, rx: None, log: Vec::new(), status: "Ready".into(), success: None,
            output: None, archive: None, candidates, data, backup_list, restore_source: None,
            last_backup: None, import_confirm: false, restore_confirm: false,
        }
    }
}

impl Arkadia {
    fn refresh_backups(&mut self) {
        self.backup_list = self.data.as_deref().and_then(|p| vodka::backups(p).ok()).unwrap_or_default();
    }
    fn set_data(&mut self, chosen: PathBuf) {
        match vodka::title_dir(&chosen) {
            Ok(_) => {
                self.data = Some(chosen);
                self.import_confirm = false;
                self.restore_confirm = false;
                self.restore_source = None;
                self.refresh_backups();
            }
            Err(e) => { self.status = "Choose a valid VODKA data folder.".into(); self.success = Some(false); self.log.push(e.to_string()); }
        }
    }
    fn open(&mut self, path: &std::ffi::OsStr) {
        if let Err(e) = open_target(path) { self.log.push(format!("Could not open: {e}")); }
    }
    fn begin(&mut self, status: &str) -> std::sync::mpsc::Sender<Event> {
        let (tx, rx) = channel();
        self.rx = Some(rx);
        self.log.clear();
        self.success = None;
        self.status = status.into();
        tx
    }
    fn start_download(&mut self) {
        let Some(out) = self.folder.clone() else { return; };
        let expected = self.gamertag.trim().to_string();
        let target = self.target;
        let tx = self.begin("Reading Xbox cloud saves…");
        self.output = None;
        self.archive = None;
        self.import_confirm = false;
        std::thread::spawn(move || {
            let result = arkadia::download_and_export(&expected, &out, target, &mut |s| {
                let _ = tx.send(Event::Log(s.to_owned()));
            });
            let _ = tx.send(Event::Download(result));
        });
    }
    fn start_local(&mut self, job: LocalJob) {
        let Some(data) = self.data.clone() else { return; };
        let status = match &job {
            LocalJob::Import(_) => "Verifying archive and backing up VODKA…",
            LocalJob::Backup => "Creating verified VODKA backup…",
            LocalJob::Restore(_) => "Verifying selected backup and preserving current saves…",
        };
        let tx = self.begin(status);
        self.import_confirm = false;
        self.restore_confirm = false;
        std::thread::spawn(move || {
            let mut log = |s: &str| { let _ = tx.send(Event::Log(s.to_owned())); };
            let result = match job {
                LocalJob::Import(path) => vodka::import(&data, &path, &mut log),
                LocalJob::Backup => vodka::backup_now(&data, &mut log),
                LocalJob::Restore(path) => vodka::restore(&data, &path, &mut log),
            };
            let _ = tx.send(Event::Local(result));
        });
    }
    fn poll(&mut self) {
        let mut end = false;
        let mut refresh = false;
        if let Some(rx) = &self.rx {
            loop {
                match rx.try_recv() {
                    Ok(Event::Log(s)) => self.log.push(s),
                    Ok(Event::Download(Ok(out))) => {
                        self.status = format!("Exported {} verified story save(s); {} skipped.", out.count, out.skipped.len());
                        self.success = Some(true);
                        self.log.extend(out.skipped);
                        if self.target == Emu::Vodka { self.archive = Some(out.dir.join("PC-story-saves.zip")); }
                        self.output = Some(out.dir);
                        end = true;
                        break;
                    }
                    Ok(Event::Local(Ok(out))) => {
                        self.status = out.message;
                        self.success = Some(true);
                        self.last_backup = Some(out.backup);
                        refresh = true; end = true; break;
                    }
                    Ok(Event::Download(Err(e))) | Ok(Event::Local(Err(e))) => {
                        self.status = "Operation stopped — see details below.".into();
                        self.success = Some(false);
                        self.log.push(e.to_string());
                        refresh = true; end = true; break;
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        self.status = "Worker stopped unexpectedly. Review the details and backup folder.".into();
                        self.success = Some(false);
                        refresh = true; end = true; break;
                    }
                }
            }
        }
        if end { self.rx = None; }
        if refresh { self.refresh_backups(); }
    }

    fn data_picker(&mut self, ui: &mut egui::Ui) {
        ui.strong("VODKA installation");
        path_label(ui, self.data.as_deref(), "No VODKA data folder selected. Start the game once to create its saves.");
        let mut chosen = self.data.clone();
        if self.candidates.len() > 1 {
            egui::ComboBox::from_id_salt("vodka-found").selected_text("Detected installations").show_ui(ui, |ui| {
                for p in &self.candidates { ui.selectable_value(&mut chosen, Some(p.clone()), p.display().to_string()); }
            });
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button("Detect again").clicked() {
                self.candidates = vodka::detect();
                if self.candidates.len() == 1 { chosen = self.candidates.first().cloned(); }
            }
            if ui.button("Choose data folder…").clicked() {
                if let Some(p) = rfd::FileDialog::new().pick_folder() { chosen = Some(p); }
            }
        });
        if chosen != self.data {
            if let Some(path) = chosen { self.set_data(path); }
        }
        hint(ui, "Choose the data folder containing 7952987A, not the saves subfolder.");
    }

    fn download_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("Download Xbox saves");
        hint(ui, "Copy your retail story progress to a private local archive. Xbox cloud access is read-only.");
        ui.add_space(4.0);
        ui.strong("Expected Xbox gamertag");
        ui.add(egui::TextEdit::singleline(&mut self.gamertag).desired_width(300.0).hint_text("Gamertag"));
        hint(ui, "Sign into the official Xbox app first. Arkadia checks that the gamertag matches.");
        ui.strong("PC emulator");
        egui::ComboBox::from_id_salt("emulator").selected_text(self.target.display()).width(200.0).show_ui(ui, |ui| {
            for emu in Emu::ALL { ui.selectable_value(&mut self.target, emu, emu.display()); }
        });
        ui.strong("Private export folder");
        path_label(ui, self.folder.as_deref(), "Choose a folder outside your emulator data.");
        if ui.button("Choose folder…").clicked() {
            if let Some(p) = rfd::FileDialog::new().pick_folder() { self.folder = Some(p); }
        }
        ui.checkbox(&mut self.agreed, "I understand Xbox app sign-in is unofficial and read-only.");
        hint(ui, "Account/service compatibility is not guaranteed. No password or device code is requested.");
        let able = self.agreed && !self.gamertag.trim().is_empty() && self.folder.is_some() && cfg!(windows);
        if primary(ui, able, "Download & verify saves") { self.start_download(); }
        if let Some(out) = self.output.clone() {
            ui.separator();
            hint(ui, out.display().to_string());
            ui.horizontal_wrapped(|ui| {
                if ui.button("Open export folder").clicked() { self.open(out.as_os_str()); }
                if self.archive.is_some() && ui.button("Import into VODKA →").clicked() { self.tab = Tab::Import; }
            });
        }
    }

    fn import_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("Import into VODKA");
        hint(ui, "Use a previously verified Arkadia PC-story-saves.zip. No Xbox sign-in is needed.");
        ui.separator();
        self.data_picker(ui);
        ui.separator();
        ui.strong("PC story save archive");
        path_label(ui, self.archive.as_deref(), "Select the PC-story-saves.zip created by Arkadia.");
        if ui.button("Choose ZIP…").clicked() {
            if let Some(p) = rfd::FileDialog::new().add_filter("ZIP archive", &["zip"]).pick_file() {
                self.archive = Some(p); self.import_confirm = false;
            }
        }
        hint(ui, "Arkadia re-verifies each save, creates a full checksummed local backup, and installs new slot versions. Matching story slots become active; profile and settings are retained.");
        ui.checkbox(&mut self.import_confirm, "I closed VODKA and GTA VI, and want to import these story saves.");
        let able = self.import_confirm && self.data.is_some() && self.archive.is_some() && cfg!(windows);
        if primary(ui, able, "Back up & import saves") {
            if let Some(path) = self.archive.clone() { self.start_local(LocalJob::Import(path)); }
        }
    }

    fn backup_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("VODKA backups & restore");
        self.data_picker(ui);
        if let Some(data) = self.data.clone() {
            if let Ok(title) = vodka::title_dir(&data) {
                hint(ui, format!("Local backup folder: {}", title.join("arkadia-backups").display()));
            }
        }
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(self.data.is_some() && cfg!(windows), egui::Button::new("Create verified backup")).clicked() { self.start_local(LocalJob::Backup); }
            if ui.button("Refresh backups").clicked() { self.refresh_backups(); }
        });
        ui.separator();
        ui.strong("Restore a save set");
        let mut selected = self.restore_source.clone();
        egui::ComboBox::from_id_salt("backup-list")
            .selected_text(selected.as_ref().and_then(|p| p.file_name()).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| "Choose an Arkadia backup".into()))
            .width(300.0).show_ui(ui, |ui| {
                for p in &self.backup_list {
                    let name = p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                    ui.selectable_value(&mut selected, Some(p.clone()), name);
                }
            });
        if ui.button("Browse backup folder…").clicked() {
            if let Some(p) = rfd::FileDialog::new().pick_folder() { selected = Some(p); }
        }
        if selected != self.restore_source { self.restore_source = selected; self.restore_confirm = false; }
        path_label(ui, self.restore_source.as_deref(), "Only v0.2+ backups with an Arkadia SHA-256 manifest can be restored here.");
        hint(ui, "Restore switches the entire local save set, including profile/settings. Arkadia first backs up the current set and retains the displaced save tree.");
        ui.checkbox(&mut self.restore_confirm, "I closed VODKA and GTA VI, and want to restore the selected save set.");
        let able = self.restore_confirm && self.data.is_some() && self.restore_source.is_some() && cfg!(windows);
        if primary(ui, able, "Back up current saves & restore") {
            if let Some(path) = self.restore_source.clone() { self.start_local(LocalJob::Restore(path)); }
        }
    }

    fn activity(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            if self.rx.is_some() {
                ui.spinner();
                ui.colored_label(ACCENT, &self.status);
            } else {
                let color = match self.success { Some(true) => ACCENT, Some(false) => Color32::from_rgb(248, 139, 139), None => MUTED };
                ui.label(RichText::new(&self.status).color(color).strong());
            }
        });
        if let Some(p) = self.last_backup.clone() {
            hint(ui, format!("Latest local backup: {}", p.display()));
            if ui.button("Open local backup").clicked() { self.open(p.as_os_str()); }
        }
        if !self.log.is_empty() {
            ui.separator();
            ui.horizontal(|ui| {
                ui.strong("Activity log");
                if ui.button("Copy log").clicked() { ui.ctx().copy_text(self.log.join("\n")); }
            });
            egui::ScrollArea::vertical().id_salt("activity-scroll").max_height(180.0).stick_to_bottom(true).show(ui, |ui| {
                for s in &self.log { ui.label(RichText::new(s).size(12.0)); }
            });
        }
    }
}

impl eframe::App for Arkadia {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.poll();
        let busy = self.rx.is_some();
        if busy {
            if ui.ctx().input(|i| i.viewport().close_requested()) {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(150));
        }
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            Frame::new().fill(BG).inner_margin(Margin::same(20)).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 10.0;
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(APP_TITLE).size(24.0).strong());
                    ui.label(RichText::new("- Created by").color(MUTED));
                    if ui.link(RichText::new("JT4G").color(ACCENT).strong()).on_hover_text(JT4G_URL).clicked() {
                        self.open(std::ffi::OsStr::new(JT4G_URL));
                    }
                });
                ui.colored_label(ACCENT, "Xbox retail → PC emulator • read-only cloud access");
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.selectable_value(&mut self.tab, Tab::Download, "Download");
                    ui.selectable_value(&mut self.tab, Tab::Import, "Import");
                    ui.selectable_value(&mut self.tab, Tab::Backups, "Backups & restore");
                });
                ui.add_space(3.0);
                panel(ui, |ui| {
                    ui.add_enabled_ui(!busy, |ui| match self.tab {
                        Tab::Download => self.download_panel(ui),
                        Tab::Import => self.import_panel(ui),
                        Tab::Backups => self.backup_panel(ui),
                    });
                });
                ui.add_space(4.0);
                panel(ui, |ui| self.activity(ui));
            });
        });
    }
}

fn main() -> eframe::Result {
    // CI smoke test never opens a GUI, signs in, or touches emulator saves.
    if std::env::args_os().len() > 1 {
        if std::env::args_os().nth(1).is_some_and(|x| x == "--self-test") {
            assert_eq!(gta6save::victory::Emu::Vodka.display(), "VODKA");
            assert_eq!(gta6save::xbox::random_bytes(32).len(), 32);
            return Ok(());
        }
        std::process::exit(2);
    }
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([800.0, 720.0]).with_min_inner_size([620.0, 500.0]),
        ..Default::default()
    };
    eframe::run_native(WINDOW_TITLE, opts, Box::new(|cc| {
        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = BG;
        visuals.window_fill = SURFACE;
        visuals.selection.bg_fill = Color32::from_rgb(36, 109, 100);
        visuals.hyperlink_color = ACCENT;
        cc.egui_ctx.set_visuals(visuals);
        Ok(Box::new(Arkadia::default()))
    }))
}
