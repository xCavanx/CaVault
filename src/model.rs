//! Data model. Everything here is serialisable.
//!
//! Three kinds of data exist, and they are kept apart on purpose:
//!  * **shared** data (`GameMeta`, `WishItem`) is identical on every device and is
//!    merged through GitHub with last-writer-wins per item;
//!  * **per-device** data (`PlayStat`, installed list) is only ever written by the device
//!    it belongs to, so devices can never conflict - totals are summed when displayed;
//!  * **local** data (executable paths, tokens, scan folders) never leaves the machine.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// Stable, device-independent id derived from a title ("X-COM: UFO Defense" -> "x-com-ufo-defense").
pub fn slugify(s: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in s.chars().flat_map(|c| c.to_lowercase()) {
        if c.is_alphanumeric() {
            out.push(c);
            dash = false;
        } else if !dash && !out.is_empty() {
            out.push('-');
            dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() { "untitled".into() } else { out }
}

/// Make `base` unique within `taken`.
pub fn unique_id<'a>(base: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(base) {
        return base.to_string();
    }
    (2..).map(|n| format!("{base}-{n}")).find(|c| !taken(c)).unwrap()
}

/// Sort key for titles: case-insensitive, ignores a leading "The/A/An", and orders numbers naturally
/// ("Game 2" before "Game 10").
pub fn sort_key(name: &str) -> String {
    let lower = name.trim().to_lowercase();
    let stripped = ["the ", "an ", "a "].iter().find_map(|a| lower.strip_prefix(a)).unwrap_or(&lower);
    let mut out = String::new();
    let mut digits = String::new();
    for c in stripped.chars().chain(std::iter::once('\0')) {
        if c.is_ascii_digit() {
            digits.push(c);
            continue;
        }
        if !digits.is_empty() {
            out.push_str(&format!("{:0>8}", digits));
            digits.clear();
        }
        if c != '\0' {
            out.push(c);
        }
    }
    out
}

pub fn fmt_duration(secs: u64) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    if h >= 100 {
        format!("{h}h")
    } else if h > 0 {
        format!("{h}h {m:02}m")
    } else if m > 0 {
        format!("{m}m")
    } else if secs > 0 {
        format!("{secs}s")
    } else {
        "never played".into()
    }
}

pub fn fmt_ago(ts: i64) -> String {
    let d = now() - ts;
    match d {
        d if d < 60 => "just now".into(),
        d if d < 3600 => format!("{} min ago", d / 60),
        d if d < 86_400 => format!("{} h ago", d / 3600),
        d if d < 86_400 * 2 => "yesterday".to_string(),
        d if d < 86_400 * 60 => format!("{} days ago", d / 86_400),
        _ => chrono::DateTime::from_timestamp(ts, 0)
            .map(|t| t.format("%Y-%m-%d").to_string())
            .unwrap_or_default(),
    }
}

// ---------------------------------------------------------------- shared data

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    #[default]
    Unplayed,
    Playing,
    Completed,
    Shelved,
}

impl Status {
    pub const ALL: [Status; 4] = [Status::Unplayed, Status::Playing, Status::Completed, Status::Shelved];
    pub fn label(self) -> &'static str {
        match self {
            Status::Unplayed => "Unplayed",
            Status::Playing => "Playing",
            Status::Completed => "Completed",
            Status::Shelved => "Shelved",
        }
    }
}

/// One piece of downloadable content or an expansion pack of a game.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Dlc {
    pub name: String,
    pub owned: bool,
    pub year: Option<u16>,
    pub price: String,
    pub store_url: String,
    /// "steam:12345" / "rawg:678" when it came from an online lookup (used to avoid duplicates).
    pub ext_id: String,
    /// Banner image, used as the cover if it is moved to the wishlist.
    pub cover_url: String,
}

/// Compare names ignoring case and punctuation ("Ice-Cream Expansion" == "ice cream expansion").
pub fn same_title(a: &str, b: &str) -> bool {
    let n = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect::<String>();
    !n(a).is_empty() && n(a) == n(b)
}

