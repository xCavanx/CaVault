//! Scan tab: choose folders, find games, review, add.

use crate::app::*;
use crate::events::*;
use crate::scanner;
use crate::theme::*;
use eframe::egui::{self, RichText, Ui};
use std::sync::atomic::Ordering;

impl App {
    pub fn scan_ui(&mut self, ui: &mut Ui) {
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                ui.heading("Find games on this computer");
                ui.weak("Every folder directly inside a scan folder is treated as one game. Loose .exe files directly inside a scan folder count too (handy for CD images that became a single .exe).");
                ui.add_space(8.0);

                ui.label(RichText::new("Folders to scan").strong());
                let mut remove = None;
                for (i, root) in self.st.settings.scan_roots.iter().enumerate() {
                    ui.horizontal(|ui| {
                        if ui.small_button("x").on_hover_text("Remove this folder").clicked() {
                            remove = Some(i);
                        }
                        let exists = std::path::Path::new(root).is_dir();
                        ui.label(RichText::new(root).color(if exists { ui.visuals().text_color() } else { RED }));
                        if !exists {
                            ui.weak("(not found)");
                        }
                    });
                }
                if let Some(i) = remove {
                    self.st.settings.scan_roots.remove(i);
                    self.dirty = true;
                }
                ui.horizontal(|ui| {
                    let r = ui.add(egui::TextEdit::singleline(&mut self.scan.new_root).hint_text("type or paste a folder path").desired_width(340.0));
                    let add = ui.button("Add").clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                    if add && !self.scan.new_root.trim().is_empty() {
                        let p = self.scan.new_root.trim().trim_matches('"').to_string();
                        if !self.st.settings.scan_roots.contains(&p) {
                            self.st.settings.scan_roots.push(p);
                            self.dirty = true;
                        }
                        self.scan.new_root.clear();
                    }
                    if ui.button("Browse...").clicked() {
                        self.pick(PickPurpose::ScanRoot);
                    }
                    if ui.button("Add usual game folders").clicked() {
                        for d in scanner::default_roots() {
                            let s = d.to_string_lossy().to_string();
                            if !self.st.settings.scan_roots.contains(&s) {
                                self.st.settings.scan_roots.push(s);
                                self.dirty = true;
                            }
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("Look this many folders deep");
                    if ui.add(egui::DragValue::new(&mut self.st.settings.scan_depth).range(1..=8)).changed() {
                        self.dirty = true;
                    }
                });
                ui.add_space(6.0);

                if ui.checkbox(&mut self.st.settings.scan_auto_add, "Add found games to the library automatically").changed() {
                    self.dirty = true;
                }
                ui.horizontal(|ui| {
                    if self.scan.running {
                        ui.spinner();
                        ui.label(format!("Scanning... {} folders looked at", self.scan.progress.dirs.load(Ordering::Relaxed)));
                        if ui.button("Stop").clicked() {
                            self.scan.progress.cancel.store(true, Ordering::Relaxed);
                        }
                    } else if ui.button(RichText::new("Scan now").size(16.0).strong()).clicked() {
                        self.start_scan();
                    }
                });
                ui.separator();

                if self.scan.skipped_removed > 0 {
                    ui.weak(match self.scan.skipped_removed {
                        1 => "1 game you removed earlier was skipped.".to_string(),
                        n => format!("{n} games you removed earlier were skipped."),
                    });
                }
                self.removed_section(ui);
                if self.scan.rows.is_empty() {
                    if !self.scan.last_added.is_empty() {
                        ui.label(RichText::new(format!("Added by the last scan ({})", self.scan.last_added.len())).strong().color(GREEN));
                        ui.weak(self.scan.last_added.join("  -  "));
                        ui.weak("Wrong one? Open it in the Library and use Remove, or fix its executable there. Cover art is looked up automatically.");
                        ui.add_space(6.0);
                    }
                    if self.scan.scanned_once && !self.scan.running && self.scan.last_added.is_empty() {
                        ui.label("No new games found. Games already in your library are skipped; check the folders and depth above.");
                    }
                    if !self.st.ignored.is_empty() {
                        ui.horizontal(|ui| {
                            ui.weak(format!("{} ignored executables are hidden from results.", self.st.ignored.len()));
                            if ui.small_button("Reset ignored").clicked() {
                                self.st.ignored.clear();
                                self.dirty = true;
                            }
                        });
                    }
                    return;
                }

                let n_sel = self.scan.rows.iter().filter(|r| r.selected).count();
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("{} possible games", self.scan.rows.len())).strong());
                    if ui.small_button("Select all").clicked() {
                        self.scan.rows.iter_mut().for_each(|r| r.selected = true);
                    }
                    if ui.small_button("Select none").clicked() {
                        self.scan.rows.iter_mut().for_each(|r| r.selected = false);
                    }
                    if ui.add_enabled(n_sel > 0, egui::Button::new(RichText::new(format!("Add {n_sel} selected to library")).strong())).clicked() {
                        self.add_selected_scan_rows();
                    }
                });
                ui.weak("Untick anything that is not a game (tools, installers). Pick a different executable from the drop-down if the guess is wrong.");

                let mut ignore = None;
                for (i, row) in self.scan.rows.iter_mut().enumerate() {
                    egui::Frame::new().fill(CARD_BG).corner_radius(egui::CornerRadius::same(8)).inner_margin(8.0).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut row.selected, "");
                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    ui.add(egui::TextEdit::singleline(&mut row.name).desired_width(260.0));
                                    let current = &row.cand.exes[row.chosen];
                                    let label = current.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
                                    egui::ComboBox::from_id_salt(("exe", i)).selected_text(label).width(220.0).show_ui(ui, |ui| {
                                        for (k, e) in row.cand.exes.iter().enumerate() {
                                            let rel = e.strip_prefix(&row.cand.dir).unwrap_or(e).to_string_lossy().to_string();
                                            ui.selectable_value(&mut row.chosen, k, rel);
                                        }
                                    });
                                    if ui.small_button("Ignore").on_hover_text("Never suggest this again").clicked() {
                                        ignore = Some(i);
                                    }
                                });
                                ui.weak(row.cand.exes[row.chosen].to_string_lossy());
                            });
                        });
                    });
                }
                if let Some(i) = ignore {
                    self.ignore_scan_row(i);
                }
            });
        });
    }

    /// Games removed on purpose: never offered again by a scan, restorable here.
    fn removed_section(&mut self, ui: &mut Ui) {
        if self.st.removed.is_empty() {
            return;
        }
        let mut restore = None;
        let mut entries: Vec<(&String, &crate::model::RemovedGame)> = self.st.removed.iter().collect();
        entries.sort_by_key(|(_, r)| crate::model::sort_key(&r.name));
        egui::CollapsingHeader::new(format!("Removed games ({}) - never added again by a scan", entries.len())).id_salt("removed_games").show(ui, |ui| {
            for (id, r) in entries {
                ui.horizontal(|ui| {
                    if ui.small_button("Restore").on_hover_text("Put it back in the library").clicked() {
                        restore = Some(id.clone());
                    }
                    ui.label(if r.name.is_empty() { id.as_str() } else { r.name.as_str() });
                });
            }
        });
        if let Some(id) = restore {
            self.restore_game(&id);
        }
    }
}
