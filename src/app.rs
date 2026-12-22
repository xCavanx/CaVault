//! Application state, background-thread plumbing and all state-changing operations.
//! (Drawing lives in `ui_*.rs`.)

use crate::events::*;
use crate::meta::{self, SearchResult};
use crate::model::*;
use crate::scanner::{self, Candidate, Progress};
use crate::{covers, installer, launcher, store, sync, watcher};
use eframe::egui;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

#[derive(PartialEq, Clone, Copy)]
pub enum Tab {
    Library,
    Wishlist,
    History,
    Scan,
    Settings,
}

#[derive(PartialEq, Clone, Copy, Default)]
pub enum HistoryRange {
    #[default]
    Days30,
    Weeks12,
    Months12,
}

#[derive(PartialEq, Clone, Copy)]
pub enum Sort {
    Name,
    RecentlyPlayed,
    MostPlayed,
    RecentlyAdded,
}

impl Sort {
    pub const ALL: [Sort; 4] = [Sort::Name, Sort::RecentlyPlayed, Sort::MostPlayed, Sort::RecentlyAdded];
    pub fn label(self) -> &'static str {
        match self {
            Sort::Name => "Name",
            Sort::RecentlyPlayed => "Recently played",
            Sort::MostPlayed => "Most played",
            Sort::RecentlyAdded => "Recently added",
        }
    }
}

const SESSION_LOG_CAP: usize = 500;

pub struct RunInfo {
    pub started: Instant,
    /// Seconds of this session already added to the stored playtime (the watcher reports every 30 s).
    pub reported: u64,
    /// Unix time the session began (links it to its entry in the session log).
    pub start_ts: i64,
    /// Detected by the watcher rather than launched from CaVault.
    pub outside: bool,
}

pub struct Toast {
    pub msg: String,
    pub at: Instant,
    pub error: bool,
}

pub enum ThumbState {
    Loading,
    Ready(egui::TextureHandle),
    Failed,
}

pub struct Picker {
    pub target: Target,
    pub query: String,
    pub results: Vec<SearchResult>,
    pub searching: bool,
    pub applying: bool,
    pub error: Option<String>,
    pub ticket: u64,
    pub searched: bool,
}

pub struct ScanRow {
    pub cand: Candidate,
    pub selected: bool,
    pub chosen: usize,
    pub name: String,
}

#[derive(Default)]
pub struct LibraryUi {
    pub query: String,
    pub only_installed: bool,
    pub only_favourites: bool,
    pub only_no_cover: bool,
    pub banner_dismissed: bool,
    pub dlc_input: String,
    pub tag: Option<String>,
    pub bulk_mode: bool,
    pub bulk: std::collections::BTreeSet<String>,
    pub bulk_tag: String,
    pub bulk_confirm_remove: bool,
    pub tags_buf: (String, String),
    pub status: Option<Status>,
    pub selected: Option<String>,
    pub cover_input: String,
    pub confirm_remove: bool,
    pub genres_buf: (String, String),
    pub add_open: bool,
    pub add_name: String,
    pub add_exe: String,
}

#[derive(Default)]
pub struct WishUi {
    pub query: String,
    pub selected: Option<String>,
    pub cover_input: String,
    pub confirm_remove: bool,
    pub genres_buf: (String, String),
}

pub struct ScanUi {
    pub skipped_removed: usize,
    pub last_added: Vec<String>,
    pub running: bool,
    pub progress: Arc<Progress>,
    pub rows: Vec<ScanRow>,
    pub scanned_once: bool,
    pub new_root: String,
}

#[derive(Default)]
pub struct UpdateUi {
    pub available: Option<crate::updater::Release>,
    pub checking: bool,
    pub installing: bool,
    /// The new version is in place; a restart starts it.
    pub ready: bool,
    pub message: Option<(String, bool)>,
}

#[derive(Default, PartialEq, Clone, Copy)]
pub enum InstallStep {
    #[default]
    Setup,
    Running,
    Pick,
}

/// State of the "Install a game" wizard.
#[derive(Default)]
pub struct InstallUi {
    pub open: bool,
    pub step: InstallStep,
    pub installer: String,
    pub name: String,
    pub install_dir: String,
    pub setup: WineSetup,
    pub name_touched: bool,
    pub dir_touched: bool,
    pub prefix_touched: bool,
    pub roots: Vec<PathBuf>,
    pub before: installer::ExeSnapshot,
    pub cancel: Arc<std::sync::atomic::AtomicBool>,
    pub started: Option<Instant>,
    pub candidates: Vec<PathBuf>,
    pub chosen: usize,
    pub manual_exe: String,
    pub message: Option<String>,
}

#[derive(Default)]
pub struct SyncUi {
    pub running: bool,
    pub again: bool,
    pub due: Option<Instant>,
    pub error: Option<String>,
    pub last_summary: String,
}

pub struct App {
    pub st: State,
    pub data_dir: PathBuf,
    pub covers_dir: PathBuf,
    pub tab: Tab,
    pub sort: Sort,
    pub list_mode: bool,
    pub tx: Sender<Event>,
    pub job_ctx: egui::Context,
    pub watch: watcher::Shared,
    pub last_watch_refresh: Instant,
    rx: Receiver<Event>,
    cover_tx: Sender<(String, Vec<String>)>,
    pub textures: HashMap<String, Option<egui::TextureHandle>>,
    pub thumbs: HashMap<String, ThumbState>,
    pub running: HashMap<String, RunInfo>,
    pub toasts: Vec<Toast>,
    pub dirty: bool,
    pub lib: LibraryUi,
    pub wish: WishUi,
    pub scan: ScanUi,
    pub picker: Option<Picker>,
    pub sync: SyncUi,
    pub update: UpdateUi,
    pub install: InstallUi,
    pub runners: Option<crate::runners::Runners>,
    pub exe_path: Option<PathBuf>,
    pub cover_inflight: HashSet<String>,
    /// Automatic art lookup: a lookup is running / needs another look / stopped because the network failed.
    pub art_force: std::collections::VecDeque<String>,
    /// Games whose DLC list is being looked up, and the last result message (game id, text, is_error).
    pub dlc_busy: HashSet<String>,
    pub dlc_note: Option<(String, String, bool)>,
    pub history_range: HistoryRange,
    pub art_busy: bool,
    pub art_check: bool,
    pub art_paused: bool,
    pub ticket: u64,
    pub confirm_quit: bool,
    pub force_quit: bool,
    /// Launched with --minimized (e.g. at login): minimise on the first frame.
    pub pending_minimize: bool,
    /// When Steam's playtime is read next, and the result of the last manual import (text, is_error).
    pub steam_next: Option<Instant>,
    pub steam_busy: bool,
    pub steam_note: Option<(String, bool)>,
}

