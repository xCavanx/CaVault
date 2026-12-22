//! Library tab: searchable cover grid, bulk editing and the detail panel.

use crate::app::*;
use crate::events::*;
use crate::model::*;
use crate::theme::*;
use crate::ui_common::*;
use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, RichText, Sense, Stroke, StrokeKind, Ui, vec2};

const LIST_ROW_H: f32 = 34.0;

/// Add / remove one tag (case-insensitive) in a list.
fn add_tag(tags: &mut Vec<String>, tag: &str) {
    if !tags.iter().any(|t| t.eq_ignore_ascii_case(tag)) {
        tags.push(tag.to_string());
        tags.sort_by_key(|t| t.to_lowercase());
    }
}
fn remove_tag(tags: &mut Vec<String>, tag: &str) {
    tags.retain(|t| !t.eq_ignore_ascii_case(tag));
}

impl App {
    fn has_cover(&self, id: &str) -> bool {
        crate::covers::path(&self.covers_dir, &cover_key_game(id)).exists()
    }

    fn visible_games(&self) -> Vec<String> {
        let q = self.lib.query.trim().to_lowercase();
        let mut ids: Vec<String> = self
            .st
            .games
            .iter()
            .filter(|(_, g)| !g.meta.deleted)
            .filter(|(_, g)| !self.lib.only_installed || g.local.exe.is_some())
            .filter(|(_, g)| !self.lib.only_favourites || g.meta.favourite)
            .filter(|(_, g)| self.lib.status.is_none_or(|s| g.meta.status == s))
            .filter(|(_, g)| self.lib.tag.as_ref().is_none_or(|t| g.meta.tags.iter().any(|x| x.eq_ignore_ascii_case(t))))
            .filter(|(_, g)| {
                q.is_empty()
                    || g.meta.name.to_lowercase().contains(&q)
                    || g.meta.genres.iter().any(|x| x.to_lowercase().contains(&q))
                    || g.meta.tags.iter().any(|x| x.to_lowercase().contains(&q))
                    || g.meta.developer.to_lowercase().contains(&q)
            })
            .filter(|(id, _)| !self.lib.only_no_cover || !self.has_cover(id))
            .map(|(id, _)| id.clone())
            .collect();
        let name = |id: &String| sort_key(&self.st.games[id].meta.name);
        match self.sort {
            Sort::Name => ids.sort_by_cached_key(name),
            Sort::RecentlyPlayed => ids.sort_by_cached_key(|id| (std::cmp::Reverse(self.st.last_played(id)), name(id))),
            Sort::MostPlayed => ids.sort_by_cached_key(|id| (std::cmp::Reverse(self.st.total_seconds(id)), name(id))),
            Sort::RecentlyAdded => ids.sort_by_cached_key(|id| (std::cmp::Reverse(self.st.games[id].local.added_at), name(id))),
        }
        ids
    }

