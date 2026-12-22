//! Wishlist tab: games you want, with cover art, price, priority and notes.

use crate::app::*;
use crate::events::*;
use crate::model::*;
use crate::theme::*;
use crate::ui_common::*;
use eframe::egui::{self, Align2, Color32, FontId, RichText, Sense, Ui, vec2};

fn priority_label(p: u8) -> &'static str {
    match p {
        3 => "High",
        1 => "Low",
        _ => "Medium",
    }
}

fn priority_color(p: u8) -> Color32 {
    match p {
        3 => RED,
        1 => Color32::from_gray(140),
        _ => GOLD,
    }
}

impl App {
    fn visible_wishes(&self) -> Vec<String> {
        let q = self.wish.query.trim().to_lowercase();
        let mut ids: Vec<String> = self
            .st
            .wishlist
            .iter()
            .filter(|(_, w)| !w.deleted)
            .filter(|(_, w)| q.is_empty() || w.title.to_lowercase().contains(&q) || w.genres.iter().any(|g| g.to_lowercase().contains(&q)))
            .map(|(id, _)| id.clone())
            .collect();
        ids.sort_by_cached_key(|id| {
            let w = &self.st.wishlist[id];
            (std::cmp::Reverse(w.priority), sort_key(&w.title))
        });
        ids
    }

