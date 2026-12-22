//! Widgets shared by several tabs: cover painting, top bar, toasts and the metadata picker.

use crate::app::*;
use crate::events::*;
use crate::model::*;
use crate::theme::*;
use eframe::egui::{self, Align, Align2, Color32, CornerRadius, FontId, Layout, Rect, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

/// Draw a cover into `rect`, letterboxed so wide images are not cropped. Falls back to a coloured tile.
pub fn paint_cover(ui: &Ui, rect: Rect, tex: Option<(egui::TextureId, egui::Vec2)>, title: &str, dim: bool, crop: bool) {
    let p = ui.painter();
    let radius = CornerRadius::same(6);
    match tex {
        Some((id, size)) => {
            p.rect_filled(rect, radius, Color32::from_rgb(12, 13, 16));
            let tint = if dim { Color32::from_gray(120) } else { Color32::WHITE };
            if crop {
                // fill the card, trimming the long sides evenly (wide store banners become a centred cut-out)
                let (target, image) = (rect.width() / rect.height(), size.x / size.y);
                let uv = if image > target {
                    let f = target / image;
                    Rect::from_min_max(pos2((1.0 - f) / 2.0, 0.0), pos2((1.0 + f) / 2.0, 1.0))
                } else {
                    let f = image / target;
                    Rect::from_min_max(pos2(0.0, (1.0 - f) / 2.0), pos2(1.0, (1.0 + f) / 2.0))
                };
                p.image(id, rect, uv, tint);
            } else {
                let scale = (rect.width() / size.x).min(rect.height() / size.y);
                let img = Rect::from_center_size(rect.center(), size * scale);
                p.image(id, img, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), tint);
            }
        }
        None => {
            let c = placeholder_color(title);
            p.rect_filled(rect, radius, if dim { c.gamma_multiply(0.6) } else { c });
            let initials: String = title.split_whitespace().filter_map(|w| w.chars().next()).take(3).collect::<String>().to_uppercase();
            p.text(rect.center() - vec2(0.0, rect.height() * 0.08), Align2::CENTER_CENTER, initials, FontId::proportional((rect.width() * 0.3).clamp(14.0, 56.0)), Color32::from_white_alpha(200));
            // title, wrapped, near the bottom
            let galley = p.layout(title.to_string(), FontId::proportional(13.0), Color32::from_white_alpha(170), rect.width() - 16.0);
            let pos = pos2(rect.center().x - galley.size().x / 2.0, rect.bottom() - galley.size().y - 10.0);
            p.galley(pos, galley, Color32::WHITE);
        }
    }
}

/// Stars are drawn as shapes: the bundled fonts have no star glyph.
pub fn paint_star(p: &egui::Painter, center: egui::Pos2, r: f32, color: Color32, filled: bool) {
    let pts: Vec<egui::Pos2> = (0..10)
        .map(|i| {
            let ang = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.0;
            let rad = if i % 2 == 0 { r } else { r * 0.45 };
            center + vec2(ang.cos(), ang.sin()) * rad
        })
        .collect();
    if filled {
        // a star is concave, so fill it as a fan of triangles around the centre
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(center, color);
        for pt in &pts {
            mesh.colored_vertex(*pt, color);
        }
        for i in 0..10u32 {
            mesh.add_triangle(0, 1 + i, 1 + (i + 1) % 10);
        }
        p.add(egui::Shape::mesh(mesh));
    } else {
        p.add(egui::Shape::closed_line(pts, Stroke::new(1.5, color)));
    }
}

pub fn card_frame_stroke(selected: bool, hovered: bool) -> Stroke {
    if selected {
        Stroke::new(2.0, ACCENT)
    } else if hovered {
        Stroke::new(1.0, Color32::from_gray(110))
    } else {
        Stroke::new(1.0, Color32::from_gray(45))
    }
}

pub fn outline(ui: &Ui, rect: Rect, stroke: Stroke) {
    ui.painter().rect_stroke(rect, CornerRadius::same(7), stroke, StrokeKind::Inside);
}

