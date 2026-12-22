//! The "Install a game" wizard and the Wine/Proton setup editor.

use crate::app::*;
use crate::events::PickPurpose;
use crate::installer;
use crate::model::*;
use crate::theme::*;
use eframe::egui::{self, Align2, Color32, RichText, Ui, vec2};
use std::path::Path;

struct Opt {
    label: String,
    kind: RunnerKind,
    runner: String,
}

impl App {
    /// Choose the runner, prefix and options. `allow_global` adds "use the global runner" (for existing games);
    /// `browse_for` says whose prefix the Browse button sets (None = the wizard's).
    pub fn wine_setup_editor(&mut self, ui: &mut Ui, setup: &mut WineSetup, allow_global: bool, default_prefix: &Path, browse_for: Option<String>, salt: &str) {
        self.ensure_runners();
        // never ask for more width than the panel has (long paths and names must not stretch it)
        let width = ui.available_width();
        ui.set_max_width(width);
        let r = self.runners.clone().unwrap_or_default();
        let mut opts: Vec<Opt> = vec![];
        if allow_global {
            opts.push(Opt { label: "Global runner from Settings (no own prefix)".into(), kind: RunnerKind::Global, runner: String::new() });
        }
        opts.push(Opt { label: "GE-Proton (latest, downloaded for you) - recommended".into(), kind: RunnerKind::Umu, runner: "GE-Proton".into() });
        for p in &r.protons {
            opts.push(Opt { label: format!("{}  (Proton)", p.label), kind: RunnerKind::Umu, runner: p.path.clone() });
        }
        for w in &r.wines {
            opts.push(Opt { label: format!("{}  (Wine)", w.label), kind: RunnerKind::Wine, runner: w.path.clone() });
        }
        let current = opts.iter().find(|o| o.kind == setup.kind && (o.kind == RunnerKind::Global || o.runner == setup.runner)).map(|o| o.label.clone());
        let shown = current.unwrap_or_else(|| match setup.kind {
            RunnerKind::Umu => format!("Proton: {}", setup.runner),
            RunnerKind::Wine => format!("Wine: {}", setup.runner),
            RunnerKind::Global => "Choose a runner...".into(),
        });
        ui.horizontal(|ui| {
            ui.label("Runner");
            // the button comes first: a dropdown takes all the room that is left in its row
            if ui.small_button("Rescan").on_hover_text("Look for installed Proton/Wine builds again").clicked() {
                self.runners = None;
            }
            egui::ComboBox::from_id_salt((salt, "runner")).selected_text(shown).width(80.0).truncate().show_ui(ui, |ui| {
                for o in &opts {
                    let selected = o.kind == setup.kind && (o.kind == RunnerKind::Global || o.runner == setup.runner);
                    if ui.selectable_label(selected, &o.label).clicked() {
                        setup.kind = o.kind;
                        setup.runner = o.runner.clone();
                        if o.kind != RunnerKind::Global && setup.prefix.trim().is_empty() {
                            setup.prefix = default_prefix.to_string_lossy().to_string();
                        }
                    }
                }
            });
        });
        if setup.kind == RunnerKind::Global {
            ui.weak("This game starts with the global runner (plain Wine by default). Pick a runner to give it its own Wine prefix.");
            return;
        }
        if setup.kind == RunnerKind::Umu && r.umu.is_none() && self.st.settings.umu_cmd.trim() == "umu-run" {
            ui.colored_label(Color32::from_rgb(235, 170, 90), crate::runners::UMU_INSTALL_HINT);
            ui.weak("Then press Rescan. umu downloads GE-Proton (about 500 MB) the first time a game starts.");
        }
        ui.horizontal(|ui| {
            ui.label("Prefix");
            let w = (ui.available_width() - 120.0).max(100.0);
            if ui.add(egui::TextEdit::singleline(&mut setup.prefix).desired_width(w)).changed() && browse_for.is_none() {
                self.install.prefix_touched = true;
            }
            if ui.button("Browse...").clicked() {
                self.pick(PickPurpose::PrefixFolder(browse_for.clone()));
            }
        });
        ui.weak("The prefix is the game's private fake Windows drive. Use one per game.");
        ui.horizontal_wrapped(|ui| {
            if setup.kind == RunnerKind::Umu {
                ui.checkbox(&mut setup.nvapi, "NVAPI (NVIDIA)").on_hover_text("Needed for DLSS and by some DirectX 12 games on NVIDIA cards");
            } else {
                ui.checkbox(&mut setup.sync, "esync / fsync");
            }
            ui.checkbox(&mut setup.gamemode, "GameMode");
            ui.checkbox(&mut setup.mangohud, "MangoHud");
        });
        egui::CollapsingHeader::new("Environment variables").id_salt((salt, "env")).show(ui, |ui| {
            ui.add(egui::TextEdit::multiline(&mut setup.env).desired_rows(3).desired_width(f32::INFINITY).hint_text("one per line, e.g.\nDXVK_HUD=fps\nWINEDLLOVERRIDES=dxgi=n"));
        });
    }

