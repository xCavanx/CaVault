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

/// Helpers for tests that need a real, separately named program running for a while.
///
/// The test program itself is copied to the wanted name and started with `sleeper_args()`: it then does
/// nothing but wait. (Copying the system's `sleep` does not work everywhere - on some systems it is one
/// shared program that only behaves like `sleep` under its own name.)
#[cfg(test)]
mod testutil {
    use std::path::Path;
    use std::process::Command;

    pub const SLEEP_ENV: &str = "CAVAULT_TEST_SLEEP_SECS";
    pub const SLEEPER_TEST: &str = "testutil::sleeper_helper";

    /// Make `dest` a copy of the running test program.
    pub fn install_sleeper(dest: &Path) {
        std::fs::copy(std::env::current_exe().unwrap(), dest).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(dest, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    /// `dest` waiting for `secs` seconds.
    pub fn sleeper_command(dest: &Path, secs: u64) -> Command {
        let mut c = Command::new(dest);
        c.args(["--exact", SLEEPER_TEST, "--nocapture", "--test-threads=1"]).env(SLEEP_ENV, secs.to_string());
        c.stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        c
    }

    /// Only does something when started by `sleeper_command`; in a normal test run it returns at once.
    #[test]
    fn sleeper_helper() {
        if let Some(secs) = std::env::var(SLEEP_ENV).ok().and_then(|s| s.parse::<u64>().ok()) {
            std::thread::sleep(std::time::Duration::from_secs(secs));
        }
    }
}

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