impl App {
    /// Cover card geometry follows the "card size" setting.
    pub fn card_w(&self) -> f32 {
        self.st.settings.card_width.clamp(90.0, 220.0)
    }
    pub fn cover_h(&self) -> f32 {
        (self.card_w() * 1.5).round()
    }
    pub fn card_h(&self) -> f32 {
        self.cover_h() + 46.0
    }

    pub fn top_bar(&mut self, ui: &mut Ui) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("CaVault").heading().color(ACCENT));
            let ver = ui.add(egui::Label::new(RichText::new(concat!("v", env!("CARGO_PKG_VERSION"))).small().weak()).sense(egui::Sense::click()));
            if ver.on_hover_text(concat!("CaVault ", env!("CARGO_PKG_VERSION"), " - click to check for updates")).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                self.tab = Tab::Settings;
            }
            ui.add_space(14.0);
            let live = self.st.games.values().filter(|g| !g.meta.deleted).count();
            let wishes = self.st.wishlist.values().filter(|w| !w.deleted).count();
            let tabs = [
                (Tab::Library, format!("Library ({live})")),
                (Tab::Wishlist, format!("Wishlist ({wishes})")),
                (Tab::History, "History".to_string()),
                (Tab::Scan, "Scan".to_string()),
                (Tab::Settings, "Settings".to_string()),
            ];
            for (t, label) in tabs {
                if ui.selectable_label(self.tab == t, RichText::new(label).size(16.0)).clicked() {
                    self.tab = t;
                }
            }
            let ctx = ui.ctx().clone();
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let configured = self.st.settings.github.configured();
                if ui.add_enabled(!self.sync.running, egui::Button::new("Sync now")).clicked() {
                    if configured {
                        self.start_sync();
                    } else {
                        self.tab = Tab::Settings;
                        self.toast_err("Set up GitHub sync first.");
                    }
                }
                if self.scan.running {
                    if ui.button("Stop").clicked() {
                        self.scan.progress.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                    ui.spinner();
                    ui.weak(format!("Scanning... {} folders", self.scan.progress.dirs.load(std::sync::atomic::Ordering::Relaxed)));
                } else if ui.button("Scan").on_hover_text("Look for new games in your scan folders (Scan tab: choose the folders)").clicked() {
                    if self.st.settings.scan_roots.iter().all(|r| r.trim().is_empty()) {
                        self.tab = Tab::Scan;
                        self.toast_err("Add a folder to scan first.");
                    } else {
                        self.start_scan();
                    }
                }
                if self.update.ready {
                    if ui.button(RichText::new("Restart to finish update").color(GREEN)).clicked() {
                        self.restart(&ctx);
                    }
                } else if self.update.installing {
                    ui.spinner();
                    ui.weak("Updating...");
                } else if let Some(rel) = self.update.available.clone() {
                    let tip = if rel.notes.is_empty() { format!("Install CaVault {}", rel.tag) } else { rel.notes.clone() };
                    if ui.button(RichText::new(format!("Update to {}", rel.tag)).color(GREEN)).on_hover_text(tip).clicked() {
                        self.install_update();
                    }
                }
                if self.sync.running {
                    ui.spinner();
                    ui.weak("Syncing...");
                } else if let Some(e) = &self.sync.error {
                    ui.label(RichText::new("Sync failed").color(RED)).on_hover_text(e);
                } else if let Some(t) = self.st.last_sync {
                    ui.weak(format!("Synced {}", fmt_ago(t))).on_hover_text(&self.sync.last_summary);
                } else if !configured {
                    ui.weak("Sync not set up");
                }
            });
        });
        ui.add_space(4.0);
    }

    pub fn toasts_ui(&mut self, ctx: &egui::Context) {
        if self.toasts.is_empty() {
            return;
        }
        egui::Area::new(egui::Id::unique("cavault_toasts")).anchor(Align2::RIGHT_BOTTOM, vec2(-14.0, -14.0)).order(egui::Order::Foreground).show(ctx, |ui| {
            ui.set_max_width(380.0);
            for t in self.toasts.iter().rev().take(4) {
                let (fill, accent) = if t.error { (Color32::from_rgb(58, 28, 30), RED) } else { (Color32::from_rgb(28, 40, 34), GREEN) };
                egui::Frame::new().fill(fill).stroke(Stroke::new(1.0, accent)).corner_radius(CornerRadius::same(8)).inner_margin(10.0).show(ui, |ui| {
                    ui.label(&t.msg);
                });
            }
        });
    }

    pub fn quit_window(&mut self, ctx: &egui::Context) {
        if !self.confirm_quit {
            return;
        }
        egui::Window::new("Games are still running").collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0)).show(ctx, |ui| {
            let names: Vec<String> = self.running.keys().filter_map(|id| self.st.games.get(id).map(|g| g.meta.name.clone())).collect();
            ui.label(format!("{} is still running. If you close CaVault now, its playtime will stop being recorded (everything so far is saved).", names.join(", ")));
            ui.horizontal(|ui| {
                if ui.button("Keep CaVault open").clicked() {
                    self.confirm_quit = false;
                }
                if ui.button("Quit anyway").clicked() {
                    self.force_quit = true;
                    self.confirm_quit = false;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
        });
    }

    /// Drag an image file onto the window to use it as the cover of whatever is selected.
    pub fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let files = ctx.input(|i| i.raw.dropped_files.clone());
        for f in files {
            let path = f.path().to_path_buf();
            let target = match self.tab {
                Tab::Library => self.lib.selected.clone().map(Target::Game),
                Tab::Wishlist => self.wish.selected.clone().map(Target::Wish),
                _ => None,
            };
            match target {
                Some(t) => self.set_cover_from_file(&t, &path),
                None => self.toast_err("Select a game or wishlist entry first, then drop the image onto the window."),
            }
        }
    }

    pub fn picker_window(&mut self, ctx: &egui::Context) {
        let Some(mut picker) = self.picker.take() else { return };
        let mut open = !ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let mut chosen = None;
        let mut search = false;
        let title = match &picker.target {
            Target::NewWish(_) => "Add to wishlist",
            _ => "Find cover art & details",
        };
        egui::Window::new(title).open(&mut open).collapsible(false).default_width(600.0).anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0)).show(ctx, |ui| {
            ui.horizontal(|ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut picker.query).hint_text("Game title").desired_width(380.0));
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    search = true;
                }
                if ui.add_enabled(!picker.searching && !picker.applying, egui::Button::new("Search")).clicked() {
                    search = true;
                }
                if picker.searching || picker.applying {
                    ui.spinner();
                }
            });
            if self.st.settings.rawg_key.trim().is_empty() {
                ui.weak("Searching Steam. Old or retro games are often missing there - add a free RAWG API key in Settings to search a much larger database.");
            }
            if let Some(e) = &picker.error {
                ui.colored_label(RED, e);
            }
            if picker.searched && picker.results.is_empty() && picker.error.is_none() && !picker.searching {
                ui.label("No results. Try fewer words, or close this and set the cover by URL / image file instead.");
            }
            egui::ScrollArea::vertical().max_height(420.0).auto_shrink([false, true]).show(ui, |ui| {
                for (i, r) in picker.results.iter().enumerate() {
                    egui::Frame::new().fill(CARD_BG).corner_radius(CornerRadius::same(8)).inner_margin(8.0).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let (rect, _) = ui.allocate_exact_size(vec2(110.0, 62.0), Sense::hover());
                            let tex = self.thumb_tex(&r.thumb);
                            paint_cover(ui, rect, tex, &r.title, false, true);
                            ui.vertical(|ui| {
                                ui.label(RichText::new(&r.title).strong());
                                let mut sub = vec![r.source.to_string()];
                                if let Some(y) = r.year {
                                    sub.push(y.to_string());
                                }
                                if !r.genres.is_empty() {
                                    sub.push(r.genres.join(", "));
                                }
                                if !r.price.is_empty() {
                                    sub.push(r.price.clone());
                                }
                                ui.weak(sub.join("  -  "));
                                if ui.add_enabled(!picker.applying, egui::Button::new("Use this")).clicked() {
                                    chosen = Some(i);
                                }
                            });
                        });
                    });
                }
            });
        });
        if let Some(i) = chosen {
            let r = picker.results[i].clone();
            self.picker = Some(picker);
            self.apply_result(r);
        } else if open {
            self.picker = Some(picker);
            if search {
                self.run_search();
            }
        }
    }
}