    pub fn wishlist_ui(&mut self, ui: &mut Ui) {
        let ids = self.visible_wishes();
        if let Some(id) = self.wish.selected.clone().filter(|id| self.wish_alive(id)) {
            egui::Panel::right("wish_detail").default_size(350.0).size_range(300.0..=520.0).resizable(true).show(ui, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| self.wish_detail(ui, &id));
            });
        }
        egui::CentralPanel::default().show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.wish.query).hint_text("Filter wishlist...").desired_width(220.0));
                if ui.button(RichText::new("+ Find a game to add").strong()).clicked() {
                    let id = self.new_wish_id("new");
                    self.open_picker(Target::NewWish(id), String::new());
                }
                if ui.button("Add by hand").clicked() {
                    let id = self.add_wish_manual("New wish");
                    self.wish.selected = Some(id);
                }
            });
            let total: usize = self.st.wishlist.values().filter(|w| !w.deleted).count();
            ui.weak(format!("{} shown of {total} wishlist items", ids.len()));
            if ids.is_empty() {
                ui.add_space(60.0);
                ui.vertical_centered(|ui| {
                    if total == 0 {
                        ui.label(RichText::new("Nothing on your wishlist yet").size(22.0));
                        ui.label("Search for a game to add it with cover art, release year and price.");
                    } else {
                        ui.label("Nothing matches the filter.");
                    }
                });
                return;
            }
            let (card_w, card_h) = (self.card_w(), self.card_h());
            let spacing = ui.spacing().item_spacing;
            let cols = (((ui.available_width() + spacing.x) / (card_w + spacing.x)).floor() as usize).max(1);
            let rows = ids.len().div_ceil(cols);
            egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, card_h, rows, |ui, range| {
                for r in range {
                    ui.horizontal(|ui| {
                        for id in ids.iter().skip(r * cols).take(cols) {
                            self.wish_card(ui, id);
                        }
                    });
                }
            });
        });
    }

    fn wish_card(&mut self, ui: &mut Ui, id: &str) {
        let (card_w, cover_h, card_h) = (self.card_w(), self.cover_h(), self.card_h());
        let (rect, resp) = ui.allocate_exact_size(vec2(card_w, card_h), Sense::click());
        let Some(w) = self.st.wishlist.get(id) else { return };
        let (title, price, prio, year) = (w.title.clone(), w.price.clone(), w.priority, w.year);
        let selected = self.wish.selected.as_deref() == Some(id);
        let cover_rect = egui::Rect::from_min_size(rect.min, vec2(card_w, cover_h));
        let tex = self.cover_tex(ui.ctx(), &cover_key_wish(id));
        paint_cover(ui, cover_rect, tex, &title, false, true);
        outline(ui, cover_rect, card_frame_stroke(selected, resp.hovered()));
        let p = ui.painter();
        let pill = egui::Rect::from_min_size(cover_rect.left_top() + vec2(6.0, 6.0), vec2(52.0, 18.0));
        p.rect_filled(pill, egui::CornerRadius::same(9), Color32::from_black_alpha(170));
        p.circle_filled(pill.left_center() + vec2(9.0, 0.0), 4.0, priority_color(prio));
        p.text(pill.left_center() + vec2(18.0, 0.0), Align2::LEFT_CENTER, priority_label(prio), FontId::proportional(11.0), Color32::from_gray(225));

        let mut job = egui::text::LayoutJob::simple(title, FontId::proportional(13.5), Color32::from_gray(225), card_w);
        job.wrap.max_rows = 1;
        job.wrap.break_anywhere = true;
        let galley = ui.painter().layout_job(job);
        ui.painter().galley(rect.left_top() + vec2(2.0, cover_h + 4.0), galley, Color32::WHITE);
        let sub = [year.map(|y| y.to_string()).unwrap_or_default(), price].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("  -  ");
        ui.painter().text(rect.left_top() + vec2(2.0, cover_h + 24.0), Align2::LEFT_TOP, sub, FontId::proportional(12.0), Color32::from_gray(140));
        if resp.clicked() {
            self.wish.selected = Some(id.to_string());
            self.wish.confirm_remove = false;
        }
    }

    fn wish_detail(&mut self, ui: &mut Ui, id: &str) {
        let Some(orig) = self.st.wishlist.get(id).cloned() else { return };
        let mut w = orig.clone();
        let ctx = ui.ctx().clone();
        let target = Target::Wish(id.to_string());

        ui.horizontal_top(|ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(112.0, 168.0), Sense::hover());
            let tex = self.cover_tex(&ctx, &cover_key_wish(id));
            paint_cover(ui, rect, tex, &w.title, false, false);
            ui.vertical(|ui| {
                ui.add(egui::TextEdit::singleline(&mut w.title).font(egui::TextStyle::Heading).desired_width(ui.available_width()));
                if !w.price.is_empty() {
                    ui.label(RichText::new(&w.price).size(20.0).strong());
                }
                if let Some(y) = w.year {
                    ui.weak(format!("{y}{}", if w.developer.is_empty() { String::new() } else { format!("  -  {}", w.developer) }));
                }
                if w.store_url.starts_with("http") && ui.link("Open store page").clicked() {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(&w.store_url));
                }
            });
        });
        egui::CollapsingHeader::new("Cover art").id_salt("wish_cover_tools").show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui.button("Find art & details...").clicked() {
                    self.open_picker(target.clone(), w.title.clone());
                }
                if ui.button("Image file...").clicked() {
                    self.pick(PickPurpose::Cover(target.clone()));
                }
                if ui.button("Remove cover").clicked() {
                    self.remove_cover(&target);
                }
            });
            ui.horizontal(|ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut self.wish.cover_input).hint_text("or paste an image URL").desired_width(190.0));
                let go = ui.button("Use URL").clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                if go && self.wish.cover_input.trim().starts_with("http") {
                    self.set_cover_from_url(&target, self.wish.cover_input.trim().to_string());
                    self.wish.cover_input.clear();
                }
            });
            ui.weak("You can also drag an image file onto the window.");
        });
        ui.separator();

        ui.horizontal(|ui| {
            ui.label("Priority");
            for p in [3u8, 2, 1] {
                ui.selectable_value(&mut w.priority, p, RichText::new(priority_label(p)).color(priority_color(p)));
            }
        });
        egui::Grid::new("wish_fields").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
            ui.label("Year");
            let mut y = w.year.unwrap_or(0);
            ui.add(egui::DragValue::new(&mut y).range(0..=2100).speed(0.2));
            w.year = if y == 0 { None } else { Some(y) };
            ui.end_row();
            ui.label("Developer");
            ui.add(egui::TextEdit::singleline(&mut w.developer).desired_width(f32::INFINITY));
            ui.end_row();
            ui.label("Price");
            ui.add(egui::TextEdit::singleline(&mut w.price).hint_text("e.g. 9.99 USD").desired_width(f32::INFINITY));
            ui.end_row();
            ui.label("Link");
            ui.add(egui::TextEdit::singleline(&mut w.store_url).hint_text("store page").desired_width(f32::INFINITY));
            ui.end_row();
        });
        if self.wish.genres_buf.0 != id {
            self.wish.genres_buf = (id.to_string(), w.genres.join(", "));
        }
        ui.horizontal(|ui| {
            ui.label("Genres");
            let r = ui.add(egui::TextEdit::singleline(&mut self.wish.genres_buf.1).hint_text("comma separated").desired_width(f32::INFINITY));
            if r.changed() {
                w.genres = self.wish.genres_buf.1.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
            }
        });
        ui.label("About");
        ui.add(egui::TextEdit::multiline(&mut w.description).desired_rows(4).desired_width(f32::INFINITY));
        ui.label("Notes");
        ui.add(egui::TextEdit::multiline(&mut w.notes).desired_rows(3).desired_width(f32::INFINITY).hint_text("Where to buy, which edition, who recommended it..."));

        ui.separator();
        ui.horizontal(|ui| {
            if ui.button(RichText::new("Got it - move to library").color(GREEN)).clicked() {
                self.wish_to_library(id);
                return;
            }
            if self.wish.confirm_remove {
                if ui.button(RichText::new("Really remove").color(RED)).clicked() {
                    self.remove_wish(id);
                    return;
                }
                if ui.button("Cancel").clicked() {
                    self.wish.confirm_remove = false;
                }
            } else if ui.button("Remove").clicked() {
                self.wish.confirm_remove = true;
            }
        });

        if w != orig {
            w.updated_at = now();
            if let Some(slot) = self.st.wishlist.get_mut(id) {
                if !slot.deleted {
                    *slot = w;
                }
            }
            self.shared_changed();
        }
    }
}