/// Add fetched DLC to a game's list without disturbing what you already recorded (owned flags, your own entries).
/// Returns how many were new.
pub fn merge_dlc(list: &mut Vec<Dlc>, fetched: Vec<Dlc>) -> usize {
    let mut added = vec![];
    for f in fetched {
        let hit = list.iter_mut().find(|d| (!f.ext_id.is_empty() && d.ext_id == f.ext_id) || same_title(&d.name, &f.name));
        match hit {
            Some(d) => {
                if d.ext_id.is_empty() {
                    d.ext_id = f.ext_id.clone();
                }
                if d.price.is_empty() {
                    d.price = f.price.clone();
                }
                if d.year.is_none() {
                    d.year = f.year;
                }
                if d.store_url.is_empty() {
                    d.store_url = f.store_url.clone();
                }
                if d.cover_url.is_empty() {
                    d.cover_url = f.cover_url.clone();
                }
            }
            None => added.push(f),
        }
    }
    added.sort_by(|a, b| a.year.cmp(&b.year).then_with(|| a.name.cmp(&b.name)));
    let n = added.len();
    list.extend(added);
    list.truncate(200);
    n
}

/// Per-game information that is the same on every device.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct GameMeta {
    pub name: String,
    pub status: Status,
    pub favourite: bool,
    /// Retired: ratings were removed from the interface; kept so older data files still load.
    pub rating: u8,
    pub notes: String,
    pub cover_url: String,
    pub description: String,
    pub genres: Vec<String>,
    /// DLC and expansion packs, and which of them you own.
    pub dlc: Vec<Dlc>,
    /// Where the details came from ("steam:70" / "rawg:123"), so DLC can be looked up without searching again.
    pub store_id: String,
    /// Free-form labels you assign yourself ("co-op", "needs patch", "Settlers series").
    pub tags: Vec<String>,
    pub year: Option<u16>,
    pub developer: String,
    pub updated_at: i64,
    /// Tombstone, so that deletions propagate to other devices.
    pub deleted: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct WishItem {
    pub title: String,
    pub cover_url: String,
    pub description: String,
    pub genres: Vec<String>,
    pub year: Option<u16>,
    pub developer: String,
    pub price: String,
    pub store_url: String,
    /// 1 = low, 2 = medium, 3 = high
    pub priority: u8,
    pub notes: String,
    pub added_at: i64,
    pub updated_at: i64,
    pub deleted: bool,
}

impl Default for WishItem {
    fn default() -> Self {
        WishItem {
            title: String::new(),
            cover_url: String::new(),
            description: String::new(),
            genres: vec![],
            year: None,
            developer: String::new(),
            price: String::new(),
            store_url: String::new(),
            priority: 2,
            notes: String::new(),
            added_at: 0,
            updated_at: 0,
            deleted: false,
        }
    }
}

pub trait Stamped {
    fn stamp(&self) -> i64;
    fn is_deleted(&self) -> bool;
}
impl Stamped for GameMeta {
    fn stamp(&self) -> i64 {
        self.updated_at
    }
    fn is_deleted(&self) -> bool {
        self.deleted
    }
}
impl Stamped for WishItem {
    fn stamp(&self) -> i64 {
        self.updated_at
    }
    fn is_deleted(&self) -> bool {
        self.deleted
    }
}

/// The file `shared.json` in the GitHub repo.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct SharedFile {
    pub version: u32,
    pub games: BTreeMap<String, GameMeta>,
    pub wishlist: BTreeMap<String, WishItem>,
}

// ------------------------------------------------------------- per-device data

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct PlayStat {
    pub seconds: u64,
    pub launches: u32,
    pub last_played: Option<i64>,
    /// Total play time of this game according to the Steam client (read from its local files).
    /// Steam counts per account, not per device, so it is never added up across devices.
    pub steam_seconds: u64,
    /// `seconds` (timed by CaVault on this device) at the moment `steam_seconds` was read: Steam's number
    /// already contains those, only what is timed afterwards is added on top.
    pub steam_base: u64,
}

/// Play time per local calendar day ("2026-11-27") per game id, in seconds.
pub type Daily = BTreeMap<String, BTreeMap<String, u64>>;

/// One play session on this device (kept locally; the synced history is the per-day aggregate).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct SessionRec {
    pub id: String,
    pub start: i64,
    pub secs: u64,
    /// Started outside CaVault (desktop shortcut, another launcher) and detected by the watcher.
    pub outside: bool,
}