    /// The window of the install wizard.
    pub fn install_window(&mut self, ctx: &egui::Context) {
        if !self.install.open {
            return;
        }
        let mut open = true;
        egui::Window::new("Install a game").open(&mut open).collapsible(false).default_width(620.0).max_width(700.0).anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0)).show(ctx, |ui| {
            ui.set_max_width(660.0);
            match self.install.step {
            InstallStep::Setup => self.install_setup_ui(ui),
            InstallStep::Running => self.install_running_ui(ui),
            InstallStep::Pick => self.install_pick_ui(ui),
            }
        });
        if !open {
            if self.install.step == InstallStep::Running {
                self.install.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            self.install.open = false;
        }
    }

    fn install_setup_ui(&mut self, ui: &mut Ui) {
        ui.label("Run a game's setup program (for example a FitGirl repack's setup.exe) in its own Wine prefix, then add the installed game to your library.");
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label("Setup program");
            let w = (ui.available_width() - 90.0).max(150.0);
            let mut text = self.install.installer.clone();
            if ui.add(egui::TextEdit::singleline(&mut text).hint_text("path to setup.exe").desired_width(w)).changed() {
                self.install_set_installer(text);
            }
            if ui.button("Browse...").clicked() {
                self.pick(PickPurpose::InstallerFile);
            }
        });
        ui.horizontal(|ui| {
            ui.label("Game name");
            let mut name = self.install.name.clone();
            if ui.add(egui::TextEdit::singleline(&mut name).desired_width(ui.available_width())).changed() {
                self.install.name = name;
                self.install.name_touched = true;
                self.install_refresh_defaults();
            }
        });
        ui.horizontal(|ui| {
            ui.label("Install folder");
            let w = (ui.available_width() - 90.0).max(150.0);
            if ui.add(egui::TextEdit::singleline(&mut self.install.install_dir).desired_width(w)).changed() {
                self.install.dir_touched = true;
            }
            if ui.button("Browse...").clicked() {
                self.pick(PickPurpose::InstallFolder);
            }
        });
        if cfg!(unix) && !self.install.install_dir.trim().is_empty() {
            let win = installer::wine_path(Path::new(self.install.install_dir.trim()));
            ui.weak("In the installer, choose this destination:");
            ui.horizontal_wrapped(|ui| {
                ui.add(egui::Label::new(RichText::new(&win).monospace()).wrap());
                if ui.small_button("Copy").clicked() {
                    ui.ctx().copy_text(win.clone());
                }
            });
            ui.weak("(Wine shows your whole disk as drive Z:.) If you keep the installer's default, CaVault still finds the game inside the prefix.");
        } else if cfg!(windows) {
            ui.weak("Choose this folder as the destination in the installer. If you keep its default, CaVault still looks in Program Files.");
        }
        if cfg!(unix) {
            ui.add_space(6.0);
            let mut setup = self.install.setup.clone();
            let default_prefix = installer::default_prefix(&self.data_dir, &self.install.name);
            self.wine_setup_editor(ui, &mut setup, false, &default_prefix, None, "wizard");
            self.install.setup = setup;
        }
        if let Some(m) = &self.install.message {
            ui.add_space(4.0);
            ui.colored_label(RED, m);
        }
        ui.add_space(8.0);
        let ready = !self.install.installer.trim().is_empty() && !self.install.name.trim().is_empty();
        if ui.add_enabled(ready, egui::Button::new(RichText::new("Start the installer").size(16.0).strong())).clicked() {
            self.start_install();
        }
    }

    fn install_running_ui(&mut self, ui: &mut Ui) {
        let secs = self.install.started.map(|s| s.elapsed().as_secs()).unwrap_or(0);
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(RichText::new(format!("Installing {}...  {:02}:{:02}", self.install.name, secs / 60, secs % 60)).strong());
        });
        ui.label("Follow the installer's own windows. Large repacks can take a long time. When it finishes, CaVault looks for the new game by itself.");
        ui.weak("If the installer is already finished but this does not move on, use the button below.");
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.button("I'm finished - look for the game now").clicked() {
                self.install_collect();
            }
            if ui.button("Cancel installation").clicked() {
                self.install.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        });
    }

    fn install_pick_ui(&mut self, ui: &mut Ui) {
        if self.install.candidates.is_empty() {
            ui.colored_label(Color32::from_rgb(235, 170, 90), "No new program was found. If the installer put the game somewhere else, choose its executable by hand.");
        } else {
            ui.label(RichText::new("Which one starts the game?").strong());
            let prefix = self.install.setup.prefix.clone();
            for (i, p) in self.install.candidates.clone().iter().enumerate() {
                let shown = p.strip_prefix(Path::new(&prefix)).unwrap_or(p).to_string_lossy().to_string();
                if ui.radio_value(&mut self.install.chosen, i, shown).clicked() {
                    self.install.manual_exe.clear();
                }
            }
        }
        ui.horizontal(|ui| {
            ui.label("Or choose by hand");
            let w = (ui.available_width() - 90.0).max(150.0);
            ui.add(egui::TextEdit::singleline(&mut self.install.manual_exe).hint_text("path to the game's .exe").desired_width(w));
            if ui.button("Browse...").clicked() {
                self.pick(PickPurpose::InstallExe);
            }
        });
        if let Some(m) = &self.install.message {
            ui.colored_label(RED, m);
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button(RichText::new("Add to library").size(16.0).strong()).clicked() {
                self.install_finish(false);
            }
            if ui.button("Search a folder...").on_hover_text("Look for programs in the folder the game was installed into").clicked() {
                self.pick(PickPurpose::InstallSearchFolder);
            }
            if ui.button("Back").clicked() {
                self.install.step = InstallStep::Setup;
            }
        });
    }
}
