//! Arkadia Save Manager v0.3: guided read-only Xbox export and explicit local VODKA management.
#![cfg_attr(windows, windows_subsystem = "windows")]
use eframe::egui::{self, Color32, Frame, Margin, CornerRadius, RichText, Stroke};
use gta6save::{arkadia, preferences, show_path, vodka, victory::Emu};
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
    hint(ui, path.map(show_path).unwrap_or_else(|| empty.into()));
}

enum Event {
    Log(String),
    Download(gta6save::Result<arkadia::Export>),
    Local(gta6save::Result<vodka::LocalResult>),
}
enum LocalJob { Import(PathBuf), Backup, Restore(PathBuf) }
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab { Guided, Download, Import, Backups, Help }

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step { Account, Download, Emulator, Import, Done }
impl Step {
    fn index(self) -> usize {
        match self { Self::Account => 0, Self::Download => 1, Self::Emulator => 2, Self::Import => 3, Self::Done => 4 }
    }
}

struct Arkadia {
    tab: Tab,
    step: Step,
    guided_job: bool,
    guided_archive: Option<PathBuf>,
    guided_summary: String,
    guided_backup: Option<PathBuf>,
    remember: bool,
    preference_message: String,
    last_choices: Option<preferences::Choices>,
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
        let (saved, preference_message) = match preferences::load() {
            Ok(saved) => (saved, String::new()),
            Err(_) => (None, "Saved choices could not be loaded. You can select them again.".into()),
        };
        let choices = saved.clone().unwrap_or_default();
        let data = choices.data.clone().filter(|p| vodka::title_dir(p).is_ok())
            .or_else(|| if candidates.len() == 1 { candidates.first().cloned() } else { None });
        let backup_list = data.as_deref().and_then(|p| vodka::backups(p).ok()).unwrap_or_default();
        Self {
            tab: Tab::Guided, step: Step::Account, guided_job: false, guided_archive: None,
            guided_summary: String::new(), guided_backup: None,
            remember: saved.is_some(), preference_message, last_choices: saved,
            gamertag: choices.gamertag, folder: choices.folder.filter(|p| p.is_dir()), target: Emu::Vodka,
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
        self.guided_job = self.tab == Tab::Guided;
        self.rx = Some(rx);
        self.log.clear();
        self.success = None;
        self.status = status.into();
        tx
    }
    fn start_download(&mut self) {
        let Some(out) = self.folder.clone() else { return; };
        let expected = self.gamertag.trim().to_string();
        let target = if self.tab == Tab::Guided { self.target = Emu::Vodka; self.guided_archive = None; self.guided_backup = None; Emu::Vodka } else { self.target };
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
                        if self.guided_job {
                            self.guided_archive = self.archive.clone();
                            self.guided_summary = self.status.clone();
                            self.step = Step::Emulator;
                            self.agreed = false;
                        }
                        self.output = Some(out.dir);
                        end = true;
                        break;
                    }
                    Ok(Event::Local(Ok(out))) => {
                        self.status = out.message.clone();
                        self.success = Some(true);
                        if self.guided_job {
                            self.guided_backup = Some(out.backup.clone());
                            self.guided_summary = out.message.clone();
                            self.step = Step::Done;
                        }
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
        if end { self.rx = None; self.guided_job = false; }
        if refresh { self.refresh_backups(); }
    }

