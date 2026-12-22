//! History tab: how much you played, when, and what.
//!
//! One series (total time) so one hue and no legend; thin bars with rounded tops on a recessive grid; a hover
//! tooltip with the exact value and the top games of that bucket. The "most played" list and the recent-sessions
//! feed below are the same data as text.

use crate::app::*;
use crate::model::*;
use crate::theme::*;
use chrono::{Datelike, Duration as Days, Local, NaiveDate};
use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, RichText, Sense, Stroke, Ui, pos2, vec2};
use std::collections::BTreeMap;

struct Bucket {
    /// Axis label ("27 Nov").
    short: String,
    /// Tooltip title.
    long: String,
    secs: u64,
    per_game: BTreeMap<String, u64>,
}

fn parse_day(k: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(k, "%Y-%m-%d").ok()
}

/// Next "nice" axis maximum (in hours) above `h`. All values divide into four equal ticks of 15 min or whole hours.
pub fn nice_max_hours(h: f64) -> f64 {
    const STEPS: [f64; 20] = [1.0, 2.0, 4.0, 8.0, 12.0, 16.0, 20.0, 24.0, 32.0, 40.0, 48.0, 60.0, 80.0, 100.0, 120.0, 160.0, 200.0, 240.0, 320.0, 400.0];
    STEPS.iter().copied().find(|s| *s >= h).unwrap_or_else(|| (h / 40.0).ceil() * 40.0)
}

fn axis_hours(h: f64) -> String {
    if h < 1.0 { format!("{}m", (h * 60.0).round() as u32) } else { format!("{}h", h.round() as u32) }
}

impl App {
    fn daily_sources(&self) -> Vec<&Daily> {
        std::iter::once(&self.st.daily).chain(self.st.devices.values().map(|d| &d.daily)).collect()
    }

    /// Sum all play for days in [from, to] into one bucket.
    fn bucket(&self, from: NaiveDate, to: NaiveDate, short: String, long: String) -> Bucket {
        let mut per_game: BTreeMap<String, u64> = BTreeMap::new();
        for src in self.daily_sources() {
            for (day, games) in src.range(from.format("%Y-%m-%d").to_string()..=to.format("%Y-%m-%d").to_string()) {
                if parse_day(day).is_some() {
                    for (id, secs) in games {
                        *per_game.entry(id.clone()).or_default() += secs;
                    }
                }
            }
        }
        Bucket { short, long, secs: per_game.values().sum(), per_game }
    }

    fn history_buckets(&self) -> Vec<Bucket> {
        let today = Local::now().date_naive();
        match self.history_range {
            HistoryRange::Days30 => (0..30)
                .rev()
                .map(|i| {
                    let d = today - Days::days(i);
                    self.bucket(d, d, d.format("%-d %b").to_string(), d.format("%A %-d %B").to_string())
                })
                .collect(),
            HistoryRange::Weeks12 => {
                let monday = today - Days::days(today.weekday().num_days_from_monday() as i64);
                (0..12)
                    .rev()
                    .map(|w| {
                        let s = monday - Days::weeks(w);
                        self.bucket(s, s + Days::days(6), s.format("%-d %b").to_string(), format!("Week of {}", s.format("%-d %B")))
                    })
                    .collect()
            }
            HistoryRange::Months12 => (0..12)
                .rev()
                .map(|m| {
                    let total = today.year() * 12 + today.month0() as i32 - m;
                    let (y, mo) = (total.div_euclid(12), total.rem_euclid(12) as u32 + 1);
                    let first = NaiveDate::from_ymd_opt(y, mo, 1).unwrap();
                    let next = if mo == 12 { NaiveDate::from_ymd_opt(y + 1, 1, 1) } else { NaiveDate::from_ymd_opt(y, mo + 1, 1) }.unwrap();
                    self.bucket(first, next - Days::days(1), first.format("%b").to_string(), first.format("%B %Y").to_string())
                })
                .collect(),
        }
    }