pub fn day_key(ts: i64) -> String {
    chrono::DateTime::from_timestamp(ts, 0)
        .map(|t| t.with_timezone(&chrono::Local).format("%Y-%m-%d").to_string())
        .unwrap_or_default()
}

/// Playtime only grows, so per day/game the larger value is the newer one.
pub fn merge_daily(a: &Daily, b: &Daily) -> Daily {
    let mut out = a.clone();
    for (day, games) in b {
        let e = out.entry(day.clone()).or_default();
        for (id, secs) in games {
            let slot = e.entry(id.clone()).or_insert(0);
            *slot = (*slot).max(*secs);
        }
    }
    out
}

/// The file `devices/<name>.json` in the GitHub repo. Written only by that device.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct DeviceFile {
    pub version: u32,
    pub device: String,
    pub updated_at: i64,
    pub os: String,
    pub play: BTreeMap<String, PlayStat>,
    /// Per-day history (from the time session history was introduced).
    pub daily: Daily,
    /// ids of games that have a launchable executable on this device
    pub installed: BTreeSet<String>,
}

// ------------------------------------------------------------------ local data

/// How a Windows game is run on Linux.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RunnerKind {
    /// Not set up per game: the global runner from Settings is used (plain `wine` by default).
    #[default]
    Global,
    /// Proton (GE-Proton or any Proton build) through `umu-run`: brings DXVK, VKD3D-Proton and NVAPI.
    Umu,
    /// A specific Wine build.
    Wine,
}

/// The Wine/Proton configuration of one game: which runner, which Wine prefix, which options.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct WineSetup {
    pub kind: RunnerKind,
    /// Umu: `GE-Proton` (the latest, downloaded by umu) or the folder of a Proton build. Wine: path to the `wine` binary.
    pub runner: String,
    /// The Wine prefix (the game's private fake Windows drive).
    pub prefix: String,
    /// Extra environment variables, one `NAME=value` per line.
    pub env: String,
    /// Enable NVIDIA's NVAPI helper (needed for DLSS and by some DirectX 12 games on NVIDIA cards).
    pub nvapi: bool,
    pub gamemode: bool,
    pub mangohud: bool,
    /// Wine only: use esync/fsync, which is faster.
    pub sync: bool,
}

impl Default for WineSetup {
    fn default() -> Self {
        WineSetup { kind: RunnerKind::Global, runner: String::new(), prefix: String::new(), env: String::new(), nvapi: false, gamemode: false, mangohud: false, sync: true }
    }
}

/// `NAME=value` lines -> pairs. Blank lines, `#` comments and malformed names are ignored.
pub fn parse_env(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|l| {
            let l = l.trim();
            let (k, v) = l.split_once('=')?;
            let k = k.trim();
            let valid = !k.is_empty() && !k.starts_with(|c: char| c.is_ascii_digit()) && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            (valid && !l.starts_with('#')).then(|| (k.to_string(), v.trim().to_string()))
        })
        .collect()
}