    fn data_picker(&mut self, ui: &mut egui::Ui) {
        ui.strong("VODKA installation");
        path_label(ui, self.data.as_deref(), "No VODKA data folder selected. Start the game once to create its saves.");
        let mut chosen = self.data.clone();
        if self.candidates.len() > 1 {
            egui::ComboBox::from_id_salt("vodka-found").selected_text("Detected installations").show_ui(ui, |ui| {
                for p in &self.candidates { ui.selectable_value(&mut chosen, Some(p.clone()), show_path(p)); }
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


    fn open_folder(&mut self, path: &Path) {
        self.open(std::ffi::OsStr::new(&show_path(path)));
    }
    fn choices(&self) -> preferences::Choices {
        preferences::Choices { gamertag: self.gamertag.trim().to_owned(), folder: self.folder.clone(), data: self.data.clone() }
    }
    fn sync_choices(&mut self) {
        if !self.remember { return; }
        let choices = self.choices();
        if self.last_choices.as_ref() == Some(&choices) { return; }
        self.preference_message = match preferences::save(&choices) {
            Ok(()) => "Choices saved on this PC.".into(),
            Err(_) => "Could not save choices. Transfer functions are still available.".into(),
        };
        self.last_choices = Some(choices);
    }
    fn remember_panel(&mut self, ui: &mut egui::Ui) {
        if ui.checkbox(&mut self.remember, "Remember my gamertag and folders on this PC").changed() {
            self.last_choices = None;
            if !self.remember {
                self.preference_message = match preferences::forget() {
                    Ok(()) => "Saved choices forgotten.".into(),
                    Err(_) => "Could not remove saved choices. Try again in Help.".into(),
                };
            }
        }
        hint(ui, "Only these three choices are stored locally. Never stores passwords, sign-in tokens, saves or approvals.");
        if !self.preference_message.is_empty() { hint(ui, &self.preference_message); }
    }
    fn export_picker(&mut self, ui: &mut egui::Ui) {
        ui.strong("Private export folder");
        path_label(ui, self.folder.as_deref(), "Choose a folder outside your emulator data.");
        if ui.button("Choose folder…").clicked() {
            if let Some(p) = rfd::FileDialog::new().pick_folder() { self.folder = Some(p); }
        }
    }
    fn reset_guided(&mut self) {
        self.step = Step::Account;
        self.guided_archive = None;
        self.guided_backup = None;
        self.guided_summary.clear();
        self.agreed = false;
        self.import_confirm = false;
        self.status = "Ready for another transfer.".into();
        self.success = None;
        self.log.clear();
    }
    fn guided_panel(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            for (i, title) in ["1 Account", "2 Download", "3 VODKA", "4 Import", "5 Done"].iter().enumerate() {
                let color = if i <= self.step.index() { ACCENT } else { MUTED };
                ui.label(RichText::new(*title).color(color).strong());
                if i != 4 { ui.label(RichText::new("›").color(MUTED)); }
            }
        });
        ui.separator();
        match self.step {
            Step::Account => {
                ui.heading("1. Prepare your Xbox account");
                ui.label("Transfer your own GTA VI story progress from Xbox to VODKA on this PC.");
                ui.label("• On Xbox, save your game, quit GTA VI fully and allow cloud sync to finish.");
                ui.label("• On this PC, open the official Xbox app and sign in to the same account.");
                ui.strong("Your Xbox gamertag");
                ui.add(egui::TextEdit::singleline(&mut self.gamertag).desired_width(300.0).hint_text("Enter gamertag"));
                hint(ui, "We'll check the actual signed-in gamertag during the download. Never enter a password or device code here.");
                self.remember_panel(ui);
                if primary(ui, !self.gamertag.trim().is_empty(), "Continue to download →") {
                    self.agreed = false;
                    self.step = Step::Download;
                }
                ui.separator();
                if ui.button("Already have a PC-story-saves.zip? Import it instead").clicked() { self.tab = Tab::Import; }
            }
            Step::Download => {
                ui.heading("2. Download & verify your story saves");
                ui.label(format!("Expected Xbox gamertag: {}", self.gamertag.trim()));
                hint(ui, "This creates a private Xbox backup and a VODKA-ready story save archive. Nothing is written to the Xbox cloud.");
                self.export_picker(ui);
                ui.checkbox(&mut self.agreed, "I understand Xbox app sign-in is unofficial and read-only.");
                hint(ui, "Account/service compatibility is not guaranteed. Keep the original Xbox backup private.");
                let ready = self.agreed && self.folder.as_ref().is_some_and(|p| p.is_dir())
                    && !self.gamertag.trim().is_empty() && cfg!(windows);
                ui.horizontal_wrapped(|ui| {
                    if ui.button("← Back").clicked() { self.step = Step::Account; }
                    if primary(ui, ready, "Download & verify saves") { self.start_download(); }
                });
            }
            Step::Emulator => {
                ui.heading("3. Find your VODKA installation");
                ui.colored_label(ACCENT, &self.guided_summary);
                hint(ui, "The downloaded saves are ready. Confirm the VODKA data folder you want to use.");
                self.data_picker(ui);
                let valid = self.data.as_ref().is_some_and(|p| vodka::title_dir(p).is_ok());
                if valid { ui.colored_label(ACCENT, "VODKA save layout found."); }
                else { hint(ui, "Cannot find an existing save layout? Start GTA VI in VODKA once, create a save, close it fully, then Detect again."); }
                ui.horizontal_wrapped(|ui| {
                    if ui.button("← Back").clicked() { self.step = Step::Download; self.agreed = false; }
                    if primary(ui, valid && self.guided_archive.is_some(), "Continue to import →") {
                        self.step = Step::Import;
                        self.import_confirm = false;
                    }
                });
            }
            Step::Import => {
                ui.heading("4. Back up & import into VODKA");
                ui.strong("Destination");
                path_label(ui, self.data.as_deref(), "No VODKA folder selected.");
                ui.strong("Verified story save archive");
                path_label(ui, self.guided_archive.as_deref(), "No guided export found.");
                ui.label("Arkadia will re-check the archive, back up your entire local save set and then install the new story slots.");
                hint(ui, "Matching slots will become active, so older progress may disappear from the game menu. Your previous versions, profile and settings are preserved in the verified backup.");
                ui.separator();
                ui.checkbox(&mut self.import_confirm, "I closed GTA VI and VODKA completely, and want to import these saves.");
                let ready = self.import_confirm && self.data.as_ref().is_some_and(|p| vodka::title_dir(p).is_ok())
                    && self.guided_archive.as_ref().is_some_and(|p| p.is_file()) && cfg!(windows);
                ui.horizontal_wrapped(|ui| {
                    if ui.button("← Back").clicked() { self.step = Step::Emulator; self.import_confirm = false; }
                    if primary(ui, ready, "Back up & import saves") {
                        if let Some(p) = self.guided_archive.clone() { self.start_local(LocalJob::Import(p)); }
                    }
                });
            }
            Step::Done => {
                ui.label(RichText::new("Transfer complete!").size(23.0).strong().color(ACCENT));
                ui.label(&self.guided_summary);
                ui.label("You can now open VODKA and launch GTA VI. Check your story progress in the game's Load menu.");
                ui.strong("Your safety backup");
                path_label(ui, self.guided_backup.as_deref(), "See the activity log for the backup location.");
                ui.horizontal_wrapped(|ui| {
                    if let Some(p) = self.guided_backup.clone() {
                        if ui.button("Open backup folder").clicked() { self.open_folder(&p); }
                    }
                    if let Some(p) = self.guided_archive.as_ref().and_then(|p| p.parent()).map(Path::to_path_buf) {
                        if ui.button("Open Xbox export folder").clicked() { self.open_folder(&p); }
                    }
                });
                hint(ui, "If you want your previous local save set back, go to Backups & restore. Keep a separate copy of important backups.");
                ui.horizontal_wrapped(|ui| {
                    if primary(ui, true, "Start another transfer") { self.reset_guided(); }
                    if ui.button("Backups & restore").clicked() { self.tab = Tab::Backups; }
                });
            }
        }
    }
    fn help_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("Help & frequently asked questions");
        for (q,a) in [
            ("How do I transfer saves?", "Use Guided transfer. Prepare your Xbox account, download and verify the story saves, confirm VODKA's data folder, then close the game and import."),
            ("Why do I need the Xbox app?", "The official Xbox app must be signed into the account that owns the save. Arkadia uses an unofficial Xbox app sign-in technique, checks the gamertag and reads the cloud; compatibility is not guaranteed. It never asks for a password or code."),
            ("VODKA isn't detected", "Open VODKA and create an initial GTA VI save, close the game and emulator, then select Detect again. If needed, choose the data folder containing 7952987A."),
            ("Will my old saves disappear?", "Matching story slots become active in the game menu. Arkadia creates a verified backup of the entire previous local save set and retains old slot versions. No Xbox cloud saves are changed."),
            ("How do I undo an import?", "Close VODKA and GTA VI. In Backups & restore, select the verified pre-import backup, read the confirmation and restore. This restores profile/settings too, and makes a fresh backup of your current saves."),
            ("Can I use another emulator?", "Download can export for other supported emulators. Direct import, backup and restore are currently VODKA only."),
            ("Where are my backups?", "The Xbox export folder includes the private original and converted ZIP. Local VODKA backups are in the game's arkadia-backups folder. Copy important backups to another drive. Do not share Xbox-original-backup.zip."),
            ("An operation failed", "Read the activity log. Do not launch VODKA after an incomplete local operation until you have checked the result and retained the backup. Do not force-close Arkadia while working."),
            ("My browser or antivirus blocked the download", "Do not override a malware warning. Check the exact release and SHA-256, use normal antivirus protection and report the warning to the developer.")
        ] {
            ui.strong(q);
            hint(ui, a);
            ui.add_space(4.0);
        }
        ui.separator();
        self.remember_panel(ui);
        if ui.button("Forget saved choices").clicked() {
            self.remember = false;
            self.last_choices = None;
            self.preference_message = match preferences::forget() {
                Ok(()) => "Saved choices forgotten.".into(),
                Err(_) => "Could not remove saved choices.".into(),
            };
        }
        ui.separator();
        if ui.button("Open guided transfer").clicked() { self.tab = Tab::Guided; }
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
            hint(ui, show_path(&out));
            ui.horizontal_wrapped(|ui| {
                if ui.button("Open export folder").clicked() { self.open_folder(&out); }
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
                hint(ui, format!("Local backup folder: {}", show_path(&title.join("arkadia-backups"))));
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
            hint(ui, format!("Latest local backup: {}", show_path(&p)));
            if ui.button("Open local backup").clicked() { self.open_folder(&p); }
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
                ui.add_enabled_ui(!busy, |ui| { ui.horizontal_wrapped(|ui| {
                    ui.selectable_value(&mut self.tab, Tab::Guided, "Guided transfer");
                    ui.selectable_value(&mut self.tab, Tab::Download, "Download");
                    ui.selectable_value(&mut self.tab, Tab::Import, "Import");
                    ui.selectable_value(&mut self.tab, Tab::Backups, "Backups & restore");
                    ui.selectable_value(&mut self.tab, Tab::Help, "Help & FAQ");
                }); });
                ui.add_space(3.0);
                panel(ui, |ui| {
                    ui.add_enabled_ui(!busy, |ui| match self.tab {
                        Tab::Guided => self.guided_panel(ui),
                        Tab::Help => self.help_panel(ui),
                        Tab::Download => self.download_panel(ui),
                        Tab::Import => self.import_panel(ui),
                        Tab::Backups => self.backup_panel(ui),
                    });
                });
                ui.add_space(4.0);
                panel(ui, |ui| self.activity(ui));
            });
        });
        self.sync_choices();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn guided_events_only_advance_on_success() {
        let mut app = Arkadia::default();
        app.tab = Tab::Guided;
        app.step = Step::Download;
        let tx = app.begin("test download");
        tx.send(Event::Download(Err(gta6save::Error::user("synthetic failure")))).unwrap_or_else(|_| panic!("send failed"));
        app.poll();
        assert!(app.step == Step::Download && app.guided_archive.is_none());
        let tx = app.begin("test download");
        let dir = PathBuf::from("synthetic-export");
        let archive = dir.join("PC-story-saves.zip");
        tx.send(Event::Download(Ok(arkadia::Export { dir, count: 14, skipped: vec![] }))).unwrap_or_else(|_| panic!("send failed"));
        app.poll();
        assert!(app.step == Step::Emulator && app.guided_archive == Some(archive.clone()));
        app.step = Step::Import;
        let tx = app.begin("test import");
        tx.send(Event::Local(Err(gta6save::Error::user("synthetic failure")))).unwrap_or_else(|_| panic!("send failed"));
        app.poll();
        assert!(app.step == Step::Import && app.guided_backup.is_none());
        let tx = app.begin("test import");
        tx.send(Event::Local(Ok(vodka::LocalResult { backup: PathBuf::from("synthetic-backup"), message: "Imported 14 slots".into() }))).unwrap_or_else(|_| panic!("send failed"));
        app.poll();
        assert!(app.step == Step::Done && app.guided_backup.is_some());
        app.reset_guided();
        assert!(app.step == Step::Account && app.guided_archive.is_none() && !app.import_confirm && !app.agreed);
        app.tab = Tab::Download;
        let tx = app.begin("advanced download");
        tx.send(Event::Download(Ok(arkadia::Export { dir: PathBuf::from("advanced"), count: 1, skipped: vec![] }))).unwrap_or_else(|_| panic!("send failed"));
        app.poll();
        assert!(app.step == Step::Account && app.guided_archive.is_none());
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
