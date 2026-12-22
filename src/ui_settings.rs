//! Settings tab.

use crate::app::*;
use crate::events::PickPurpose;
use crate::model::fmt_ago;
use crate::theme::*;
use eframe::egui::{self, Color32, RichText, Ui};
use std::time::Instant;

impl App {
    pub fn settings_ui(&mut self, ui: &mut Ui) {
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                ui.set_max_width(760.0);
                let before = self.st.settings.clone();

                ui.heading("This device");
                egui::Grid::new("device").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                    ui.label("Device name");
                    ui.add(egui::TextEdit::singleline(&mut self.st.settings.device_name).desired_width(240.0));
                    ui.end_row();
                    if cfg!(unix) {
                        ui.label("umu-run command");
                        ui.add(egui::TextEdit::singleline(&mut self.st.settings.umu_cmd).hint_text("umu-run").desired_width(420.0));
                        ui.end_row();
                        ui.label("Runner for .exe files");
                        ui.add(egui::TextEdit::singleline(&mut self.st.settings.wine_runner).hint_text("wine").desired_width(420.0));
                        ui.end_row();
                    }
                });
                ui.weak("The device name labels your playtime in the synced repo - give each computer a different one. Changing it later starts a fresh per-device record.");
                if cfg!(unix) {
                    ui.weak("Windows .exe games that have no Wine/Proton setup of their own are started through this runner. For the best results install a game with Library > Install game... or give it a runner and prefix under On this device > Wine / Proton setup (GE-Proton through umu-launcher is recommended).");
                }
                ui.add_space(14.0);

                ui.heading("GitHub sync");
                ui.weak("Keeps your library details, tags, notes, wishlist and playtime history in a GitHub repository so every device shows the same data. Playtime is stored per device and added up.");
                ui.add_space(4.0);
                egui::Grid::new("gh").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                    let gh = &mut self.st.settings.github;
                    ui.label("Repository");
                    ui.add(egui::TextEdit::singleline(&mut gh.repo).hint_text("owner/cavault-data").desired_width(300.0));
                    ui.end_row();
                    ui.label("Branch");
                    ui.add(egui::TextEdit::singleline(&mut gh.branch).hint_text("main").desired_width(300.0));
                    ui.end_row();
                    ui.label("Access token");
                    ui.add(egui::TextEdit::singleline(&mut gh.token).password(true).hint_text("github_pat_...").desired_width(300.0));
                    ui.end_row();
                });
                ui.checkbox(&mut self.st.settings.github.auto_sync, "Sync automatically (at start-up, after play sessions, and shortly after edits)");
                ui.horizontal(|ui| {
                    let ok = self.st.settings.github.configured();
                    if ui.add_enabled(ok && !self.sync.running, egui::Button::new("Sync now / test connection")).clicked() {
                        self.dirty = true;
                        self.save_if_dirty();
                        self.start_sync();
                    }
                    if self.sync.running {
                        ui.spinner();
                    }
                });
                if let Some(e) = &self.sync.error {
                    ui.colored_label(RED, e);
                } else if self.st.last_sync.is_some() && !self.sync.running {
                    let when = self.st.last_sync.map(fmt_ago).unwrap_or_default();
                    ui.colored_label(GREEN, if self.sync.last_summary.is_empty() { format!("Last sync OK ({when})") } else { format!("Last sync OK ({when}): {}", self.sync.last_summary) });
                }
                egui::CollapsingHeader::new("How to set this up (2 minutes)").show(ui, |ui| {
                    ui.label("1. On GitHub, create a new PRIVATE repository (e.g. cavault-data) and tick \"Add a README\" so the branch exists.");
                    ui.label("2. GitHub > Settings > Developer settings > Personal access tokens > Fine-grained tokens > Generate new token.");
                    ui.label("   Repository access: only select that repository. Permissions > Repository permissions > Contents: Read and write.");
                    ui.label("3. Paste the token and \"owner/repo\" above, then press \"Sync now\". Do the same on your other computers.");
                    ui.weak("The token is stored in this app's data file on this computer only (not synced).");
                });
                ui.add_space(14.0);

                ui.heading("Cover art lookup");
                ui.weak("Steam works without any setup. For old and retro games, add a free RAWG API key (rawg.io/apidocs).");
                ui.checkbox(&mut self.st.settings.auto_art, "Find cover art and details automatically for games that have none");
                ui.horizontal(|ui| {
                    let missing = self.games_without_art();
                    if ui.button("Retry games without art").clicked() {
                        self.retry_missing_art();
                    }
                    ui.weak(format!("{missing} games have no cover{}", if self.art_paused { " (lookup paused: network problem)" } else if self.art_busy { " - looking now..." } else { "" }));
                });
                ui.horizontal(|ui| {
                    ui.label("RAWG API key");
                    ui.add(egui::TextEdit::singleline(&mut self.st.settings.rawg_key).password(true).desired_width(300.0));
                    if ui.link("get a key").clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab("https://rawg.io/apidocs"));
                    }
                });
                ui.add_space(14.0);

                ui.heading("Startup");
                let mut on = crate::autostart::enabled();
                let mut changed = ui.checkbox(&mut on, "Start CaVault when I sign in").changed();
                changed |= ui.add_enabled(on, egui::Checkbox::new(&mut self.st.settings.autostart_minimized, "Start minimised")).changed();
                if changed {
                    self.dirty = true;
                    match std::env::current_exe().map_err(|e| e.to_string()).and_then(|exe| crate::autostart::set(on, &exe, self.st.settings.autostart_minimized)) {
                        Ok(()) => self.toast(if on { "CaVault will start when you sign in." } else { "CaVault will no longer start at sign-in." }),
                        Err(e) => self.toast_err(e),
                    }
                }
                ui.weak(format!("Registered in: {}", crate::autostart::location()));
                if cfg!(windows) {
                    ui.weak("It also shows up in Settings > Apps > Startup, where Windows lets you switch it off.");
                } else {
                    ui.weak("Works on KDE Plasma, GNOME, XFCE and other desktops that run the XDG autostart folder. On a tiling window manager (Hyprland, sway, i3...) add this line to its config instead:");
                    ui.label(RichText::new("exec /path/to/cavault --minimized").monospace());
                }
                ui.weak("Playtime of games started outside CaVault is only counted while CaVault is running, so starting it at sign-in makes that tracking complete. Closing the window quits CaVault.");
                ui.add_space(14.0);

                ui.heading("Playtime tracking");
                if ui.checkbox(&mut self.st.settings.watch_outside, "Also count games I start outside CaVault (shortcuts, other launchers)").changed() {
                    self.dirty = true;
                }
                ui.weak("While CaVault is open it notices when a library game's program is running and times it. It only looks at the names and locations of running programs on this computer; nothing about them is stored or uploaded except the resulting playtime. Games that start through a launcher need a \"process to watch\" in the game's settings.");
                ui.add_space(14.0);

                ui.heading("Steam");
                if ui.checkbox(&mut self.st.settings.steam_playtime, "Use Steam's playtime for games installed through Steam").changed() {
                    self.dirty = true;
                    if self.st.settings.steam_playtime {
                        self.steam_next = Some(Instant::now());
                    }
                }
                ui.horizontal(|ui| {
                    ui.label("Steam folder");
                    if ui.add(egui::TextEdit::singleline(&mut self.st.settings.steam_dir).hint_text("detected automatically").desired_width(320.0)).changed() {
                        self.dirty = true;
                    }
                    if ui.add_enabled(!self.steam_busy, egui::Button::new("Import now")).clicked() {
                        self.steam_note = None;
                        self.read_steam(true);
                    }
                });
                if self.steam_busy {
                    ui.weak("Reading Steam...");
                }
                if let Some((t, err)) = &self.steam_note {
                    ui.label(RichText::new(t).color(if *err { Color32::from_rgb(230, 110, 110) } else { Color32::from_rgb(120, 200, 140) }));
                }
                ui.weak("CaVault reads the numbers the Steam client keeps on this computer (nothing is sent anywhere and no Steam account key is needed). A library game counts as a Steam game when it was found through Steam's store lookup, when its program sits in a Steam library folder, or when its title matches an installed Steam game. Steam's total is shown for it, plus anything CaVault timed since. Steam only writes the numbers when a game closes, sometimes only when Steam itself is closed, so the figure can lag a little. The per-day history only contains what CaVault timed itself.");
                ui.add_space(14.0);

                ui.heading("Updates");
                ui.label(RichText::new(format!("This is CaVault {}.", crate::updater::CURRENT)).strong());
                ui.checkbox(&mut self.st.settings.check_updates, "Check for a newer version when CaVault starts");
                ui.horizontal(|ui| {
                    ui.label("Releases repository");
                    ui.add(egui::TextEdit::singleline(&mut self.st.settings.update_repo).hint_text("owner/cavault").desired_width(240.0));
                    if ui.add_enabled(!self.update.checking, egui::Button::new("Check now")).clicked() {
                        self.dirty = true;
                        self.save_if_dirty();
                        self.check_for_update(true);
                    }
                    if self.update.checking {
                        ui.spinner();
                    }
                });
                if let Some((msg, is_err)) = &self.update.message {
                    ui.colored_label(if *is_err { RED } else { GREEN }, msg);
                }
                if let Some(rel) = self.update.available.clone() {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("{} is available.", rel.tag)).strong());
                        if self.update.ready {
                            ui.label("Installed - use the Restart button at the top.");
                        } else if ui.add_enabled(!self.update.installing, egui::Button::new("Download and install")).clicked() {
                            self.install_update();
                        }
                        if self.update.installing {
                            ui.spinner();
                        }
                    });
                    if !rel.notes.is_empty() {
                        ui.weak(&rel.notes);
                    }
                }
                ui.weak("Point this at the GitHub repository whose Releases hold the CaVault files (the included workflow publishes them when you push a tag like v0.3.0). Downloads are verified against the published .sha256 file before they replace the program.");
                ui.add_space(14.0);

                ui.heading("Backup");
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Export backup (JSON)...").clicked() {
                        self.pick(PickPurpose::ExportJson);
                    }
                    if ui.button("Export library (CSV)...").clicked() {
                        self.pick(PickPurpose::ExportCsv);
                    }
                    if ui.button("Import backup...").clicked() {
                        self.pick(PickPurpose::ImportBackup);
                    }
                });
                ui.weak("A backup holds your library, wishlist, notes, tags and play history - never your tokens or keys. Importing merges: the newest edit of each game wins and nothing is deleted. Playtime is restored only from a backup made on this same device.");
                ui.weak(format!("CaVault also keeps a daily safety copy of its data (last 7) in {}", self.data_dir.join("backups").display()));
                ui.add_space(14.0);

                ui.heading("Data");
                ui.label(format!("Stored in: {}", self.data_dir.display()));
                ui.weak("To make CaVault portable, create an empty file named portable.txt next to the executable; data is then kept in a cavault-data folder beside it.");

                if self.st.settings != before {
                    self.st.settings.device_name = if self.st.settings.device_name.trim().is_empty() { crate::model::default_device_name() } else { self.st.settings.device_name.clone() };
                    self.dirty = true;
                }
                ui.add_space(6.0);
                ui.label(RichText::new(format!("CaVault {} ({} {})", crate::updater::CURRENT, std::env::consts::OS, std::env::consts::ARCH)).weak());
            });
        });
    }
}