/// Things that only make sense on this machine.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct LocalGame {
    pub exe: Option<String>,
    pub args: String,
    /// Overrides the global Wine/Proton runner for this game (Linux only).
    pub runner: String,
    /// Process name to keep watching after the launched process exits (for games that start via a launcher).
    pub track_process: String,
    /// Retired: older versions could start a game through another launcher. Only read to tell the user once.
    pub lutris: String,
    /// Per-game Wine/Proton setup (Linux).
    pub wine: WineSetup,
    pub added_at: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Game {
    pub meta: GameMeta,
    pub local: LocalGame,
    /// Playtime on *this* device.
    pub play: PlayStat,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct GithubSettings {
    /// "owner/repo"
    pub repo: String,
    pub branch: String,
    pub token: String,
    pub auto_sync: bool,
}

impl Default for GithubSettings {
    fn default() -> Self {
        GithubSettings { repo: String::new(), branch: "main".into(), token: String::new(), auto_sync: true }
    }
}

impl GithubSettings {
    pub fn configured(&self) -> bool {
        self.repo.contains('/') && !self.token.trim().is_empty()
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub device_name: String,
    pub scan_roots: Vec<String>,
    pub scan_depth: u8,
    /// Command used to start .exe files on Linux, e.g. `wine`, `umu-run`, `env WINEPREFIX=/home/me/pfx wine`.
    pub wine_runner: String,
    /// Command of umu-launcher (runs Proton outside Steam).
    pub umu_cmd: String,
    /// The setup offered for the next game that is installed or set up (remembers your last choice).
    pub new_game_setup: WineSetup,
    pub github: GithubSettings,
    /// Optional key for https://rawg.io/apidocs - much better coverage of old games than Steam.
    pub rawg_key: String,
    /// Scan adds everything it finds straight to the library (no review step).
    pub scan_auto_add: bool,
    /// Look up cover art + details in the background for games that have none.
    pub auto_art: bool,
    /// Notice games started outside CaVault (shortcuts, other launchers) and count their playtime.
    pub watch_outside: bool,
    /// Check GitHub releases of `update_repo` for a newer CaVault.
    pub check_updates: bool,
    /// "owner/repo" whose releases contain the CaVault executables.
    pub update_repo: String,
    /// Width of a game cover card in the grid, in points.
    pub card_width: f32,
    /// Start minimised when CaVault is launched at login (the flag is part of the registered startup command).
    pub autostart_minimized: bool,
    /// Take play time of Steam games from the Steam client instead of (only) timing them here.
    pub steam_playtime: bool,
    /// Steam folder, when it is not in the usual place. Empty = detect.
    pub steam_dir: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            device_name: default_device_name(),
            scan_roots: vec![],
            scan_depth: 3,
            wine_runner: "wine".into(),
            umu_cmd: "umu-run".into(),
            new_game_setup: WineSetup { kind: RunnerKind::Umu, runner: "GE-Proton".into(), nvapi: std::path::Path::new("/proc/driver/nvidia").exists(), ..Default::default() },
            github: GithubSettings::default(),
            rawg_key: String::new(),
            scan_auto_add: true,
            auto_art: true,
            watch_outside: true,
            check_updates: true,
            update_repo: String::new(),
            card_width: 120.0,
            autostart_minimized: true,
            steam_playtime: true,
            steam_dir: String::new(),
        }
    }
}

pub fn default_device_name() -> String {
    let raw = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .or_else(|_| std::fs::read_to_string("/etc/hostname").map(|s| s.trim().to_string()))
        .unwrap_or_else(|_| "my-pc".into());
    sanitize_device_name(&raw)
}

/// Device names become file names in the repo, so keep them boring.
pub fn sanitize_device_name(s: &str) -> String {
    let t: String = s
        .trim()
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
        .collect();
    let t = t.trim_matches('-').to_string();
    if t.is_empty() { "my-pc".into() } else { t }
}

pub fn os_name() -> &'static str {
    std::env::consts::OS
}

/// A game the user removed on purpose. Scans never offer it again (by name or by executable path).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct RemovedGame {
    pub name: String,
    /// Executables it had on this device when it was removed.
    pub exes: Vec<String>,
    pub at: i64,
}

/// Everything persisted in `state.json`.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct State {
    pub settings: Settings,
    pub games: BTreeMap<String, Game>,
    pub wishlist: BTreeMap<String, WishItem>,
    /// Latest copy of every *other* device's file, as last pulled from GitHub.
    pub devices: BTreeMap<String, DeviceFile>,
    /// Executables the user told the scanner to stop suggesting.
    pub ignored: BTreeSet<String>,
    /// Games the automatic art lookup has already tried (so a miss is not retried every start).
    pub art_tried: BTreeSet<String>,
    /// Games removed on purpose, by id. Kept permanently (unlike the synced tombstones, which expire).
    pub removed: BTreeMap<String, RemovedGame>,
    /// This device's play time per day (also uploaded inside the device file).
    pub daily: Daily,
    /// This device's most recent sessions (newest last), capped.
    pub sessions: Vec<SessionRec>,
    pub last_sync: Option<i64>,
}