pub fn spawn_job(tx: &Sender<Event>, ctx: &egui::Context, f: impl FnOnce() -> Event + Send + 'static) {
    let (tx, ctx) = (tx.clone(), ctx.clone());
    std::thread::spawn(move || {
        let _ = tx.send(f());
        ctx.request_repaint();
    });
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        crate::theme::apply(&cc.egui_ctx);
        let data_dir = store::data_dir();
        let covers_dir = store::covers_dir(&data_dir);
        crate::backup::auto_backup(&data_dir, 7);
        let (mut st, load_err) = store::load(&data_dir);
        st.settings.device_name = sanitize_device_name(&st.settings.device_name);
        crate::autostart::refresh(st.settings.autostart_minimized);
        // an older version could start games through another launcher; that was removed: tell the user once
        let retired: Vec<String> = st.games.values().filter(|g| !g.meta.deleted && !g.local.lutris.trim().is_empty()).map(|g| g.meta.name.clone()).collect();
        for g in st.games.values_mut() {
            g.local.lutris.clear();
        }
        if st.settings.scan_roots.is_empty() {
            st.settings.scan_roots = scanner::default_roots().iter().map(|p| p.to_string_lossy().to_string()).collect();
        }

        let (tx, rx) = channel();
        let (cover_tx, cover_rx) = channel::<(String, Vec<String>)>();
        {
            // one polite downloader for covers that arrive through sync
            let (dir, tx, ctx) = (covers_dir.clone(), tx.clone(), cc.egui_ctx.clone());
            std::thread::spawn(move || {
                for (key, candidates) in cover_rx {
                    let res = covers::download(&dir, &key, &candidates);
                    let _ = tx.send(Event::Cover { key, res });
                    ctx.request_repaint();
                }
            });
        }

        let mut app = App {
            st,
            data_dir,
            covers_dir,
            tab: Tab::Library,
            sort: Sort::Name,
            list_mode: false,
            tx,
            job_ctx: cc.egui_ctx.clone(),
            watch: Default::default(),
            last_watch_refresh: Instant::now(),
            rx,
            cover_tx,
            textures: HashMap::new(),
            thumbs: HashMap::new(),
            running: HashMap::new(),
            toasts: vec![],
            dirty: false,
            lib: LibraryUi::default(),
            wish: WishUi::default(),
            scan: ScanUi { skipped_removed: 0, last_added: vec![], running: false, progress: Arc::new(Progress::default()), rows: vec![], scanned_once: false, new_root: String::new() },
            picker: None,
            sync: SyncUi::default(),
            update: UpdateUi::default(),
            install: InstallUi::default(),
            runners: None,
            exe_path: std::env::current_exe().ok(),
            cover_inflight: HashSet::new(),
            art_force: Default::default(),
            dlc_busy: HashSet::new(),
            dlc_note: None,
            history_range: HistoryRange::default(),
            art_busy: false,
            art_check: true,
            art_paused: false,
            ticket: 0,
            confirm_quit: false,
            force_quit: false,
            pending_minimize: std::env::args().any(|a| a == crate::autostart::MINIMIZED_FLAG),
            steam_next: Some(Instant::now()),
            steam_busy: false,
            steam_note: None,
        };
        if let Some(e) = load_err {
            app.toast_err(e);
        }
        if !retired.is_empty() {
            app.dirty = true;
            app.toast_err(format!(
                "Starting games through Lutris is no longer supported. {} now start with the normal runner: {}. Give them their own Wine/Proton setup under On this device.",
                if retired.len() == 1 { "1 game" } else { "These games" },
                retired.join(", ")
            ));
        }
        if app.st.settings.check_updates && !app.st.settings.update_repo.trim().is_empty() {
            app.check_for_update(false);
        }
        app.st.backfill_removed();
        app.refresh_watch_entries();
        watcher::spawn(app.watch.clone(), app.tx.clone(), cc.egui_ctx.clone(), Duration::from_secs(5), 3);
        app.check_covers();
        if app.sync_enabled() {
            app.start_sync();
        }
        app
    }

    // ---------------------------------------------------------------- toasts

    pub fn toast(&mut self, msg: impl Into<String>) {
        self.toasts.push(Toast { msg: msg.into(), at: Instant::now(), error: false });
    }
    pub fn toast_err(&mut self, msg: impl Into<String>) {
        self.toasts.push(Toast { msg: msg.into(), at: Instant::now(), error: true });
    }

    // -------------------------------------------------------------- housekeeping

    /// Called every frame, before drawing.
    pub fn tick(&mut self, ctx: &egui::Context) {
        while let Ok(ev) = self.rx.try_recv() {
            self.handle_event(ev, ctx);
        }
        self.toasts.retain(|t| t.at.elapsed() < Duration::from_secs(if t.error { 14 } else { 5 }));

        if let Some(due) = self.sync.due {
            if Instant::now() >= due && !self.sync.running {
                self.sync.due = None;
                if self.sync_enabled() {
                    self.start_sync();
                }
            }
        }
        if self.steam_next.is_some_and(|t| Instant::now() >= t) {
            self.steam_next = Some(Instant::now() + Duration::from_secs(180));
            if self.st.settings.steam_playtime {
                self.read_steam(false);
            }
        }
        if std::mem::take(&mut self.pending_minimize) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
        self.maybe_start_auto_art();
        if self.last_watch_refresh.elapsed() > Duration::from_secs(3) {
            self.refresh_watch_entries();
        }
        // wake up for toasts, live playtime counters and the sync timer
        if !self.toasts.is_empty() || !self.running.is_empty() || self.sync.due.is_some() || self.scan.running || self.steam_busy {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
        if self.textures.len() > 160 {
            self.textures.clear(); // bound memory for huge libraries; they reload on demand
        }

        if ctx.input(|i| i.viewport().close_requested()) && !self.running.is_empty() && !self.force_quit {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.confirm_quit = true;
        }
    }

    pub fn save_if_dirty(&mut self) {
        if self.dirty {
            self.dirty = false;
            if let Err(e) = store::save(&self.data_dir, &self.st) {
                self.toast_err(format!("Could not save data: {e}"));
            }
        }
    }

    /// Something that is part of the synced data changed: schedule an upload shortly (debounced).
    pub fn shared_changed(&mut self) {
        self.dirty = true;
        if self.sync_enabled() && self.sync.due.is_none() {
            self.sync.due = Some(Instant::now() + Duration::from_secs(20));
        }
    }

    // ------------------------------------------------------------------ events

    fn handle_event(&mut self, ev: Event, ctx: &egui::Context) {
        match ev {
            Event::ExternalStarted { id } => self.external_started(&id),
            Event::SessionTick { id, secs } => {
                if let Some(r) = self.running.get_mut(&id) {
                    r.reported += secs;
                }
                self.add_playtime(&id, secs);
            }
            Event::SessionEnded { id, secs, note } => {
                self.add_playtime(&id, secs);
                let was_outside = self.running.remove(&id).is_some_and(|r| r.outside);
                self.watch.lock().unwrap().skip.remove(&id);
                let mut name = id.clone();
                let mut total = 0;
                if let Some(g) = self.st.games.get(&id) {
                    name = g.meta.name.clone();
                    total = g.play.seconds;
                }
                self.dirty = true;
                self.steam_next = Some(Instant::now() + Duration::from_secs(20)); // Steam updates its files around now
                self.sync.due = None;
                if self.sync_enabled() {
                    self.sync.due = Some(Instant::now() + Duration::from_secs(2));
                }
                match note {
                    Some(n) => self.toast_err(format!(
                        "{name} {n}. If it starts through a launcher, set \"Process to watch\" in the game's local settings so playtime is still counted."
                    )),
                    None => self.toast(format!(
                        "{name}: session ended{}. Total on this device {}",
                        if was_outside { " (started outside CaVault)" } else { "" },
                        fmt_duration(total)
                    )),
                }
            }
            Event::SteamRead(snap, manual) => {
                self.steam_busy = false;
                let msg = self.apply_steam(&snap);
                if manual {
                    self.steam_note = Some(msg);
                }
            }
            Event::ScanDone(cands) => {
                self.scan.running = false;
                self.scan.scanned_once = true;
                let found = cands.len();
                let cands: Vec<_> = cands.into_iter().filter(|c| !self.st.is_removed_title(&c.name)).collect();
                self.scan.skipped_removed = found - cands.len();
                self.scan.rows = cands
                    .into_iter()
                    .map(|c| ScanRow { name: c.name.clone(), cand: c, selected: true, chosen: 0 })
                    .collect();
                let n = self.scan.rows.len();
                let skipped = match self.scan.skipped_removed {
                    0 => String::new(),
                    1 => " (1 game you removed earlier was skipped)".to_string(),
                    k => format!(" ({k} games you removed earlier were skipped)"),
                };
                if n == 0 {
                    self.toast(format!("Scan finished - nothing new found{skipped}."));
                } else if self.st.settings.scan_auto_add {
                    self.add_selected_scan_rows();
                } else {
                    self.toast(format!("Scan finished - {n} possible games found{skipped}. Review them on the Scan tab."));
                    self.tab = Tab::Scan;
                }
            }
            Event::Sync(res) => {
                self.sync.running = false;
                match res {
                    Ok(r) => {
                        let wrote = r.files_written;
                        sync::apply(&mut self.st, r);
                        self.st.backfill_removed();
                        self.sync.error = None;
                        self.sync.last_summary = if wrote == 0 { "Up to date".into() } else { format!("Uploaded changes ({wrote} file{})", if wrote == 1 { "" } else { "s" }) };
                        self.dirty = true;
                        self.art_check = true;
                        self.check_covers();
                        // forget selections that no longer exist
                        if self.lib.selected.as_ref().is_some_and(|id| !self.game_alive(id)) {
                            self.lib.selected = None;
                        }
                        if self.wish.selected.as_ref().is_some_and(|id| !self.wish_alive(id)) {
                            self.wish.selected = None;
                        }
                    }
                    Err(e) => self.sync.error = Some(e),
                }
                if self.sync.again {
                    self.sync.again = false;
                    self.start_sync();
                }
            }
            Event::Search { ticket, res } => {
                if let Some(p) = self.picker.as_mut().filter(|p| p.ticket == ticket) {
                    p.searching = false;
                    p.searched = true;
                    match res {
                        Ok(r) => {
                            p.results = r;
                            p.error = None;
                        }
                        Err(e) => p.error = Some(e),
                    }
                }
            }
            Event::Thumb { url, bytes } => {
                let state = bytes
                    .and_then(|b| image::load_from_memory(&b).ok())
                    .map(|img| {
                        let img = img.thumbnail(220, 140).to_rgba8();
                        let ci = egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw());
                        ThumbState::Ready(ctx.load_texture(format!("thumb-{url}"), ci, egui::TextureOptions::LINEAR))
                    })
                    .unwrap_or(ThumbState::Failed);
                self.thumbs.insert(url, state);
            }
            Event::Applied { target, res } => self.finish_apply(target, res),
            Event::Cover { key, res } => {
                self.cover_inflight.remove(&key);
                self.textures.remove(&key);
                match res {
                    Ok(url) => {
                        let changed = if let Some(id) = key.strip_prefix("g-") {
                            self.st.games.get_mut(id).filter(|g| g.meta.cover_url != url).map(|g| {
                                g.meta.cover_url = url.clone();
                                g.meta.updated_at = now();
                            })
                        } else if let Some(id) = key.strip_prefix("w-") {
                            self.st.wishlist.get_mut(id).filter(|w| w.cover_url != url).map(|w| {
                                w.cover_url = url.clone();
                                w.updated_at = now();
                            })
                        } else {
                            None
                        };
                        if changed.is_some() {
                            self.shared_changed();
                        }
                    }
                    Err(e) => self.toast_err(format!("Cover download failed: {e}")),
                }
            }
            Event::Picked { purpose, path } => self.handle_picked(purpose, path),
            Event::AutoArt { id, res } => self.finish_auto_art(id, res),
            Event::InstallerExited(res) => {
                if self.install.step != InstallStep::Running {
                    return; // already checked by hand, or cancelled
                }
                match res {
                    Ok(()) => self.install_collect(),
                    Err(e) => {
                        self.install.step = InstallStep::Setup;
                        self.install.message = Some(if e == "cancelled" { "Installation cancelled.".to_string() } else { e });
                    }
                }
            }
            Event::DlcFetched { id, res } => {
                self.dlc_busy.remove(&id);
                match res {
                    Err(e) => self.dlc_note = Some((id, e, true)),
                    Ok((list, store_id)) => {
                        if let Some(g) = self.st.games.get_mut(&id).filter(|g| !g.meta.deleted) {
                            let total = list.len();
                            let added = merge_dlc(&mut g.meta.dlc, list);
                            if g.meta.store_id.is_empty() {
                                g.meta.store_id = store_id;
                            }
                            g.meta.updated_at = now();
                            let msg = if total == 0 {
                                "No DLC or expansions are listed for this game.".to_string()
                            } else {
                                format!("Found {total} listed, {added} new.")
                            };
                            self.dlc_note = Some((id, msg, false));
                            self.shared_changed();
                        }
                    }
                }
            }
            Event::UpdateChecked(res) => {
                self.update.checking = false;
                match res {
                    Ok(Some(rel)) => {
                        self.update.message = None;
                        self.update.available = Some(rel);
                    }
                    Ok(None) => {
                        self.update.available = None;
                        self.update.message = Some((format!("CaVault {} is the latest version.", crate::updater::CURRENT), false));
                    }
                    Err(e) => self.update.message = Some((format!("Update check failed: {e}"), true)),
                }
            }
            Event::UpdateInstalled(res) => {
                self.update.installing = false;
                match res {
                    Ok(()) => {
                        self.update.ready = true;
                        self.update.message = Some(("Update installed. Restart CaVault to use it.".into(), false));
                    }
                    Err(e) => {
                        self.update.message = Some((format!("Update failed: {e}"), true));
                        self.toast_err(format!("Update failed: {e}"));
                    }
                }
            }
        }
    }

    fn handle_picked(&mut self, purpose: PickPurpose, path: PathBuf) {
        match purpose {
            PickPurpose::InstallerFile => self.install_set_installer(path.to_string_lossy().to_string()),
            PickPurpose::InstallFolder => {
                self.install.install_dir = path.to_string_lossy().to_string();
                self.install.dir_touched = true;
            }
            PickPurpose::InstallExe => self.install.manual_exe = path.to_string_lossy().to_string(),
            PickPurpose::InstallSearchFolder => self.install_search_folder(&path),
            PickPurpose::PrefixFolder(None) => {
                self.install.setup.prefix = path.to_string_lossy().to_string();
                self.install.prefix_touched = true;
            }
            PickPurpose::PrefixFolder(Some(id)) => {
                if let Some(g) = self.st.games.get_mut(&id) {
                    g.local.wine.prefix = path.to_string_lossy().to_string();
                    self.dirty = true;
                }
            }
            PickPurpose::RunInPrefix(id) => self.run_in_prefix(&id, &path),
            PickPurpose::ExportJson => match std::fs::write(&path, crate::backup::export_json(&self.st)) {
                Ok(()) => self.toast(format!("Backup saved to {}", path.display())),
                Err(e) => self.toast_err(format!("Could not write the backup: {e}")),
            },
            PickPurpose::ExportCsv => match std::fs::write(&path, crate::backup::export_csv(&self.st)) {
                Ok(()) => self.toast(format!("Library exported to {}", path.display())),
                Err(e) => self.toast_err(format!("Could not write the file: {e}")),
            },
            PickPurpose::ImportBackup => {
                let result = std::fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|t| crate::backup::parse(&t));
                match result {
                    Ok(b) => {
                        let s = crate::backup::import_merge(&mut self.st, b);
                        self.art_check = true;
                        self.shared_changed();
                        self.toast(format!(
                            "Backup merged: {} games added, {} already present, {} wishlist items added.",
                            s.games_added, s.games_updated, s.wishlist_added
                        ));
                    }
                    Err(e) => self.toast_err(format!("Could not import: {e}")),
                }
            }
            PickPurpose::GameExe(id) => {
                if let Some(g) = self.st.games.get_mut(&id) {
                    g.local.exe = Some(path.to_string_lossy().to_string());
                    self.shared_changed();
                }
            }
            PickPurpose::ScanRoot => {
                let p = path.to_string_lossy().to_string();
                if !self.st.settings.scan_roots.contains(&p) {
                    self.st.settings.scan_roots.push(p);
                    self.dirty = true;
                }
            }
            PickPurpose::Cover(target) => self.set_cover_from_file(&target, &path),
        }
    }

    /// Seconds of the current session not yet added to the stored playtime (for live counters).
    pub fn live_extra(&self, id: &str) -> u64 {
        self.running.get(id).map(|r| r.started.elapsed().as_secs().saturating_sub(r.reported)).unwrap_or(0)
    }

    pub fn game_alive(&self, id: &str) -> bool {
        self.st.games.get(id).is_some_and(|g| !g.meta.deleted)
    }
    pub fn wish_alive(&self, id: &str) -> bool {
        self.st.wishlist.get(id).is_some_and(|w| !w.deleted)
    }

    // -------------------------------------------------------------------- sync

    pub fn sync_enabled(&self) -> bool {
        self.st.settings.github.configured() && self.st.settings.github.auto_sync
    }

    pub fn start_sync(&mut self) {
        if !self.st.settings.github.configured() {
            self.toast_err("Sync is not set up yet - open Settings and fill in the GitHub section.");
            return;
        }
        if self.sync.running {
            self.sync.again = true;
            return;
        }
        self.sync.running = true;
        self.sync.due = None;
        let input = sync::SyncInput {
            device: self.st.settings.device_name.clone(),
            shared: self.st.shared_snapshot(),
            own: self.st.own_device_file(),
        };
        let gh = sync::GitHub::new(&self.st.settings.github);
        let ctx = self.ctx_for_jobs();
        spawn_job(&self.tx, &ctx, move || Event::Sync(sync::sync(&gh, input)));
    }

    fn ctx_for_jobs(&self) -> egui::Context {
        self.job_ctx.clone()
    }

    // ------------------------------------------------------------------ covers

    /// Queue downloads for covers whose URL is known (e.g. set on another device) but not cached here.
    pub fn check_covers(&mut self) {
        let mut jobs = vec![];
        for (id, g) in &self.st.games {
            let key = cover_key_game(id);
            if !g.meta.deleted && covers::needs_download(&self.covers_dir, &key, &g.meta.cover_url) {
                jobs.push((key, g.meta.cover_url.clone()));
            }
        }
        for (id, w) in &self.st.wishlist {
            let key = cover_key_wish(id);
            if !w.deleted && covers::needs_download(&self.covers_dir, &key, &w.cover_url) {
                jobs.push((key, w.cover_url.clone()));
            }
        }
        for (key, url) in jobs {
            if self.cover_inflight.insert(key.clone()) {
                let _ = self.cover_tx.send((key, vec![url]));
            }
        }
    }

    /// Texture for a cached cover (decoded lazily, downscaled for the grid).
    pub fn cover_tex(&mut self, ctx: &egui::Context, key: &str) -> Option<(egui::TextureId, egui::Vec2)> {
        if !self.textures.contains_key(key) {
            let tex = std::fs::read(covers::path(&self.covers_dir, key))
                .ok()
                .and_then(|b| image::load_from_memory(&b).ok())
                .map(|img| {
                    let img = img.thumbnail(300, 450).to_rgba8();
                    let ci = egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw());
                    ctx.load_texture(format!("cover-{key}"), ci, egui::TextureOptions::LINEAR)
                });
            self.textures.insert(key.to_string(), tex);
        }
        self.textures.get(key).and_then(|t| t.as_ref()).map(|t| (t.id(), t.size_vec2()))
    }

    pub fn thumb_tex(&mut self, url: &str) -> Option<(egui::TextureId, egui::Vec2)> {
        if url.is_empty() {
            return None;
        }
        match self.thumbs.get(url) {
            Some(ThumbState::Ready(t)) => Some((t.id(), t.size_vec2())),
            Some(_) => None,
            None => {
                self.thumbs.insert(url.to_string(), ThumbState::Loading);
                let u = url.to_string();
                let ctx = self.ctx_for_jobs();
                spawn_job(&self.tx, &ctx, move || {
                    let bytes = crate::net::get_bytes(&u, 4 * 1024 * 1024).ok();
                    Event::Thumb { url: u, bytes }
                });
                None
            }
        }
    }

    pub fn set_cover_from_file(&mut self, target: &Target, path: &std::path::Path) {
        if !covers::is_image_path(path) {
            self.toast_err("That is not an image file (jpg, png, webp, gif or bmp).");
            return;
        }
        let key = target.cover_key();
        match covers::import_file(&self.covers_dir, &key, path) {
            Ok(()) => {
                self.textures.remove(&key);
                // A local file has no URL; clear the old one so it does not overwrite this on the next sync.
                match target {
                    Target::Game(id) => {
                        if let Some(g) = self.st.games.get_mut(id) {
                            g.meta.cover_url.clear();
                            g.meta.updated_at = now();
                        }
                    }
                    Target::Wish(id) | Target::NewWish(id) => {
                        if let Some(w) = self.st.wishlist.get_mut(id) {
                            w.cover_url.clear();
                            w.updated_at = now();
                        }
                    }
                }
                self.shared_changed();
                self.toast("Cover updated (this one is stored on this device only; use an image URL to sync it).");
            }
            Err(e) => self.toast_err(e),
        }
    }

    pub fn set_cover_from_url(&mut self, target: &Target, url: String) {
        let key = target.cover_key();
        if self.cover_inflight.insert(key.clone()) {
            let _ = self.cover_tx.send((key, vec![url]));
        }
    }

    pub fn remove_cover(&mut self, target: &Target) {
        let key = target.cover_key();
        covers::remove(&self.covers_dir, &key);
        self.textures.remove(&key);
        match target {
            Target::Game(id) => {
                if let Some(g) = self.st.games.get_mut(id) {
                    g.meta.cover_url.clear();
                    g.meta.updated_at = now();
                }
            }
            Target::Wish(id) | Target::NewWish(id) => {
                if let Some(w) = self.st.wishlist.get_mut(id) {
                    w.cover_url.clear();
                    w.updated_at = now();
                }
            }
        }
        self.shared_changed();
    }

    // ------------------------------------------------------------ file dialogs

    pub fn pick(&self, purpose: PickPurpose) {
        let tx = self.tx.clone();
        let ctx = self.ctx_for_jobs();
        std::thread::spawn(move || {
            let dialog = rfd::FileDialog::new();
            let picked = match &purpose {
                PickPurpose::InstallerFile => dialog.set_title("Choose the game's setup program").add_filter("Programs", &["exe", "msi"]).pick_file(),
                PickPurpose::InstallFolder => dialog.set_title("Choose the folder to install the game into").pick_folder(),
                PickPurpose::InstallExe => dialog.set_title("Choose the game's executable").pick_file(),
                PickPurpose::InstallSearchFolder => dialog.set_title("Choose the folder the game was installed into").pick_folder(),
                PickPurpose::PrefixFolder(_) => dialog.set_title("Choose the Wine prefix folder").pick_folder(),
                PickPurpose::RunInPrefix(_) => dialog.set_title("Choose a program to run in this prefix").add_filter("Programs", &["exe", "msi", "bat"]).pick_file(),
                PickPurpose::ExportJson => dialog
                    .set_title("Save backup")
                    .set_file_name(format!("cavault-backup-{}.json", day_key(now())))
                    .add_filter("CaVault backup", &["json"])
                    .save_file(),
                PickPurpose::ExportCsv => dialog
                    .set_title("Export library as CSV")
                    .set_file_name(format!("cavault-library-{}.csv", day_key(now())))
                    .add_filter("CSV", &["csv"])
                    .save_file(),
                PickPurpose::ImportBackup => dialog.set_title("Choose a CaVault backup").add_filter("CaVault backup", &["json"]).pick_file(),
                PickPurpose::ScanRoot => dialog.set_title("Choose a folder to scan for games").pick_folder(),
                PickPurpose::GameExe(_) => dialog.set_title("Choose the game's executable").pick_file(),
                PickPurpose::Cover(_) => dialog
                    .set_title("Choose a cover image")
                    .add_filter("Images", &["jpg", "jpeg", "png", "webp", "gif", "bmp"])
                    .pick_file(),
            };
            if let Some(path) = picked {
                let _ = tx.send(Event::Picked { purpose, path });
                ctx.request_repaint();
            }
        });
    }

    // ------------------------------------------------------------------ library

    /// Add a game from an executable. If a game with this name already exists in the synced library but has
    /// no executable on *this* device (it came from another device), the executable is attached to it.
    /// Returns (id, linked_to_existing).
    pub fn add_game(&mut self, name: &str, exe: Option<String>) -> (String, bool) {
        let base = slugify(name);
        let t = now();
        let mut linked = false;
        let id = match self.st.games.get(&base) {
            Some(g) if g.meta.deleted => base.clone(),
            Some(g) if g.local.exe.is_none() => {
                linked = true;
                base.clone()
            }
            Some(_) => unique_id(&base, |c| self.st.games.contains_key(c)),
            None => base.clone(),
        };
        self.st.unmark_removed(&id); // adding it on purpose overrides an earlier removal
        let g = self.st.games.entry(id.clone()).or_default();
        if linked {
            g.local.exe = exe;
        } else {
            g.meta = GameMeta { name: name.trim().to_string(), updated_at: t, ..Default::default() };
            g.local = LocalGame { exe, added_at: t, ..Default::default() };
        }
        self.art_check = true;
        self.shared_changed();
        (id, linked)
    }

    pub fn remove_game(&mut self, id: &str) {
        self.st.mark_removed(id); // before the executable is forgotten
        if let Some(g) = self.st.games.get_mut(id) {
            g.meta.deleted = true;
            g.meta.updated_at = now();
            g.local.exe = None;
        }
        covers::remove(&self.covers_dir, &cover_key_game(id));
        self.textures.remove(&cover_key_game(id));
        if self.lib.selected.as_deref() == Some(id) {
            self.lib.selected = None;
        }
        self.shared_changed();
    }

    /// Bring a removed game back into the library.
    pub fn restore_game(&mut self, id: &str) {
        let Some(rem) = self.st.unmark_removed(id) else { return };
        let exe = rem.exes.iter().find(|e| std::path::Path::new(e).exists()).cloned();
        match self.st.games.get_mut(id) {
            Some(g) => {
                g.meta.deleted = false;
                g.meta.updated_at = now();
                if exe.is_some() {
                    g.local.exe = exe;
                }
            }
            None => {
                self.add_game(&rem.name, exe);
            }
        }
        self.art_check = true;
        self.shared_changed();
        self.toast(format!("Restored {}.", rem.name));
    }

    pub fn play(&mut self, id: &str) {
        if self.running.contains_key(id) {
            return;
        }
        let Some(g) = self.st.games.get(id) else { return };
        let Some(exe) = g.local.exe.clone() else {
            self.toast_err("This game is not installed on this device - set its executable in the game's details.");
            return;
        };
        let spec = launcher::Spec {
            exe: PathBuf::from(exe),
            args: g.local.args.clone(),
            runner: g.local.runner.clone(),
            track_process: g.local.track_process.clone(),
            wine: g.local.wine.clone(),
            umu_cmd: self.st.settings.umu_cmd.clone(),
        };
        let name = g.meta.name.clone();
        let via = self.launch_method(id);
        self.watch.lock().unwrap().skip.insert(id.to_string());
        match launcher::start(id.to_string(), spec, &self.st.settings.wine_runner, self.tx.clone(), self.job_ctx.clone()) {
            Ok(()) => {
                let g = self.st.games.get_mut(id).unwrap();
                g.play.launches += 1;
                g.play.last_played = Some(now());
                if g.meta.status == Status::Unplayed {
                    g.meta.status = Status::Playing;
                    g.meta.updated_at = now();
                }
                self.begin_session(id, false);
                self.shared_changed();
                self.toast(format!("Launching {name} {via}..."));
            }
            Err(e) => {
                self.watch.lock().unwrap().skip.remove(id);
                self.toast_err(e)
            }
        }
    }

    /// Book-keeping common to launches from CaVault and sessions found by the watcher.
    fn begin_session(&mut self, id: &str, outside: bool) {
        let ts = now();
        self.running.insert(id.to_string(), RunInfo { started: Instant::now(), reported: 0, start_ts: ts, outside });
        self.st.sessions.push(SessionRec { id: id.to_string(), start: ts, secs: 0, outside });
        let excess = self.st.sessions.len().saturating_sub(SESSION_LOG_CAP);
        self.st.sessions.drain(..excess);
    }

    fn external_started(&mut self, id: &str) {
        if self.running.contains_key(id) || !self.game_alive(id) {
            return;
        }
        let Some(g) = self.st.games.get_mut(id) else { return };
        g.play.launches += 1;
        g.play.last_played = Some(now());
        if g.meta.status == Status::Unplayed {
            g.meta.status = Status::Playing;
            g.meta.updated_at = now();
        }
        let name = g.meta.name.clone();
        self.begin_session(id, true);
        self.shared_changed();
        self.toast(format!("{name} is running - started outside CaVault, tracking its playtime."));
    }

    /// Add played seconds to the totals, the day bucket and the session log.
    fn add_playtime(&mut self, id: &str, secs: u64) {
        if let Some(g) = self.st.games.get_mut(id) {
            g.play.seconds += secs;
            g.play.last_played = Some(now());
        }
        self.st.record_day(id, secs);
        if let Some(start) = self.running.get(id).map(|r| r.start_ts) {
            if let Some(rec) = self.st.sessions.iter_mut().rev().find(|s| s.id == id && s.start == start) {
                rec.secs += secs;
            }
        }
        self.dirty = true;
    }

    /// Read Steam's local files in the background; `apply_steam` handles the result.
    pub fn read_steam(&mut self, manual: bool) {
        if self.steam_busy {
            return;
        }
        self.steam_busy = true;
        let dir = self.st.settings.steam_dir.clone();
        spawn_job(&self.tx, &self.job_ctx, move || Event::SteamRead(crate::steam::snapshot(&dir), manual));
    }

    /// Copy Steam's playtime onto the library games that are Steam games. Returns (text, is_error).
    fn apply_steam(&mut self, snap: &crate::steam::Snapshot) -> (String, bool) {
        if snap.steam_dir.is_none() {
            return ("Steam was not found on this computer. If it is installed in an unusual place, enter its folder above.".into(), true);
        }
        let (mut matched, mut changed) = (0, 0);
        for g in self.st.games.values_mut().filter(|g| !g.meta.deleted) {
            let Some(appid) = crate::steam::match_app(snap, &g.meta.name, &g.meta.store_id, g.local.exe.as_deref()) else { continue };
            matched += 1;
            let Some(p) = snap.played.get(&appid) else { continue };
            if p.seconds > 0 && p.seconds != g.play.steam_seconds {
                g.play.steam_seconds = p.seconds;
                g.play.steam_base = g.play.seconds;
                changed += 1;
            }
            if let Some(l) = p.last_played {
                if g.play.last_played.is_none_or(|old| l > old) {
                    g.play.last_played = Some(l);
                    changed += 1;
                }
            }
        }
        if changed > 0 {
            self.dirty = true;
            if self.sync_enabled() && self.sync.due.is_none() {
                self.sync.due = Some(Instant::now() + Duration::from_secs(30));
            }
        }
        let text = format!(
            "Steam: {} installed, {} with playtime. {} of your library games are Steam games{}.",
            snap.apps.len(),
            snap.played.len(),
            matched,
            if changed > 0 { format!("; updated {changed} value(s)") } else { " (everything was already up to date)".into() }
        );
        (text, false)
    }

    /// Tell the watcher thread which games exist on this device.
    fn refresh_watch_entries(&mut self) {
        let entries: Vec<watcher::WatchEntry> = self
            .st
            .games
            .iter()
            .filter(|(_, g)| !g.meta.deleted)
            .filter_map(|(id, g)| g.local.exe.as_ref().map(|e| watcher::WatchEntry::new(id, std::path::Path::new(e), &g.local.track_process)))
            .collect();
        let mut w = self.watch.lock().unwrap();
        w.enabled = self.st.settings.watch_outside;
        w.entries = entries;
        self.last_watch_refresh = Instant::now();
    }

    // -------------------------------------------------------------- wishlist

    pub fn new_wish_id(&self, title: &str) -> String {
        let base = slugify(title);
        match self.st.wishlist.get(&base) {
            Some(w) if w.deleted => base,
            _ => unique_id(&base, |c| self.st.wishlist.contains_key(c)),
        }
    }

    pub fn add_wish_manual(&mut self, title: &str) -> String {
        let id = self.new_wish_id(title);
        let t = now();
        self.st.wishlist.insert(id.clone(), WishItem { title: title.trim().to_string(), added_at: t, updated_at: t, ..Default::default() });
        self.shared_changed();
        id
    }

    pub fn remove_wish(&mut self, id: &str) {
        if let Some(w) = self.st.wishlist.get_mut(id) {
            w.deleted = true;
            w.updated_at = now();
        }
        covers::remove(&self.covers_dir, &cover_key_wish(id));
        self.textures.remove(&cover_key_wish(id));
        if self.wish.selected.as_deref() == Some(id) {
            self.wish.selected = None;
        }
        self.shared_changed();
    }

    /// "I bought it": the item leaves the wishlist and appears in the library (cover and details carried over).
    pub fn wish_to_library(&mut self, id: &str) {
        let Some(w) = self.st.wishlist.get(id).filter(|w| !w.deleted).cloned() else { return };
        let (gid, _) = self.add_game(&w.title, None);
        if let Some(g) = self.st.games.get_mut(&gid) {
            g.meta.cover_url = w.cover_url.clone();
            g.meta.description = w.description.clone();
            g.meta.genres = w.genres.clone();
            g.meta.year = w.year;
            g.meta.developer = w.developer.clone();
            g.meta.updated_at = now();
        }
        let _ = std::fs::copy(covers::path(&self.covers_dir, &cover_key_wish(id)), covers::path(&self.covers_dir, &cover_key_game(&gid)));
        let _ = std::fs::copy(
            self.covers_dir.join(format!("{}.src", cover_key_wish(id))),
            self.covers_dir.join(format!("{}.src", cover_key_game(&gid))),
        );
        self.textures.remove(&cover_key_game(&gid));
        self.remove_wish(id);
        self.lib.selected = Some(gid);
        self.lib.query.clear();
        self.tab = Tab::Library;
        self.toast("Moved to your library. Use Scan or the game's details to point it at the executable.");
    }

    // ------------------------------------------------------------------ picker

    pub fn open_picker(&mut self, target: Target, query: String) {
        self.ticket += 1;
        let mut p = Picker { target, query, results: vec![], searching: false, applying: false, error: None, ticket: self.ticket, searched: false };
        if !p.query.trim().is_empty() {
            p.searching = true;
            self.spawn_search(p.ticket, p.query.clone());
        }
        self.picker = Some(p);
    }

    pub fn run_search(&mut self) {
        self.ticket += 1;
        let ticket = self.ticket;
        let Some(p) = self.picker.as_mut() else { return };
        p.ticket = ticket;
        p.searching = true;
        p.error = None;
        let q = p.query.clone();
        self.spawn_search(ticket, q);
    }

    fn spawn_search(&self, ticket: u64, query: String) {
        let key = self.st.settings.rawg_key.clone();
        let ctx = self.ctx_for_jobs();
        spawn_job(&self.tx, &ctx, move || Event::Search { ticket, res: meta::search(&query, &key) });
    }

    /// The user chose a search result: fetch full details and the cover, then fill the target.
    pub fn apply_result(&mut self, result: SearchResult) {
        let Some(p) = self.picker.as_mut() else { return };
        if p.applying {
            return;
        }
        p.applying = true;
        let target = p.target.clone();
        let key = target.cover_key();
        let dir = self.covers_dir.clone();
        let rawg = self.st.settings.rawg_key.clone();
        let ctx = self.ctx_for_jobs();
        spawn_job(&self.tx, &ctx, move || {
            let full = meta::details(&result, &rawg);
            let cover = covers::download(&dir, &key, &full.covers).ok();
            Event::Applied { target, res: Ok((full, cover)) }
        });
    }

    fn finish_apply(&mut self, target: Target, res: Result<(SearchResult, Option<String>), String>) {
        self.picker = None;
        let (r, cover) = match res {
            Ok(x) => x,
            Err(e) => return self.toast_err(e),
        };
        let t = now();
        self.textures.remove(&target.cover_key());
        match &target {
            Target::NewWish(id) => {
                let item = WishItem {
                    title: r.title.clone(),
                    cover_url: cover.clone().unwrap_or_default(),
                    description: r.description.clone(),
                    genres: r.genres.clone(),
                    year: r.year,
                    developer: r.developer.clone(),
                    price: r.price.clone(),
                    store_url: r.store_url.clone(),
                    priority: 2,
                    notes: String::new(),
                    added_at: t,
                    updated_at: t,
                    deleted: false,
                };
                self.st.wishlist.insert(id.clone(), item);
                self.wish.selected = Some(id.clone());
            }
            Target::Wish(id) => {
                if let Some(w) = self.st.wishlist.get_mut(id) {
                    w.description = r.description.clone();
                    w.genres = r.genres.clone();
                    w.year = r.year.or(w.year);
                    w.developer = r.developer.clone();
                    w.price = r.price.clone();
                    w.store_url = r.store_url.clone();
                    if let Some(c) = &cover {
                        w.cover_url = c.clone();
                    }
                    w.updated_at = t;
                }
            }
            Target::Game(id) => {
                if let Some(g) = self.st.games.get_mut(id) {
                    let sid = meta::store_id_of(&r);
                    if !sid.is_empty() && sid != g.meta.store_id {
                        g.meta.store_id = sid;
                    }
                    g.meta.description = r.description.clone();
                    g.meta.genres = r.genres.clone();
                    g.meta.year = r.year.or(g.meta.year);
                    g.meta.developer = r.developer.clone();
                    if let Some(c) = &cover {
                        g.meta.cover_url = c.clone();
                    }
                    g.meta.updated_at = t;
                }
            }
        }
        self.shared_changed();
        if cover.is_none() {
            self.toast_err("Details were saved, but no cover image could be downloaded for this result.");
        } else {
            self.toast(format!("Updated from {}: {}", r.source, r.title));
        }
    }

    // -------------------------------------------------------------------- scan

    pub fn start_scan(&mut self) {
        if self.scan.running {
            return;
        }
        let roots: Vec<PathBuf> = self.st.settings.scan_roots.iter().filter(|r| !r.trim().is_empty()).map(PathBuf::from).collect();
        if roots.is_empty() {
            self.toast_err("Add at least one folder to scan first.");
            return;
        }
        let known: HashSet<String> = self
            .st
            .games
            .values()
            .filter(|g| !g.meta.deleted)
            .filter_map(|g| g.local.exe.as_ref().map(|e| scanner::path_key(std::path::Path::new(e))))
            .collect();
        let ignored = self.st.ignored.clone();
        self.scan.last_added.clear();
        let depth = self.st.settings.scan_depth;
        self.scan.progress = Arc::new(Progress::default());
        self.scan.running = true;
        self.scan.rows.clear();
        let prog = self.scan.progress.clone();
        let ctx = self.ctx_for_jobs();
        spawn_job(&self.tx, &ctx, move || Event::ScanDone(scanner::scan(&roots, depth, &known, &ignored, &prog)));
    }

    pub fn add_selected_scan_rows(&mut self) {
        self.scan.last_added.clear();
        let rows = std::mem::take(&mut self.scan.rows);
        let (mut added, mut linked) = (0, 0);
        let mut rest = vec![];
        for row in rows {
            if row.selected && !row.name.trim().is_empty() {
                let exe = row.cand.exes[row.chosen].to_string_lossy().to_string();
                let (_, l) = self.add_game(&row.name, Some(exe));
                self.scan.last_added.push(row.name.trim().to_string());
                if l { linked += 1 } else { added += 1 }
            } else {
                rest.push(row);
            }
        }
        self.scan.rows = rest;
        let mut msg = format!("Added {added} game{}", if added == 1 { "" } else { "s" });
        if linked > 0 {
            msg += &format!(", and matched {linked} to games from your other devices");
        }
        self.toast(msg);
    }

    pub fn ignore_scan_row(&mut self, idx: usize) {
        let row = self.scan.rows.remove(idx);
        for e in &row.cand.exes {
            self.st.ignored.insert(scanner::path_key(e));
        }
        self.dirty = true;
    }

    // ------------------------------------------------------------ automatic art

    /// Looks up cover art and details for library games that have none, one game at a time.
    /// A game is only tried once (a miss is remembered); if the network is down the lookup pauses instead.
    /// Games the user explicitly asked for (`art_force`) are looked up even if they already have a cover.
    fn maybe_start_auto_art(&mut self) {
        if self.art_busy || self.art_paused {
            return;
        }
        let mut next = None;
        while let Some(id) = self.art_force.pop_front() {
            if let Some(g) = self.st.games.get(&id).filter(|g| !g.meta.deleted) {
                next = Some((id, g.meta.name.clone()));
                break;
            }
        }
        if next.is_none() {
            if !self.art_check || !self.st.settings.auto_art {
                return;
            }
            next = self
                .st
                .games
                .iter()
                .find(|(id, g)| {
                    !g.meta.deleted
                        && g.meta.cover_url.trim().is_empty()
                        && !g.meta.name.trim().is_empty()
                        && !self.st.art_tried.contains(*id)
                        && !covers::path(&self.covers_dir, &cover_key_game(id)).exists()
                })
                .map(|(id, g)| (id.clone(), g.meta.name.clone()));
        }
        let Some((id, name)) = next else {
            self.art_check = false;
            return;
        };
        self.art_busy = true;
        self.st.art_tried.insert(id.clone());
        self.dirty = true;
        let (rawg, dir, key) = (self.st.settings.rawg_key.clone(), self.covers_dir.clone(), cover_key_game(&id));
        let ctx = self.ctx_for_jobs();
        spawn_job(&self.tx, &ctx, move || {
            // try the full name first, then simpler forms of it, stopping at the first confident match
            let mut res: Result<Option<(SearchResult, Option<String>)>, String> = Ok(None);
            for query in meta::query_variants(&name) {
                match meta::search(&query, &rawg) {
                    Err(e) => {
                        res = Err(e);
                        break;
                    }
                    Ok(results) => {
                        if let Some(i) = meta::best_match(&query, &results) {
                            let full = meta::details(&results[i], &rawg);
                            let cover = covers::download(&dir, &key, &full.covers).ok();
                            res = Ok(Some((full, cover)));
                            break;
                        }
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(400)); // be polite to the services
            Event::AutoArt { id, res }
        });
    }

    fn finish_auto_art(&mut self, id: String, res: Result<Option<(SearchResult, Option<String>)>, String>) {
        self.art_busy = false;
        match res {
            Err(e) => {
                // Offline or blocked: do not burn through the whole library marking everything as "tried".
                self.st.art_tried.remove(&id);
                if !self.art_paused {
                    self.art_paused = true;
                    self.toast_err(format!("Automatic cover lookup paused - could not reach the cover services ({e}). Settings > Cover art has a retry button."));
                }
            }
            Ok(None) => {}
            Ok(Some((r, cover))) => {
                if let Some(g) = self.st.games.get_mut(&id).filter(|g| !g.meta.deleted) {
                    if g.meta.description.is_empty() {
                        g.meta.description = r.description.clone();
                    }
                    if g.meta.genres.is_empty() {
                        g.meta.genres = r.genres.clone();
                    }
                    if g.meta.year.is_none() {
                        g.meta.year = r.year;
                    }
                    if g.meta.developer.is_empty() {
                        g.meta.developer = r.developer.clone();
                    }
                    if g.meta.store_id.is_empty() {
                        g.meta.store_id = meta::store_id_of(&r);
                    }
                    if let Some(c) = &cover {
                        g.meta.cover_url = c.clone();
                    }
                    g.meta.updated_at = now();
                    self.textures.remove(&cover_key_game(&id));
                    self.shared_changed();
                }
            }
        }
    }

    pub fn retry_missing_art(&mut self) {
        self.st.art_tried.clear();
        self.art_paused = false;
        self.art_check = true;
        self.dirty = true;
    }

    /// Library games waiting for the automatic lookup.
    pub fn art_pending(&self) -> usize {
        let queue = self.art_force.len();
        if !self.st.settings.auto_art {
            return queue;
        }
        queue
            + self
                .st
                .games
                .iter()
                .filter(|(id, g)| {
                    !g.meta.deleted && g.meta.cover_url.trim().is_empty() && !self.st.art_tried.contains(*id) && !covers::path(&self.covers_dir, &cover_key_game(id)).exists()
                })
                .count()
    }

    /// Games still waiting for / without art (for status text).
    pub fn games_without_art(&self) -> usize {
        self.st.games.values().filter(|g| !g.meta.deleted && g.meta.cover_url.trim().is_empty()).count()
    }

    // ------------------------------------------------------------------ updates

    pub fn check_for_update(&mut self, manual: bool) {
        let repo = self.st.settings.update_repo.trim().to_string();
        if repo.is_empty() {
            if manual {
                self.update.message = Some(("Enter the repository that publishes CaVault releases first.".into(), true));
            }
            return;
        }
        if self.update.checking {
            return;
        }
        self.update.checking = true;
        // the sync token may only be offered to its own repository
        let token = if repo.eq_ignore_ascii_case(self.st.settings.github.repo.trim()) { self.st.settings.github.token.clone() } else { String::new() };
        let ctx = self.ctx_for_jobs();
        spawn_job(&self.tx, &ctx, move || Event::UpdateChecked(crate::updater::check(&sync::api_base(), &repo, &token)));
    }

    pub fn install_update(&mut self) {
        let Some(rel) = self.update.available.clone() else { return };
        if self.update.installing {
            return;
        }
        self.update.installing = true;
        self.update.message = Some((format!("Downloading {}...", rel.tag), false));
        let repo = self.st.settings.update_repo.trim().to_string();
        let same = repo.eq_ignore_ascii_case(self.st.settings.github.repo.trim());
        let token = if same { self.st.settings.github.token.clone() } else { String::new() };
        let ctx = self.ctx_for_jobs();
        spawn_job(&self.tx, &ctx, move || {
            let tmp = std::env::temp_dir().join(format!("cavault-update-{}", std::process::id()));
            let res = crate::updater::download(&rel, &token, same, &tmp).and_then(|_| crate::updater::install(&tmp).map(|_| ()));
            let _ = std::fs::remove_file(&tmp);
            Event::UpdateInstalled(res)
        });
    }

    /// Start the (new) executable and close this instance.
    pub fn restart(&mut self, ctx: &egui::Context) {
        self.save_if_dirty();
        match self.exe_path.clone().map(|p| std::process::Command::new(p).spawn()) {
            Some(Ok(_)) => {
                self.force_quit = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            _ => self.toast_err("Could not restart automatically - please start CaVault again yourself."),
        }
    }

    // --------------------------------------------------------------------- DLC

    /// Ask Steam / RAWG which DLC and expansions exist for a game and add them (unowned) to its list.
    pub fn start_dlc_lookup(&mut self, id: &str) {
        let Some(g) = self.st.games.get(id).filter(|g| !g.meta.deleted) else { return };
        if !self.dlc_busy.insert(id.to_string()) {
            return;
        }
        self.dlc_note = None;
        let (name, store_id, rawg) = (g.meta.name.clone(), g.meta.store_id.clone(), self.st.settings.rawg_key.clone());
        let id = id.to_string();
        let ctx = self.ctx_for_jobs();
        spawn_job(&self.tx, &ctx, move || Event::DlcFetched { res: meta::find_dlc(&name, &store_id, &rawg), id });
    }

    /// Put one DLC of a game on the wishlist (with its price, link and banner).
    pub fn dlc_to_wishlist(&mut self, game_id: &str, idx: usize) {
        let Some((game, dlc)) = self.st.games.get(game_id).and_then(|g| g.meta.dlc.get(idx).map(|d| (g.meta.name.clone(), d.clone()))) else { return };
        let title = if dlc.name.to_lowercase().starts_with(&game.to_lowercase()) { dlc.name.clone() } else { format!("{game} - {}", dlc.name) };
        let wid = self.new_wish_id(&title);
        let t = now();
        self.st.wishlist.insert(
            wid.clone(),
            WishItem {
                title,
                cover_url: dlc.cover_url.clone(),
                year: dlc.year,
                price: dlc.price.clone(),
                store_url: dlc.store_url.clone(),
                priority: 2,
                added_at: t,
                updated_at: t,
                ..Default::default()
            },
        );
        self.check_covers();
        self.shared_changed();
        self.toast(format!("Added \"{}\" to your wishlist.", dlc.name));
    }

    /// A plain-words description of how Play starts this game on this device.
    pub fn launch_method(&self, id: &str) -> String {
        let Some(g) = self.st.games.get(id) else { return String::new() };
        let exe = g.local.exe.clone().unwrap_or_default();
        if cfg!(unix) && exe.to_lowercase().ends_with(".exe") && g.local.wine.kind == RunnerKind::Umu {
            let r = g.local.wine.runner.trim();
            format!("with Proton `{}` (own prefix)", if r.is_empty() { "GE-Proton" } else { r })
        } else if cfg!(unix) && exe.to_lowercase().ends_with(".exe") && g.local.wine.kind == RunnerKind::Wine {
            format!("with Wine `{}` (own prefix)", g.local.wine.runner.trim())
        } else if cfg!(unix) && exe.to_lowercase().ends_with(".exe") {
            let r = if g.local.runner.trim().is_empty() { self.st.settings.wine_runner.trim() } else { g.local.runner.trim() };
            format!("with `{r}` (shared prefix - give it its own setup below)")
        } else {
            "directly".to_string()
        }
    }

    // ----------------------------------------------------------- install wizard

    pub fn ensure_runners(&mut self) {
        if self.runners.is_none() {
            self.runners = Some(crate::runners::detect());
        }
    }

    pub fn open_install(&mut self) {
        self.ensure_runners();
        let mut setup = self.st.settings.new_game_setup.clone();
        if cfg!(unix) && setup.kind == RunnerKind::Global {
            setup.kind = RunnerKind::Umu;
            setup.runner = "GE-Proton".into();
        }
        self.install = InstallUi { open: true, setup, ..Default::default() };
    }

    pub fn install_set_installer(&mut self, path: String) {
        self.install.installer = path;
        if !self.install.name_touched {
            self.install.name = installer::guess_name(std::path::Path::new(self.install.installer.trim().trim_matches('"')));
        }
        self.install_refresh_defaults();
    }

    /// Install folder and prefix follow the game name until the user types their own.
    pub fn install_refresh_defaults(&mut self) {
        let name = self.install.name.trim().to_string();
        if name.is_empty() {
            return;
        }
        if !self.install.dir_touched {
            let root = self.st.settings.scan_roots.iter().find(|r| std::path::Path::new(r).is_dir()).map(PathBuf::from);
            self.install.install_dir = installer::suggest_install_dir(&name, root.as_deref()).to_string_lossy().to_string();
        }
        if !self.install.prefix_touched {
            self.install.setup.prefix = installer::default_prefix(&self.data_dir, &name).to_string_lossy().to_string();
        }
    }

    pub fn start_install(&mut self) {
        let installer_path = PathBuf::from(self.install.installer.trim().trim_matches('"'));
        let setup = self.install.setup.clone();
        let fail = |app: &mut App, m: &str| app.install.message = Some(m.to_string());
        if self.install.name.trim().is_empty() {
            return fail(self, "Give the game a name.");
        }
        if cfg!(unix) {
            if setup.kind == RunnerKind::Global {
                return fail(self, "Choose a runner first.");
            }
            if setup.prefix.trim().is_empty() {
                return fail(self, "Choose a prefix folder.");
            }
            let umu_missing = setup.kind == RunnerKind::Umu && self.st.settings.umu_cmd.trim() == "umu-run" && self.runners.as_ref().is_some_and(|r| r.umu.is_none());
            if umu_missing {
                return fail(self, crate::runners::UMU_INSTALL_HINT);
            }
        }
        let install_dir = PathBuf::from(self.install.install_dir.trim());
        let library: Vec<PathBuf> = self.st.settings.scan_roots.iter().map(PathBuf::from).collect();
        let roots = installer::watched_roots(&setup, &install_dir, &library);
        let before = installer::snapshot_exes(&roots);
        let mut cmd = match installer::installer_command(&setup, &self.st.settings.umu_cmd, &installer_path) {
            Ok(c) => c,
            Err(e) => return fail(self, &e),
        };
        cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        self.install.roots = roots;
        self.install.before = before;
        self.install.cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.install.started = Some(Instant::now());
        self.install.message = None;
        self.install.step = InstallStep::Running;
        // remember the runner choice for the next game
        self.st.settings.new_game_setup = WineSetup { prefix: String::new(), ..setup };
        self.dirty = true;
        let ctx = self.ctx_for_jobs();
        installer::run(cmd, self.install.cancel.clone(), self.tx.clone(), ctx);
    }

    /// Look for what the setup program added. When one program is clearly the game it is added right away; the user
    /// is only asked when several fit equally well or nothing was found.
    pub fn install_collect(&mut self) {
        let found = installer::new_games(&self.install.before, &self.install.roots);
        let (ranked, sure) = installer::rank(&self.install.name, found);
        let mut seen = std::collections::HashSet::new();
        self.install.candidates = ranked.into_iter().flat_map(|c| c.exes).filter(|e| seen.insert(e.clone())).collect();
        self.install.chosen = 0;
        self.install.manual_exe.clear();
        self.install.message = None;
        if sure && !self.install.candidates.is_empty() {
            self.install_finish(true);
        } else {
            self.install.step = InstallStep::Pick;
        }
    }

    /// The user pointed at a folder to look in (when the installer put the game somewhere unexpected).
    pub fn install_search_folder(&mut self, dir: &std::path::Path) {
        let mut found: Vec<PathBuf> = scanner::scan_one(dir, 4).map(|c| c.exes).unwrap_or_default();
        if found.is_empty() {
            let none = std::collections::HashSet::new();
            let ignored = std::collections::BTreeSet::new();
            found = scanner::scan(&[dir.to_path_buf()], 4, &none, &ignored, &scanner::Progress::default()).into_iter().flat_map(|c| c.exes).collect();
        }
        self.install.message = if found.is_empty() { Some(format!("No program found in {}.", dir.display())) } else { None };
        self.install.candidates = found;
        self.install.chosen = 0;
        self.install.step = InstallStep::Pick;
    }

    pub fn install_finish(&mut self, automatic: bool) {
        let exe = if !self.install.manual_exe.trim().is_empty() { self.install.manual_exe.trim().trim_matches('"').to_string() } else { self.install.candidates.get(self.install.chosen).map(|p| p.to_string_lossy().to_string()).unwrap_or_default() };
        if exe.is_empty() || !std::path::Path::new(&exe).exists() {
            self.install.message = Some("Choose the game's executable (the file that starts the game).".into());
            return;
        }
        let name = self.install.name.trim().to_string();
        let (id, _) = self.add_game(&name, Some(exe));
        if cfg!(unix) {
            if let Some(g) = self.st.games.get_mut(&id) {
                g.local.wine = self.install.setup.clone();
            }
        }
        self.install.open = false;
        self.lib.selected = Some(id);
        self.lib.query.clear();
        self.tab = Tab::Library;
        self.shared_changed();
        if automatic {
            let shown = self.install.candidates.get(self.install.chosen).and_then(|p| p.file_name()).map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
            self.toast(format!("{name} installed and added (started with {shown}). Wrong program? Change it under On this device."));
        } else {
            self.toast(format!("{name} added. Press Play to start it."));
        }
    }

    /// Run a program (a patch, a DLC installer, winecfg...) inside a game's prefix.
    pub fn run_in_prefix(&mut self, id: &str, program: &std::path::Path) {
        let Some(g) = self.st.games.get(id) else { return };
        let setup = g.local.wine.clone();
        match launcher::wine_command(&setup, &self.st.settings.umu_cmd, program, "") {
            Ok(mut cmd) => match cmd.spawn() {
                Ok(mut child) => {
                    std::thread::spawn(move || {
                        let _ = child.wait();
                    });
                    self.toast(format!("Started {} in this game's prefix.", program.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default()));
                }
                Err(e) => self.toast_err(format!("Could not start it: {e}")),
            },
            Err(e) => self.toast_err(e),
        }
    }
}