    pub fn history_ui(&mut self, ui: &mut Ui) {
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                let buckets = self.history_buckets();
                let total: u64 = buckets.iter().map(|b| b.secs).sum();
                ui.horizontal(|ui| {
                    ui.heading("History");
                    ui.add_space(12.0);
                    ui.selectable_value(&mut self.history_range, HistoryRange::Days30, "Last 30 days");
                    ui.selectable_value(&mut self.history_range, HistoryRange::Weeks12, "Last 12 weeks");
                    ui.selectable_value(&mut self.history_range, HistoryRange::Months12, "Last 12 months");
                });

                let mut per_game: BTreeMap<&str, u64> = BTreeMap::new();
                for b in &buckets {
                    for (id, s) in &b.per_game {
                        *per_game.entry(id.as_str()).or_default() += s;
                    }
                }
                let mut ranked: Vec<(&str, u64)> = per_game.into_iter().collect();
                ranked.sort_by(|a, b| b.1.cmp(&a.1));
                let names: BTreeMap<String, String> = self.st.games.iter().map(|(k, g)| (k.clone(), g.meta.name.clone())).collect();
                let name_of = |id: &str| names.get(id).cloned().unwrap_or_else(|| id.to_string());

                if total == 0 && self.st.sessions.is_empty() {
                    ui.add_space(30.0);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new("No play history yet").size(22.0));
                        ui.label("Play a game from CaVault - or start one the way you always do while CaVault is open - and it shows up here.");
                        ui.weak("History is recorded from now on; playtime from before it was added only appears in the totals.");
                    });
                    return;
                }

                // ---- headline numbers
                let days_active = {
                    let mut set = std::collections::BTreeSet::new();
                    let span = match self.history_range {
                        HistoryRange::Days30 => 30,
                        HistoryRange::Weeks12 => 84,
                        HistoryRange::Months12 => 366,
                    };
                    let cutoff = day_key(now() - span * 86_400);
                    for src in self.daily_sources() {
                        for (d, games) in src.range(cutoff.clone()..) {
                            if games.values().any(|s| *s > 0) {
                                set.insert(d.clone());
                            }
                        }
                    }
                    set.len() as u64
                };
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    stat_tile(ui, &fmt_duration(total), "played in this period");
                    stat_tile(ui, &days_active.to_string(), "days with play");
                    stat_tile(ui, &if days_active > 0 { fmt_duration(total / days_active) } else { "-".into() }, "average on those days");
                    stat_tile(ui, &ranked.first().map(|(id, _)| name_of(id)).unwrap_or_else(|| "-".into()), "most played");
                });

                // ---- chart
                ui.add_space(8.0);
                let title = match self.history_range {
                    HistoryRange::Days30 => "Time played per day",
                    HistoryRange::Weeks12 => "Time played per week",
                    HistoryRange::Months12 => "Time played per month",
                };
                ui.label(RichText::new(title).strong());
                self.history_chart(ui, &buckets, &name_of);

                // ---- two text views of the same data
                ui.add_space(10.0);
                ui.columns(2, |cols| {
                    cols[0].label(RichText::new("Most played in this period").strong());
                    let top = ranked.first().map(|(_, s)| *s).unwrap_or(1).max(1);
                    for (id, secs) in ranked.iter().take(10) {
                        let id = id.to_string();
                        cols[0].horizontal(|ui| {
                            if ui.link(name_of(&id)).clicked() && self.game_alive(&id) {
                                self.lib.selected = Some(id.clone());
                                self.lib.query.clear();
                                self.tab = Tab::Library;
                            }
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.weak(fmt_duration(*secs)));
                        });
                        let (r, _) = cols[0].allocate_exact_size(vec2(cols[0].available_width(), 4.0), Sense::hover());
                        cols[0].painter().rect_filled(r, CornerRadius::same(2), Color32::from_gray(38));
                        let mut fill = r;
                        fill.set_width(r.width() * (*secs as f32 / top as f32));
                        cols[0].painter().rect_filled(fill, CornerRadius::same(2), ACCENT);
                    }
                    cols[1].label(RichText::new("Recently played").strong());
                    for line in self.recent_feed() {
                        cols[1].horizontal_wrapped(|ui| {
                            ui.weak(line.when);
                            ui.label(line.what);
                            ui.weak(line.detail);
                        });
                    }
                });
                ui.add_space(8.0);
                ui.weak("Days are in this computer's local time. Other devices contribute their own days once they have synced.");
            });
        });
    }

    fn history_chart(&self, ui: &mut Ui, buckets: &[Bucket], name_of: &dyn Fn(&str) -> String) {
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 220.0), Sense::hover());
        let plot = egui::Rect::from_min_max(rect.min + vec2(40.0, 8.0), rect.max - vec2(6.0, 22.0));
        let max_secs = buckets.iter().map(|b| b.secs).max().unwrap_or(0) as f64;
        let axis_max = nice_max_hours(max_secs / 3600.0);
        let p = ui.painter();
        // recessive grid + axis labels
        for i in 0..=4 {
            let frac = i as f32 / 4.0;
            let y = plot.bottom() - plot.height() * frac;
            p.line_segment([pos2(plot.left(), y), pos2(plot.right(), y)], Stroke::new(1.0, Color32::from_gray(if i == 0 { 70 } else { 36 })));
            p.text(pos2(plot.left() - 6.0, y), Align2::RIGHT_CENTER, axis_hours(axis_max * frac as f64), FontId::proportional(11.0), Color32::from_gray(130));
        }
        let n = buckets.len().max(1);
        let slot = plot.width() / n as f32;
        let bar_w = (slot * 0.6).clamp(3.0, 26.0);
        let hover_idx = resp.hover_pos().filter(|pos| plot.expand2(vec2(0.0, 8.0)).contains(*pos)).map(|pos| (((pos.x - plot.left()) / slot).floor() as usize).min(n - 1));
        let label_every = if n > 20 { 5 } else if n > 12 { 2 } else { 1 };
        for (i, b) in buckets.iter().enumerate() {
            let cx = plot.left() + slot * (i as f32 + 0.5);
            if Some(i) == hover_idx {
                p.rect_filled(egui::Rect::from_min_max(pos2(cx - slot / 2.0, plot.top()), pos2(cx + slot / 2.0, plot.bottom())), CornerRadius::ZERO, Color32::from_white_alpha(10));
            }
            if b.secs > 0 {
                let h = ((b.secs as f64 / 3600.0 / axis_max) as f32 * plot.height()).max(3.0);
                let bar = egui::Rect::from_min_max(pos2(cx - bar_w / 2.0, plot.bottom() - h), pos2(cx + bar_w / 2.0, plot.bottom()));
                let color = if Some(i) == hover_idx { Color32::from_rgb(130, 186, 255) } else { ACCENT };
                p.rect_filled(bar, CornerRadius { nw: 4, ne: 4, sw: 0, se: 0 }, color);
            }
            if label_every == 1 || (n - 1 - i) % label_every == 0 {
                p.text(pos2(cx, plot.bottom() + 5.0), Align2::CENTER_TOP, &b.short, FontId::proportional(11.0), Color32::from_gray(130));
            }
        }
        if let Some(i) = hover_idx {
            let b = &buckets[i];
            resp.on_hover_ui_at_pointer(|ui| {
                ui.label(RichText::new(&b.long).strong());
                if b.secs == 0 {
                    ui.weak("Nothing played");
                } else {
                    ui.label(fmt_duration(b.secs));
                    let mut games: Vec<(&String, &u64)> = b.per_game.iter().collect();
                    games.sort_by(|a, c| c.1.cmp(a.1));
                    for (id, s) in games.into_iter().take(4) {
                        ui.weak(format!("{}  -  {}", name_of(id), fmt_duration(*s)));
                    }
                }
            });
        }
    }

    fn recent_feed(&self) -> Vec<FeedLine> {
        let name = |id: &str| self.st.games.get(id).map(|g| g.meta.name.clone()).unwrap_or_else(|| id.to_string());
        let mut items: Vec<(i64, FeedLine)> = vec![];
        for s in self.st.sessions.iter().rev().take(40) {
            let when = chrono::DateTime::from_timestamp(s.start, 0).map(|t| t.with_timezone(&Local).format("%a %-d %b %H:%M").to_string()).unwrap_or_default();
            let detail = format!("{}{}", fmt_duration(s.secs.max(1)), if s.outside { "  (started outside CaVault)" } else { "" });
            items.push((s.start, FeedLine { when, what: name(&s.id), detail }));
        }
        let cutoff = day_key(now() - 14 * 86_400);
        for d in self.st.devices.values() {
            for (day, games) in d.daily.range(cutoff.clone()..) {
                let Some(date) = parse_day(day) else { continue };
                let ts = date.and_hms_opt(12, 0, 0).and_then(|t| t.and_local_timezone(Local).single()).map(|t| t.timestamp()).unwrap_or(0);
                for (id, secs) in games.iter().filter(|(_, s)| **s > 0) {
                    items.push((ts, FeedLine { when: date.format("%a %-d %b").to_string(), what: name(id), detail: format!("{}  on {}", fmt_duration(*secs), d.device) }));
                }
            }
        }
        items.sort_by(|a, b| b.0.cmp(&a.0));
        items.into_iter().take(25).map(|(_, l)| l).collect()
    }
}

struct FeedLine {
    when: String,
    what: String,
    detail: String,
}

fn stat_tile(ui: &mut Ui, big: &str, label: &str) {
    egui::Frame::new().fill(CARD_BG).corner_radius(CornerRadius::same(8)).inner_margin(egui::Margin::symmetric(14, 10)).show(ui, |ui| {
        ui.set_min_width(130.0);
        ui.label(RichText::new(big).size(22.0).strong());
        ui.weak(label);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn axis_maxima_are_round_numbers() {
        assert_eq!(nice_max_hours(0.0), 1.0);
        assert_eq!(nice_max_hours(0.4), 1.0);
        assert_eq!(nice_max_hours(2.2), 4.0);
        assert_eq!(nice_max_hours(45.0), 48.0);
        assert_eq!(nice_max_hours(90.0), 100.0);
        assert_eq!(nice_max_hours(401.0), 440.0);
        assert_eq!(axis_hours(0.25), "15m");
        assert_eq!(axis_hours(1.0 / 2.0), "30m");
        assert_eq!(axis_hours(12.0), "12h");
    }
}