impl State {
    /// Play time timed by CaVault, on all devices.
    pub fn tracked_seconds(&self, id: &str) -> u64 {
        let own = self.games.get(id).map(|g| g.play.seconds).unwrap_or(0);
        own + self.devices.values().filter_map(|d| d.play.get(id)).map(|p| p.seconds).sum::<u64>()
    }
    /// What Steam says (account-wide, so the largest reading of any device, not their sum).
    pub fn steam_seconds(&self, id: &str) -> u64 {
        let own = self.games.get(id).map(|g| g.play.steam_seconds).unwrap_or(0);
        self.devices.values().filter_map(|d| d.play.get(id)).map(|p| p.steam_seconds).chain([own]).max().unwrap_or(0)
    }
    /// Steam's number (when there is one) plus whatever CaVault timed since it was read. Steam's total
    /// already contains the sessions CaVault timed before that, so those are not added a second time.
    pub fn total_seconds(&self, id: &str) -> u64 {
        let steam = self.steam_seconds(id);
        if steam == 0 {
            return self.tracked_seconds(id);
        }
        let own = self.games.get(id).map(|g| &g.play);
        let delta = |p: &PlayStat| if p.steam_seconds > 0 { p.seconds.saturating_sub(p.steam_base) } else { p.seconds };
        steam + own.map(delta).unwrap_or(0) + self.devices.values().filter_map(|d| d.play.get(id)).map(delta).sum::<u64>()
    }
    pub fn total_launches(&self, id: &str) -> u32 {
        let own = self.games.get(id).map(|g| g.play.launches).unwrap_or(0);
        own + self.devices.values().filter_map(|d| d.play.get(id)).map(|p| p.launches).sum::<u32>()
    }
    pub fn last_played(&self, id: &str) -> Option<i64> {
        let own = self.games.get(id).and_then(|g| g.play.last_played);
        self.devices.values().filter_map(|d| d.play.get(id)).filter_map(|p| p.last_played).chain(own).max()
    }
    /// Names of devices (other than this one) that have this game installed.
    pub fn installed_elsewhere(&self, id: &str) -> Vec<&str> {
        self.devices.values().filter(|d| d.installed.contains(id)).map(|d| d.device.as_str()).collect()
    }
    pub fn own_device_file(&self) -> DeviceFile {
        DeviceFile {
            version: 1,
            device: self.settings.device_name.clone(),
            updated_at: now(),
            os: os_name().into(),
            play: self
                .games
                .iter()
                .filter(|(_, g)| g.play.seconds > 0 || g.play.launches > 0 || g.play.steam_seconds > 0)
                .map(|(id, g)| (id.clone(), g.play.clone()))
                .collect(),
            daily: self.daily.clone(),
            installed: self
                .games
                .iter()
                .filter(|(_, g)| g.local.exe.is_some() && !g.meta.deleted)
                .map(|(id, _)| id.clone())
                .collect(),
        }
    }
    /// Remember that the user removed this game, so scans never bring it back. Call before clearing its executable.
    pub fn mark_removed(&mut self, id: &str) {
        let Some(g) = self.games.get(id) else { return };
        let (name, exes) = (g.meta.name.clone(), g.local.exe.iter().cloned().collect::<Vec<_>>());
        for e in &exes {
            self.ignored.insert(crate::scanner::path_key(std::path::Path::new(e)));
        }
        let r = self.removed.entry(id.to_string()).or_default();
        r.name = name;
        for e in exes {
            if !r.exes.contains(&e) {
                r.exes.push(e);
            }
        }
        r.at = now();
    }

    /// Take a game off the removed list again (and let its executables be found by scans).
    pub fn unmark_removed(&mut self, id: &str) -> Option<RemovedGame> {
        let r = self.removed.remove(id)?;
        for e in &r.exes {
            self.ignored.remove(&crate::scanner::path_key(std::path::Path::new(e)));
        }
        Some(r)
    }

    /// Games deleted before the removed list existed (or on another device) are covered too.
    pub fn backfill_removed(&mut self) {
        let missing: Vec<(String, String, i64)> =
            self.games.iter().filter(|(id, g)| g.meta.deleted && !self.removed.contains_key(*id)).map(|(id, g)| (id.clone(), g.meta.name.clone(), g.meta.updated_at)).collect();
        for (id, name, at) in missing {
            self.removed.insert(id, RemovedGame { name, exes: vec![], at });
        }
    }

    /// Would a scan result with this name be a game the user removed?
    pub fn is_removed_title(&self, name: &str) -> bool {
        let slug = slugify(name);
        // by id, and by name too (a game renamed after it was added keeps its old id)
        self.removed.contains_key(&slug) || self.removed.values().any(|r| !r.name.is_empty() && slugify(&r.name) == slug)
    }

