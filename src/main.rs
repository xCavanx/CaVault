// No console window on Windows release builds.
#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

mod app;
mod autostart;
mod backup;
mod covers;
mod events;
mod installer;
mod instance;
mod launcher;
mod meta;
mod model;
mod net;
mod runners;
mod scanner;
mod steam;
mod store;
mod sync;
mod theme;
mod ui_common;
mod ui_history;
mod ui_install;
mod ui_library;
mod ui_scan;
mod ui_settings;
mod ui_wishlist;
mod updater;
mod watcher;

use eframe::egui;

impl eframe::App for app::App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.tick(&ctx);
        egui::Panel::top("top_bar").show(ui, |ui| self.top_bar(ui));
        match self.tab {
            app::Tab::Library => self.library_ui(ui),
            app::Tab::Wishlist => self.wishlist_ui(ui),
            app::Tab::History => self.history_ui(ui),
            app::Tab::Scan => self.scan_ui(ui),
            app::Tab::Settings => self.settings_ui(ui),
        }
        self.picker_window(&ctx);
        self.install_window(&ctx);
        self.quit_window(&ctx);
        self.toasts_ui(&ctx);
        self.handle_dropped_files(&ctx);
        self.save_if_dirty();
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.dirty = true;
        self.save_if_dirty();
    }
}

fn main() -> eframe::Result {
    // One CaVault per data folder: a second copy would overwrite the first one's data.
    let _instance_guard = match instance::acquire(&store::data_dir()) {
        Ok(Some(guard)) => Some(guard),
        Ok(None) => {
            rfd::MessageDialog::new()
                .set_level(rfd::MessageLevel::Info)
                .set_title("CaVault")
                .set_description("CaVault is already running. Look for its window in your taskbar.")
                .show();
            return Ok(());
        }
        Err(_) => None, // cannot lock here (read-only folder?): start anyway
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(concat!("CaVault ", env!("CARGO_PKG_VERSION")))
            .with_app_id("cavault")
            .with_inner_size([1180.0, 760.0])
            .with_min_inner_size([760.0, 480.0]),
        ..Default::default()
    };
    eframe::run_native("CaVault", options, Box::new(|cc| Ok(Box::new(app::App::new(cc)))))
}