    pub fn library_ui(&mut self, ui: &mut Ui) {
        let ids = self.visible_games();
        let single = if self.lib.bulk_mode { None } else { self.lib.selected.clone().filter(|id| self.game_alive(id)) };
        if let Some(id) = single {
            egui::Panel::right("game_detail").default_size(340.0).size_range(300.0..=520.0).resizable(true).show(ui, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| self.game_detail(ui, &id));
            });
        }
        egui::CentralPanel::default().show(ui, |ui| {
            self.library_toolbar(ui, ids.len());
            if self.lib.bulk_mode {
                self.bulk_bar(ui, &ids);
            }
            if !self.lib.bulk_mode {
                self.art_banner(ui);
            }
            ui.add_space(2.0);
            if ids.is_empty() {
                self.library_empty_state(ui);
                return;
            }
            if self.list_mode {
                self.game_list(ui, &ids);
            } else {
                self.game_grid(ui, &ids);
            }
        });
        self.add_game_window(ui.ctx());
    }

    fn library_toolbar(&mut self, ui: &mut Ui, shown: usize) {
        ui.horizontal_wrapped(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.lib.query).hint_text("Search title, genre, tag...").desired_width(200.0));
            egui::ComboBox::from_id_salt("sort").selected_text(format!("Sort: {}", self.sort.label())).show_ui(ui, |ui| {
                for s in Sort::ALL {
                    ui.selectable_value(&mut self.sort, s, s.label());
                }
            });
            egui::ComboBox::from_id_salt("status_filter")
                .selected_text(self.lib.status.map(|s| s.label()).unwrap_or("All statuses"))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.lib.status, None, "All statuses");
                    for s in Status::ALL {
                        ui.selectable_value(&mut self.lib.status, Some(s), s.label());
                    }
                });
            let all_tags: std::collections::BTreeSet<String> =
                self.st.games.values().filter(|g| !g.meta.deleted).flat_map(|g| g.meta.tags.iter().cloned()).collect();
            if !all_tags.is_empty() {
                egui::ComboBox::from_id_salt("tag_filter").selected_text(self.lib.tag.clone().map(|t| format!("Tag: {t}")).unwrap_or_else(|| "All tags".into())).show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.lib.tag, None, "All tags");
                    for t in all_tags {
                        ui.selectable_value(&mut self.lib.tag, Some(t.clone()), t);
                    }
                });
            }
            ui.checkbox(&mut self.lib.only_installed, "Installed here");
            ui.checkbox(&mut self.lib.only_favourites, "Favourites");
            ui.checkbox(&mut self.lib.only_no_cover, "No cover");
        });
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.list_mode, false, "Grid");
            ui.selectable_value(&mut self.list_mode, true, "List");
            if !self.list_mode {
                ui.label("Size");
                if ui.add(egui::Slider::new(&mut self.st.settings.card_width, 90.0..=200.0).show_value(false)).changed() {
                    self.dirty = true;
                }
            }
            if ui.selectable_label(self.lib.bulk_mode, "Select several").on_hover_text("Tick games to change them all at once (Ctrl+click also works)").clicked() {
                self.lib.bulk_mode = !self.lib.bulk_mode;
                if !self.lib.bulk_mode {
                    self.lib.bulk.clear();
                }
            }
            if ui.button("+ Add game").clicked() {
                self.lib.add_open = true;
            }
            if ui.button("Install game...").on_hover_text("Run a game's setup program (e.g. a FitGirl repack) in its own Wine prefix and add the result").clicked() {
                self.open_install();
            }
        });
        let live: Vec<&String> = self.st.games.iter().filter(|(_, g)| !g.meta.deleted).map(|(id, _)| id).collect();
        let total: u64 = live.iter().map(|id| self.st.total_seconds(id)).sum();
        let here: u64 = self.st.games.values().filter(|g| !g.meta.deleted).map(|g| g.play.seconds).sum();
        let installed = self.st.games.values().filter(|g| !g.meta.deleted && g.local.exe.is_some()).count();
        ui.weak(format!(
            "{shown} shown of {} games  -  {installed} installed on this device  -  {} played in total ({} on this device)",
            live.len(),
            fmt_duration(total),
            fmt_duration(here)
        ));
    }

    /// Progress of the cover lookup and, when many games stay without art, a pointer to what helps.
    fn art_banner(&mut self, ui: &mut Ui) {
        let pending = self.art_pending();
        if self.art_paused && pending > 0 {
            ui.horizontal(|ui| {
                ui.colored_label(Color32::from_rgb(230, 170, 80), "Cover lookup paused - the cover services could not be reached.");
                if ui.small_button("Retry").clicked() {
                    self.art_paused = false;
                    self.art_check = true;
                }
            });
        } else if self.art_busy || pending > 0 {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak(format!("Looking up cover art... {pending} to go"));
            });
        }
        let missing = self.games_without_art();
        let has_misses = !self.st.art_tried.is_empty();
        if missing >= 3 && has_misses && !self.art_busy && pending == 0 && self.st.settings.rawg_key.trim().is_empty() && !self.lib.banner_dismissed {
            egui::Frame::new().fill(Color32::from_rgb(40, 36, 22)).corner_radius(CornerRadius::same(8)).inner_margin(8.0).show(ui, |ui| {
                ui.label(format!("{missing} games have no cover. Steam does not list many older titles - a free RAWG key (Settings) searches a much larger database."));
                ui.horizontal(|ui| {
                    if ui.button("Open Settings").clicked() {
                        self.tab = Tab::Settings;
                    }
                    if ui.button("Show games without a cover").clicked() {
                        self.lib.only_no_cover = true;
                    }
                    if ui.small_button("Dismiss").clicked() {
                        self.lib.banner_dismissed = true;
                    }
                });
                ui.weak("For a single game: select it, open Cover art > Find art & details and try a different title.");
            });
        }
    }

    // ------------------------------------------------------------ bulk editing

    fn bulk_apply(&mut self, f: impl Fn(&mut GameMeta)) {
        let ids: Vec<String> = self.lib.bulk.iter().cloned().collect();
        for id in ids {
            if let Some(g) = self.st.games.get_mut(&id).filter(|g| !g.meta.deleted) {
                f(&mut g.meta);
                g.meta.updated_at = now();
            }
        }
        self.shared_changed();
    }

    fn bulk_bar(&mut self, ui: &mut Ui, shown: &[String]) {
        egui::Frame::new().fill(Color32::from_rgb(24, 34, 52)).stroke(Stroke::new(1.0, ACCENT)).corner_radius(CornerRadius::same(8)).inner_margin(8.0).show(ui, |ui| {
            let n = self.lib.bulk.len();
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(format!("{n} selected")).strong());
                if ui.button(format!("Select all {} shown", shown.len())).clicked() {
                    self.lib.bulk.extend(shown.iter().cloned());
                }
                if ui.add_enabled(n > 0, egui::Button::new("Clear")).clicked() {
                    self.lib.bulk.clear();
                }
                if ui.button("Done").clicked() {
                    self.lib.bulk_mode = false;
                    self.lib.bulk.clear();
                }
            });
            if n == 0 {
                ui.weak("Click games to tick them, then use the actions here.");
                return;
            }
            ui.horizontal_wrapped(|ui| {
                egui::ComboBox::from_id_salt("bulk_status").selected_text("Set status").show_ui(ui, |ui| {
                    for s in Status::ALL {
                        if ui.selectable_label(false, s.label()).clicked() {
                            self.bulk_apply(|m| m.status = s);
                        }
                    }
                });
                if ui.button("Favourite").clicked() {
                    self.bulk_apply(|m| m.favourite = true);
                }
                if ui.button("Unfavourite").clicked() {
                    self.bulk_apply(|m| m.favourite = false);
                }
                ui.separator();
                ui.add(egui::TextEdit::singleline(&mut self.lib.bulk_tag).hint_text("tag").desired_width(110.0));
                let tag = self.lib.bulk_tag.trim().to_string();
                if ui.add_enabled(!tag.is_empty(), egui::Button::new("Add tag")).clicked() {
                    self.bulk_apply(|m| add_tag(&mut m.tags, &tag));
                }
                if ui.add_enabled(!tag.is_empty(), egui::Button::new("Remove tag")).clicked() {
                    self.bulk_apply(|m| remove_tag(&mut m.tags, &tag));
                }
            });
            ui.horizontal_wrapped(|ui| {
                if ui.button("Find cover art").on_hover_text("Look up art and details again for the selected games (replaces their cover)").clicked() {
                    for id in self.lib.bulk.clone() {
                        self.st.art_tried.remove(&id);
                        if !self.art_force.contains(&id) {
                            self.art_force.push_back(id);
                        }
                    }
                    self.art_paused = false;
                    self.toast(format!("Looking up art for {n} games..."));
                }
                if ui.button("Unlink from this device").on_hover_text("Forget the executable on this device (keeps the entries)").clicked() {
                    for id in self.lib.bulk.clone() {
                        if let Some(g) = self.st.games.get_mut(&id) {
                            g.local.exe = None;
                        }
                    }
                    self.shared_changed();
                }
                if self.lib.bulk_confirm_remove {
                    if ui.button(RichText::new(format!("Really remove {n} games (all devices)")).color(RED)).clicked() {
                        for id in self.lib.bulk.clone() {
                            self.remove_game(&id);
                        }
                        self.lib.bulk.clear();
                        self.lib.bulk_confirm_remove = false;
                    }
                    if ui.button("Cancel").clicked() {
                        self.lib.bulk_confirm_remove = false;
                    }
                } else if ui.button("Remove...").clicked() {
                    self.lib.bulk_confirm_remove = true;
                }
            });
        });
        ui.add_space(4.0);
    }

    fn library_empty_state(&mut self, ui: &mut Ui) {
        ui.add_space(60.0);
        ui.vertical_centered(|ui| {
            if self.st.games.values().all(|g| g.meta.deleted) {
                ui.label(RichText::new("Your library is empty").size(22.0));
                ui.add_space(6.0);
                ui.label("Let CaVault look for installed games, or add one by hand.");
                ui.add_space(10.0);
                if ui.button(RichText::new("Scan this computer for games").size(16.0)).clicked() {
                    self.tab = Tab::Scan;
                }
                if ui.button("+ Add a game manually").clicked() {
                    self.lib.add_open = true;
                }
            } else {
                ui.label("No games match the current search or filters.");
            }
        });
    }

    fn game_grid(&mut self, ui: &mut Ui, ids: &[String]) {
        let (card_w, card_h) = (self.card_w(), self.card_h());
        let spacing = ui.spacing().item_spacing;
        let cols = (((ui.available_width() + spacing.x) / (card_w + spacing.x)).floor() as usize).max(1);
        let rows = ids.len().div_ceil(cols);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, card_h, rows, |ui, range| {
            for r in range {
                ui.horizontal(|ui| {
                    for id in ids.iter().skip(r * cols).take(cols) {
                        self.game_card(ui, id);
                    }
                });
            }
        });
    }

    fn toggle_bulk(&mut self, id: &str) {
        self.lib.bulk_mode = true;
        if !self.lib.bulk.remove(id) {
            self.lib.bulk.insert(id.to_string());
        }
    }

    fn game_card(&mut self, ui: &mut Ui, id: &str) {
        let (card_w, cover_h, card_h) = (self.card_w(), self.cover_h(), self.card_h());
        let (rect, resp) = ui.allocate_exact_size(vec2(card_w, card_h), Sense::click());
        let Some(g) = self.st.games.get(id) else { return };
        let (name, installed, fav) = (g.meta.name.clone(), g.local.exe.is_some(), g.meta.favourite);
        let total = self.st.total_seconds(id) + self.live_extra(id);
        let is_running = self.running.contains_key(id);
        let in_bulk = self.lib.bulk.contains(id);
        let selected = in_bulk || (!self.lib.bulk_mode && self.lib.selected.as_deref() == Some(id));

        let cover_rect = egui::Rect::from_min_size(rect.min, vec2(card_w, cover_h));
        let tex = self.cover_tex(ui.ctx(), &cover_key_game(id));
        paint_cover(ui, cover_rect, tex, &name, !installed, true);
        outline(ui, cover_rect, card_frame_stroke(selected, resp.hovered()));

        let p = ui.painter();
        if fav {
            let c = cover_rect.right_top() + vec2(-14.0, 14.0);
            p.circle_filled(c, 11.0, Color32::from_black_alpha(140));
            paint_star(p, c, 8.0, GOLD, true);
        }
        if self.lib.bulk_mode {
            let box_rect = egui::Rect::from_min_size(cover_rect.left_top() + vec2(6.0, 6.0), vec2(20.0, 20.0));
            p.rect_filled(box_rect, CornerRadius::same(5), if in_bulk { ACCENT } else { Color32::from_black_alpha(150) });
            p.rect_stroke(box_rect, CornerRadius::same(5), Stroke::new(1.5, Color32::from_gray(200)), StrokeKind::Inside);
            if in_bulk {
                let c = box_rect.center();
                p.line_segment([c + vec2(-5.0, 0.0), c + vec2(-1.5, 4.0)], Stroke::new(2.2, Color32::WHITE));
                p.line_segment([c + vec2(-1.5, 4.0), c + vec2(6.0, -4.5)], Stroke::new(2.2, Color32::WHITE));
            }
        } else if !installed {
            p.text(cover_rect.left_top() + vec2(6.0, 5.0), Align2::LEFT_TOP, "not installed", FontId::proportional(10.5), Color32::from_white_alpha(200));
        }
        if is_running {
            let band = egui::Rect::from_min_size(cover_rect.left_bottom() - vec2(0.0, 20.0), vec2(card_w, 20.0));
            p.rect_filled(band, CornerRadius::same(4), Color32::from_rgba_unmultiplied(20, 90, 50, 230));
            let secs = self.running[id].started.elapsed().as_secs();
            p.text(band.center(), Align2::CENTER_CENTER, format!("PLAYING {}", fmt_clock(secs)), FontId::proportional(11.5), Color32::WHITE);
        }

        let mut job = egui::text::LayoutJob::simple(name.clone(), FontId::proportional(13.5), Color32::from_gray(225), card_w);
        job.wrap.max_rows = 1;
        job.wrap.break_anywhere = true;
        let galley = ui.painter().layout_job(job);
        ui.painter().galley(rect.left_top() + vec2(2.0, cover_h + 4.0), galley, Color32::WHITE);
        ui.painter().text(rect.left_top() + vec2(2.0, cover_h + 24.0), Align2::LEFT_TOP, fmt_duration(total), FontId::proportional(11.5), Color32::from_gray(140));

        if resp.clicked() {
            if self.lib.bulk_mode || ui.input(|i| i.modifiers.command) {
                self.toggle_bulk(id);
            } else {
                self.lib.selected = Some(id.to_string());
                self.lib.confirm_remove = false;
            }
        }
        if resp.double_clicked() && !self.lib.bulk_mode {
            self.play(id);
        }
        resp.context_menu(|ui| {
            if ui.add_enabled(installed && !is_running, egui::Button::new("Play")).clicked() {
                self.play(id);
                ui.close();
            }
            if ui.button(if fav { "Remove from favourites" } else { "Add to favourites" }).clicked() {
                if let Some(g) = self.st.games.get_mut(id) {
                    g.meta.favourite = !g.meta.favourite;
                    g.meta.updated_at = now();
                }
                self.shared_changed();
                ui.close();
            }
            if ui.button("Select several...").clicked() {
                self.toggle_bulk(id);
                ui.close();
            }
        });
    }

    fn game_list(&mut self, ui: &mut Ui, ids: &[String]) {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, LIST_ROW_H, ids.len(), |ui, range| {
            for id in &ids[range] {
                let Some(g) = self.st.games.get(id) else { continue };
                let (name, installed, fav, status) = (g.meta.name.clone(), g.local.exe.is_some(), g.meta.favourite, g.meta.status);
                let total = self.st.total_seconds(id);
                let last = self.st.last_played(id);
                let in_bulk = self.lib.bulk.contains(id);
                let selected = in_bulk || (!self.lib.bulk_mode && self.lib.selected.as_deref() == Some(id.as_str()));
                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), LIST_ROW_H - 4.0), Sense::click());
                if selected || resp.hovered() {
                    ui.painter().rect_filled(rect, CornerRadius::same(6), if selected { Color32::from_rgb(38, 56, 90) } else { Color32::from_gray(34) });
                }
                let p = ui.painter();
                let col = if installed { Color32::from_gray(225) } else { Color32::from_gray(130) };
                let mut x = rect.left() + 8.0;
                if self.lib.bulk_mode {
                    let b = egui::Rect::from_center_size(egui::pos2(x + 8.0, rect.center().y), vec2(16.0, 16.0));
                    p.rect_filled(b, CornerRadius::same(4), if in_bulk { ACCENT } else { Color32::from_gray(50) });
                    p.rect_stroke(b, CornerRadius::same(4), Stroke::new(1.2, Color32::from_gray(170)), StrokeKind::Inside);
                    x += 24.0;
                }
                if fav {
                    paint_star(p, egui::pos2(x + 6.0, rect.center().y), 7.0, GOLD, true);
                }
                x += 22.0;
                p.text(egui::pos2(x, rect.center().y), Align2::LEFT_CENTER, &name, FontId::proportional(15.0), col);
                let right = rect.right() - 10.0;
                p.text(egui::pos2(right, rect.center().y), Align2::RIGHT_CENTER, last.map(fmt_ago).unwrap_or_default(), FontId::proportional(13.0), Color32::from_gray(130));
                p.text(egui::pos2(right - 130.0, rect.center().y), Align2::RIGHT_CENTER, fmt_duration(total), FontId::proportional(14.0), Color32::from_gray(190));
                p.text(egui::pos2(right - 220.0, rect.center().y), Align2::RIGHT_CENTER, status.label(), FontId::proportional(13.0), Color32::from_gray(130));
                if resp.clicked() {
                    if self.lib.bulk_mode || ui.input(|i| i.modifiers.command) {
                        self.toggle_bulk(id);
                    } else {
                        self.lib.selected = Some(id.clone());
                        self.lib.confirm_remove = false;
                    }
                }
                if resp.double_clicked() && !self.lib.bulk_mode {
                    self.play(id);
                }
            }
        });
    }

    fn game_detail(&mut self, ui: &mut Ui, id: &str) {
        let Some(orig) = self.st.games.get(id).cloned() else { return };
        let mut g = orig.clone();
        let ctx = ui.ctx().clone();
        let is_running = self.running.contains_key(id);
        let target = Target::Game(id.to_string());
        let playable = g.local.exe.is_some();

        // ---- header: small cover beside name + play
        ui.horizontal_top(|ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(112.0, 168.0), Sense::hover());
            let tex = self.cover_tex(&ctx, &cover_key_game(id));
            paint_cover(ui, rect, tex, &g.meta.name, false, false);
            ui.vertical(|ui| {
                ui.add(egui::TextEdit::singleline(&mut g.meta.name).font(egui::TextStyle::Heading).desired_width(ui.available_width()));
                let label = if is_running {
                    format!("Running  {}", fmt_clock(self.running[id].started.elapsed().as_secs()))
                } else if playable {
                    "Play".to_string()
                } else {
                    "Not installed here".to_string()
                };
                let fill = if playable && !is_running { Color32::from_rgb(40, 120, 70) } else { Color32::from_gray(50) };
                let btn = egui::Button::new(RichText::new(label).size(17.0).strong()).fill(fill).min_size(vec2(ui.available_width(), 34.0));
                if ui.add_enabled(playable && !is_running, btn).clicked() {
                    self.play(id);
                }
                let total = self.st.total_seconds(id) + self.live_extra(id);
                ui.label(RichText::new(fmt_duration(total)).size(20.0).strong());
                ui.weak(format!(
                    "{} launches  -  last {}",
                    self.st.total_launches(id),
                    self.st.last_played(id).map(fmt_ago).unwrap_or_else(|| "never".into())
                ));
                if cfg!(unix) {
                    ui.weak(format!("Starts {}", self.launch_method(id)));
                }
                let recent = self.st.recent_seconds(id, 30);
                if recent > 0 {
                    ui.weak(format!("{} in the last 30 days", fmt_duration(recent)));
                }
            });
        });

        egui::CollapsingHeader::new("Cover art").id_salt("cover_tools").show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui.button("Find art & details...").clicked() {
                    self.open_picker(target.clone(), g.meta.name.clone());
                }
                if ui.button("Image file...").clicked() {
                    self.pick(PickPurpose::Cover(target.clone()));
                }
                if ui.button("Remove cover").clicked() {
                    self.remove_cover(&target);
                }
            });
            ui.horizontal(|ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut self.lib.cover_input).hint_text("or paste an image URL").desired_width(190.0));
                let go = ui.button("Use URL").clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                if go && self.lib.cover_input.trim().starts_with("http") {
                    self.set_cover_from_url(&target, self.lib.cover_input.trim().to_string());
                    self.lib.cover_input.clear();
                }
            });
            ui.weak("Not found? Use Find art with a different title - old games are often listed under a shorter name. You can also drag an image file onto the window.");
        });

        // ---- per device playtime
        egui::Grid::new("runtime").num_columns(2).spacing([14.0, 3.0]).show(ui, |ui| {
            ui.label(format!("This device ({})", self.st.settings.device_name));
            ui.label(fmt_duration(self.st.games[id].play.seconds + self.live_extra(id)));
            ui.end_row();
            for d in self.st.devices.values() {
                if let Some(p) = d.play.get(id).filter(|p| p.seconds > 0) {
                    ui.label(&d.device);
                    ui.label(fmt_duration(p.seconds));
                    ui.end_row();
                }
            }
        });
        let elsewhere = self.st.installed_elsewhere(id);
        if !elsewhere.is_empty() {
            ui.weak(format!("Also installed on: {}", elsewhere.join(", ")));
        }
        ui.separator();

        // ---- personal
        ui.horizontal(|ui| {
            ui.label("Status");
            egui::ComboBox::from_id_salt("status").selected_text(g.meta.status.label()).show_ui(ui, |ui| {
                for s in Status::ALL {
                    ui.selectable_value(&mut g.meta.status, s, s.label());
                }
            });
            ui.checkbox(&mut g.meta.favourite, "Favourite");
        });
        if self.lib.tags_buf.0 != id {
            self.lib.tags_buf = (id.to_string(), g.meta.tags.join(", "));
        }
        ui.horizontal(|ui| {
            ui.label("Tags");
            let r = ui.add(egui::TextEdit::singleline(&mut self.lib.tags_buf.1).hint_text("co-op, needs patch, ...").desired_width(f32::INFINITY));
            if r.changed() {
                let mut tags = vec![];
                for t in self.lib.tags_buf.1.split(',').map(str::trim).filter(|t| !t.is_empty()) {
                    add_tag(&mut tags, t);
                }
                g.meta.tags = tags;
            }
        });
        ui.label("Notes");
        ui.add(egui::TextEdit::multiline(&mut g.meta.notes).desired_rows(3).desired_width(f32::INFINITY).hint_text("Anything you want to remember: patches, DOSBox settings, where you stopped..."));

        egui::CollapsingHeader::new("Details").id_salt("details").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label("Year");
                let mut y = g.meta.year.unwrap_or(0);
                ui.add(egui::DragValue::new(&mut y).range(0..=2100).speed(0.2));
                g.meta.year = if y == 0 { None } else { Some(y) };
            });
            ui.horizontal(|ui| {
                ui.label("Developer");
                ui.add(egui::TextEdit::singleline(&mut g.meta.developer).desired_width(f32::INFINITY));
            });
            if self.lib.genres_buf.0 != id {
                self.lib.genres_buf = (id.to_string(), g.meta.genres.join(", "));
            }
            ui.horizontal(|ui| {
                ui.label("Genres");
                let r = ui.add(egui::TextEdit::singleline(&mut self.lib.genres_buf.1).hint_text("comma separated").desired_width(f32::INFINITY));
                if r.changed() {
                    g.meta.genres = self.lib.genres_buf.1.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
                }
            });
            ui.add(egui::TextEdit::multiline(&mut g.meta.description).desired_rows(3).desired_width(f32::INFINITY).hint_text("Description"));
        });

        // ---- DLC & expansions
        let dlc_total = g.meta.dlc.len();
        let dlc_owned = g.meta.dlc.iter().filter(|d| d.owned).count();
        let dlc_title = if dlc_total == 0 { "DLC & expansions".to_string() } else { format!("DLC & expansions ({dlc_owned} of {dlc_total} owned)") };
        egui::CollapsingHeader::new(dlc_title).id_salt("dlc").default_open(dlc_total > 0).show(ui, |ui| {
            let mut remove = None;
            let mut to_wishlist = None;
            for (i, d) in g.meta.dlc.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    ui.checkbox(&mut d.owned, "").on_hover_text("I own this");
                    let name = RichText::new(&d.name).color(if d.owned { Color32::from_gray(225) } else { Color32::from_gray(150) });
                    ui.add(egui::Label::new(name).truncate());
                });
                ui.horizontal(|ui| {
                    ui.add_space(26.0);
                    let info = [d.year.map(|y| y.to_string()).unwrap_or_default(), d.price.clone()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("  -  ");
                    ui.weak(if info.is_empty() { "no details".to_string() } else { info });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("x").on_hover_text("Remove from this list").clicked() {
                            remove = Some(i);
                        }
                        if !d.owned && ui.small_button("Wishlist").on_hover_text("Add this to your wishlist").clicked() {
                            to_wishlist = Some(i);
                        }
                        if d.store_url.starts_with("http") && ui.small_button("Store").clicked() {
                            ui.ctx().open_url(egui::OpenUrl::new_tab(&d.store_url));
                        }
                    });
                });
                ui.add_space(2.0);
            }
            if let Some(i) = remove {
                g.meta.dlc.remove(i);
            }
            if let Some(i) = to_wishlist {
                self.dlc_to_wishlist(id, i);
            }
            ui.horizontal(|ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut self.lib.dlc_input).hint_text("add a DLC or expansion you own").desired_width(ui.available_width() - 70.0));
                let go = ui.button("Add").clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                let name = self.lib.dlc_input.trim().to_string();
                if go && !name.is_empty() {
                    if !g.meta.dlc.iter().any(|d| same_title(&d.name, &name)) {
                        g.meta.dlc.push(Dlc { name, owned: true, ..Default::default() });
                    }
                    self.lib.dlc_input.clear();
                }
            });
            ui.horizontal(|ui| {
                let busy = self.dlc_busy.contains(id);
                if ui.add_enabled(!busy, egui::Button::new("Find DLC online")).on_hover_text("Looks the game up on Steam (and RAWG, if you set a key) and lists its DLC and expansions as not owned").clicked() {
                    self.start_dlc_lookup(id);
                }
                if busy {
                    ui.spinner();
                }
            });
            if let Some((gid, msg, is_err)) = &self.dlc_note {
                if gid == id {
                    ui.colored_label(if *is_err { RED } else { GREEN }, msg);
                }
            }
            if dlc_total == 0 && !self.dlc_busy.contains(id) {
                ui.weak("Tick the ones you own. Old expansion packs are often missing online - add them by hand.");
            }
        });

        egui::CollapsingHeader::new("On this device").id_salt("local").default_open(!playable).show(ui, |ui| {
            ui.weak("Paths and launch options are never synced - each device has its own.");
            let mut exe = g.local.exe.clone().unwrap_or_default();
            ui.horizontal(|ui| {
                ui.label("Executable");
                if ui.button("Browse...").clicked() {
                    self.pick(PickPurpose::GameExe(id.to_string()));
                }
            });
            ui.add(egui::TextEdit::singleline(&mut exe).hint_text("full path to the .exe").desired_width(f32::INFINITY));
            let exe = exe.trim().trim_matches('"').to_string();
            g.local.exe = if exe.is_empty() { None } else { Some(exe) };
            if let Some(e) = &g.local.exe {
                if !std::path::Path::new(e).exists() {
                    ui.colored_label(RED, "That file does not exist.");
                }
            }
            ui.label("Launch arguments");
            ui.add(egui::TextEdit::singleline(&mut g.local.args).hint_text("e.g. -windowed -nocd").desired_width(f32::INFINITY));
            if cfg!(unix) {
                ui.label("Runner for this game (blank = global)");
                ui.add(egui::TextEdit::singleline(&mut g.local.runner).hint_text("e.g. wine, umu-run, env WINEPREFIX=... wine").desired_width(f32::INFINITY));
            }
            #[cfg(unix)]
            {
                ui.add_space(4.0);
                ui.label(RichText::new("Wine / Proton setup").strong());
                let default_prefix = crate::installer::default_prefix(&self.data_dir, &g.meta.name);
                self.wine_setup_editor(ui, &mut g.local.wine, true, &default_prefix, Some(id.to_string()), "game_wine");
                if g.local.wine.kind != RunnerKind::Global {
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("Run another program here...").on_hover_text("Run a patch, a DLC installer or winecfg inside this game's prefix").clicked() {
                            self.pick(PickPurpose::RunInPrefix(id.to_string()));
                        }
                        if ui.button("Open prefix folder").clicked() {
                            ui.ctx().open_url(egui::OpenUrl::new_tab(format!("file://{}", g.local.wine.prefix.trim())));
                        }
                    });
                }
                ui.add_space(4.0);
            }
            ui.label("Process to watch (optional)");
            ui.add(egui::TextEdit::singleline(&mut g.local.track_process).hint_text("e.g. game.exe - for games that start via a launcher").desired_width(f32::INFINITY))
                .on_hover_text("If the launched program just starts another one and exits, CaVault keeps counting playtime while a process with this name is running.");
        });

        ui.separator();
        ui.horizontal(|ui| {
            if ui.add_enabled(playable, egui::Button::new("Unlink from this device")).on_hover_text("Forget the executable on this device. Keeps the entry and playtime.").clicked() {
                g.local.exe = None;
            }
            if self.lib.confirm_remove {
                if ui.button(RichText::new("Really remove (all devices)").color(RED)).clicked() {
                    self.remove_game(id);
                    return;
                }
                if ui.button("Cancel").clicked() {
                    self.lib.confirm_remove = false;
                }
            } else if ui.button("Remove from library").clicked() {
                self.lib.confirm_remove = true;
            }
        });

        // ---- write back
        if g.meta != orig.meta || g.local != orig.local {
            let shared = g.meta != orig.meta;
            let presence_changed = g.local.exe.is_some() != orig.local.exe.is_some();
            if shared {
                g.meta.updated_at = now();
            }
            if let Some(slot) = self.st.games.get_mut(id) {
                if !slot.meta.deleted {
                    slot.meta = g.meta;
                    slot.local = g.local;
                }
            }
            if shared || presence_changed {
                self.shared_changed();
            } else {
                self.dirty = true;
            }
        }
    }

    pub fn add_game_window(&mut self, ctx: &egui::Context) {
        if !self.lib.add_open {
            return;
        }
        let mut open = true;
        let mut add = false;
        egui::Window::new("Add a game").open(&mut open).collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0)).show(ctx, |ui| {
            ui.label("Title");
            ui.add(egui::TextEdit::singleline(&mut self.lib.add_name).desired_width(360.0));
            ui.label("Executable on this device (optional)");
            ui.add(egui::TextEdit::singleline(&mut self.lib.add_exe).desired_width(360.0).hint_text("full path to the .exe"));
            ui.add_space(4.0);
            add = ui.add_enabled(!self.lib.add_name.trim().is_empty(), egui::Button::new("Add to library")).clicked();
            ui.weak("Tip: use the Scan tab to find many games at once.");
        });
        if add {
            let exe = self.lib.add_exe.trim().trim_matches('"').to_string();
            let (id, linked) = self.add_game(&self.lib.add_name.clone(), if exe.is_empty() { None } else { Some(exe) });
            self.lib.selected = Some(id);
            self.lib.add_name.clear();
            self.lib.add_exe.clear();
            open = false;
            if linked {
                self.toast("Matched a game from your other devices and linked it to this executable.");
            }
        }
        if !open {
            self.lib.add_open = false;
        }
    }
}

pub fn fmt_clock(secs: u64) -> String {
    format!("{:02}:{:02}:{:02}", secs / 3600, (secs % 3600) / 60, secs % 60)
}