    /// Add `secs` of play time for `id` to today's bucket.
    pub fn record_day(&mut self, id: &str, secs: u64) {
        if secs > 0 {
            *self.daily.entry(day_key(now())).or_default().entry(id.to_string()).or_insert(0) += secs;
        }
    }

    /// Seconds played of `id` over the last `days` days, on all devices.
    pub fn recent_seconds(&self, id: &str, days: i64) -> u64 {
        let cutoff = day_key(now() - days * 86_400);
        let sum = |d: &Daily| d.range(cutoff.clone()..).filter_map(|(_, g)| g.get(id)).sum::<u64>();
        sum(&self.daily) + self.devices.values().map(|d| sum(&d.daily)).sum::<u64>()
    }

    pub fn shared_snapshot(&self) -> SharedFile {
        SharedFile {
            version: 1,
            games: self.games.iter().map(|(k, g)| (k.clone(), g.meta.clone())).collect(),
            wishlist: self.wishlist.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs() {
        assert_eq!(slugify("X-COM: UFO Defense"), "x-com-ufo-defense");
        assert_eq!(slugify("  Doom II!! "), "doom-ii");
        assert_eq!(slugify("***"), "untitled");
    }

    #[test]
    fn unique() {
        let taken = ["a", "a-2"];
        assert_eq!(unique_id("a", |s| taken.contains(&s)), "a-3");
        assert_eq!(unique_id("b", |s| taken.contains(&s)), "b");
    }

    #[test]
    fn removed_games_are_remembered_by_name_and_path() {
        let mut st = State::default();
        let g = st.games.entry("fm27-pregame-editor".into()).or_default();
        g.meta.name = "FM27 Pregame Editor".into();
        g.local.exe = Some("/games/FM27/editor.exe".into());
        st.mark_removed("fm27-pregame-editor");
        assert!(st.is_removed_title("FM27 Pregame Editor"));
        assert!(st.is_removed_title("fm27 pregame editor"), "same slug");
        assert!(!st.is_removed_title("FM27"));
        st.games.get_mut("fm27-pregame-editor").unwrap().meta.name = "Renamed".into();
        st.removed.get_mut("fm27-pregame-editor").unwrap().name = "Renamed".into();
        assert!(st.is_removed_title("FM27 Pregame Editor") && st.is_removed_title("renamed"), "by id and by name");
        st.removed.get_mut("fm27-pregame-editor").unwrap().name = "FM27 Pregame Editor".into();
        assert!(st.ignored.contains(&crate::scanner::path_key(std::path::Path::new("/games/FM27/editor.exe"))));
        let back = st.unmark_removed("fm27-pregame-editor").unwrap();
        assert_eq!(back.name, "FM27 Pregame Editor");
        assert!(!st.is_removed_title("FM27 Pregame Editor") && st.ignored.is_empty());
        assert!(st.unmark_removed("nope").is_none());

        // an old tombstone with no record is picked up
        st.games.entry("old-tool".into()).or_default().meta = GameMeta { name: "Old Tool".into(), deleted: true, updated_at: 5, ..Default::default() };
        st.backfill_removed();
        assert!(st.is_removed_title("Old Tool"));
    }

    #[test]
    fn env_lines_are_parsed_leniently() {
        let e = parse_env("# comment\nDXVK_HUD=fps\n  WINEDLLOVERRIDES = dxgi=n,b \nbad line\n9X=1\nEMPTY=\n=x\n");
        assert_eq!(e, [("DXVK_HUD".to_string(), "fps".to_string()), ("WINEDLLOVERRIDES".into(), "dxgi=n,b".into()), ("EMPTY".into(), String::new())]);
    }

    #[test]
    fn dlc_merge_keeps_what_you_recorded() {
        let mut list = vec![Dlc { name: "Ice-Cream Expansion".into(), owned: true, ..Default::default() }, Dlc { name: "My own addon".into(), ..Default::default() }];
        let fetched = vec![
            Dlc { name: "ice cream expansion".into(), price: "4.99 USD".into(), ext_id: "steam:2".into(), year: Some(1998), ..Default::default() },
            Dlc { name: "Z Pack".into(), ext_id: "steam:9".into(), year: Some(2001), ..Default::default() },
            Dlc { name: "A Pack".into(), ext_id: "steam:8".into(), year: Some(1999), ..Default::default() },
        ];
        assert_eq!(merge_dlc(&mut list, fetched.clone()), 2);
        assert!(list[0].owned, "owned flag untouched");
        assert_eq!((list[0].price.as_str(), list[0].ext_id.as_str(), list[0].year), ("4.99 USD", "steam:2", Some(1998)));
        assert_eq!(list.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["Ice-Cream Expansion", "My own addon", "A Pack", "Z Pack"]);
        assert_eq!(merge_dlc(&mut list, fetched), 0, "fetching again adds nothing");
        assert!(!same_title("", "!!"));
    }

    #[test]
    fn daily_merge_keeps_the_larger_value_per_cell() {
        let mk = |d: &str, g: &str, s: u64| -> Daily { [(d.to_string(), [(g.to_string(), s)].into())].into() };
        let m = merge_daily(&mk("2026-01-01", "a", 100), &mk("2026-01-01", "a", 300));
        assert_eq!(m["2026-01-01"]["a"], 300);
        let m = merge_daily(&m, &mk("2026-01-02", "b", 5));
        assert_eq!(m.len(), 2);
    }

    #[test]
    fn recent_seconds_sums_devices_and_respects_window() {
        let mut st = State::default();
        st.record_day("g", 600);
        st.daily.entry(day_key(now() - 40 * 86_400)).or_default().insert("g".into(), 9999); // too old
        let mut other = DeviceFile { device: "x".into(), ..Default::default() };
        other.daily.entry(day_key(now() - 86_400)).or_default().insert("g".into(), 400);
        st.devices.insert("x".into(), other);
        assert_eq!(st.recent_seconds("g", 30), 1000);
        assert_eq!(st.recent_seconds("g", 60), 10_999);
    }

    #[test]
    fn natural_sorting() {
        let mut v = vec!["Game 10", "the Settlers II", "Game 2", "Anno 1602", "A Bug's Life", "Zork"];
        v.sort_by_key(|s| sort_key(s));
        assert_eq!(v, ["Anno 1602", "A Bug's Life", "Game 2", "Game 10", "the Settlers II", "Zork"]);
    }

    #[test]
    fn durations() {
        assert_eq!(fmt_duration(0), "never played");
        assert_eq!(fmt_duration(30), "30s");
        assert_eq!(fmt_duration(125 * 60), "2h 05m");
    }

    #[test]
    fn device_names_are_filename_safe() {
        assert_eq!(sanitize_device_name("My PC / Laptop"), "My-PC---Laptop");
        assert_eq!(sanitize_device_name("  "), "my-pc");
    }

    #[test]
    fn steam_playtime_is_not_counted_twice() {
        let mut st = State::default();
        let g = st.games.entry("hl".into()).or_default();
        g.play = PlayStat { seconds: 600, ..Default::default() };
        // no Steam reading: only what CaVault timed
        assert_eq!(st.total_seconds("hl"), 600);
        // Steam says 2h and already contains the 10 minutes CaVault timed
        let g = st.games.get_mut("hl").unwrap();
        g.play.steam_seconds = 7200;
        g.play.steam_base = 600;
        assert_eq!(st.total_seconds("hl"), 7200);
        // 20 more minutes timed by CaVault before Steam wrote its file
        st.games.get_mut("hl").unwrap().play.seconds = 1800;
        assert_eq!(st.total_seconds("hl"), 7200 + 1200);
        // another device read the same account: the account total is not summed, its own new time is
        let mut other = DeviceFile { device: "laptop".into(), ..Default::default() };
        other.play.insert("hl".into(), PlayStat { seconds: 300, steam_seconds: 7500, steam_base: 300, ..Default::default() });
        st.devices.insert("laptop".into(), other);
        assert_eq!(st.total_seconds("hl"), 7500 + 1200);
        // a device without Steam adds all of its own time
        let mut third = DeviceFile { device: "deck".into(), ..Default::default() };
        third.play.insert("hl".into(), PlayStat { seconds: 100, ..Default::default() });
        st.devices.insert("deck".into(), third);
        assert_eq!(st.total_seconds("hl"), 7500 + 1200 + 100);
    }
}
