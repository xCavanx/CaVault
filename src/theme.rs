use eframe::egui::{self, Color32, CornerRadius, FontId, TextStyle};

pub const ACCENT: Color32 = Color32::from_rgb(92, 156, 255);
pub const GOLD: Color32 = Color32::from_rgb(244, 190, 60);
pub const GREEN: Color32 = Color32::from_rgb(90, 200, 120);
pub const RED: Color32 = Color32::from_rgb(235, 100, 100);
pub const CARD_BG: Color32 = Color32::from_rgb(30, 33, 40);

pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.style_mut_of(egui::Theme::Dark, |style| {
        let v = &mut style.visuals;
        v.panel_fill = Color32::from_rgb(20, 22, 27);
        v.window_fill = Color32::from_rgb(26, 29, 35);
        v.extreme_bg_color = Color32::from_rgb(14, 16, 20);
        v.selection.bg_fill = Color32::from_rgb(52, 98, 170);
        v.hyperlink_color = ACCENT;
        let r = CornerRadius::same(6);
        v.widgets.noninteractive.corner_radius = r;
        v.widgets.inactive.corner_radius = r;
        v.widgets.hovered.corner_radius = r;
        v.widgets.active.corner_radius = r;
        v.window_corner_radius = CornerRadius::same(10);
        style.spacing.scroll.floating = false;
        style.spacing.item_spacing = egui::vec2(8.0, 7.0);
        style.spacing.button_padding = egui::vec2(10.0, 5.0);
        style.text_styles.insert(TextStyle::Body, FontId::proportional(15.0));
        style.text_styles.insert(TextStyle::Button, FontId::proportional(15.0));
        style.text_styles.insert(TextStyle::Heading, FontId::proportional(22.0));
        style.text_styles.insert(TextStyle::Small, FontId::proportional(12.5));
    });
}

/// A stable, pleasant colour per title for covers that have no artwork yet.
pub fn placeholder_color(name: &str) -> Color32 {
    let mut h: u32 = 2166136261;
    for b in name.bytes() {
        h = (h ^ b as u32).wrapping_mul(16777619);
    }
    let hue = (h % 360) as f32;
    hsv(hue, 0.45, 0.42)
}

fn hsv(h: f32, s: f32, v: f32) -> Color32 {
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    Color32::from_rgb(((r + m) * 255.0) as u8, ((g + m) * 255.0) as u8, ((b + m) * 255.0) as u8)
}
