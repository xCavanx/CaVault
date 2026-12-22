//! Export, import and automatic safety copies of the library.
//!
//! * **Export JSON** - everything needed to rebuild the library (details, wishlist, playtime history, local paths).
//!   Secrets (GitHub token, RAWG key) are never written.
//! * **Export CSV** - a plain table of the library for spreadsheets.
//! * **Import** - *merges* a backup into the current library, newest edit wins per game; it never deletes anything.
//! * **Automatic copies** - `state.json` is copied into `backups/` once a day, keeping the newest 7.

use crate::model::*;
use crate::sync;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const FORMAT: &str = "cavault-backup";

#[derive(Serialize, Deserialize)]
#[serde(default)]
pub struct Backup {
    pub format: String,
    pub version: u32,
    pub exported_at: i64,
    pub device: String,
    pub games: BTreeMap<String, Game>,
    pub wishlist: BTreeMap<String, WishItem>,
    pub daily: Daily,
    pub sessions: Vec<SessionRec>,
    pub devices: BTreeMap<String, DeviceFile>,
    pub ignored: BTreeSet<String>,
}

impl Default for Backup {
    fn default() -> Self {
        Backup {
            format: FORMAT.into(),
            version: 1,
            exported_at: 0,
            device: String::new(),
            games: BTreeMap::new(),
            wishlist: BTreeMap::new(),
            daily: Daily::new(),
            sessions: vec![],
            devices: BTreeMap::new(),
            ignored: BTreeSet::new(),
        }
    }
}

pub fn export_json(st: &State) -> String {
    let b = Backup {
        exported_at: now(),
        device: st.settings.device_name.clone(),
        games: st.games.iter().filter(|(_, g)| !g.meta.deleted).map(|(k, g)| (k.clone(), g.clone())).collect(),
        wishlist: st.wishlist.iter().filter(|(_, w)| !w.deleted).map(|(k, w)| (k.clone(), w.clone())).collect(),
        daily: st.daily.clone(),
        sessions: st.sessions.clone(),
        devices: st.devices.clone(),
        ignored: st.ignored.clone(),
        ..Default::default()
    };
    serde_json::to_string_pretty(&b).unwrap_or_default()
}

fn csv_field(s: &str) -> String {
    // quote when needed; also neutralise spreadsheet formula injection ("=cmd|...")
    let s = if s.starts_with(['=', '+', '-', '@']) { format!("'{s}") } else { s.to_string() };
    if s.contains([',', '"', '\n', '\r']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s }
}

pub fn export_csv(st: &State) -> String {
    let mut out = String::from("Name,Status,Favourite,Tags,Genres,Year,Developer,Total hours,Launches,Last played,Installed here,Installed on,DLC owned,Notes\n");
    let mut ids: Vec<&String> = st.games.iter().filter(|(_, g)| !g.meta.deleted).map(|(k, _)| k).collect();
    ids.sort_by_cached_key(|id| sort_key(&st.games[*id].meta.name));
    for id in ids {
        let g = &st.games[id];
        let last = st.last_played(id).map(|t| day_key(t)).unwrap_or_default();
        let row = [
            csv_field(&g.meta.name),
            g.meta.status.label().to_string(),
            if g.meta.favourite { "yes" } else { "" }.to_string(),
            csv_field(&g.meta.tags.join("; ")),
            csv_field(&g.meta.genres.join("; ")),
            g.meta.year.map(|y| y.to_string()).unwrap_or_default(),
            csv_field(&g.meta.developer),
            format!("{:.1}", st.total_seconds(id) as f64 / 3600.0),
            st.total_launches(id).to_string(),
            last,
            if g.local.exe.is_some() { "yes" } else { "" }.to_string(),
            csv_field(&st.installed_elsewhere(id).join("; ")),
            if g.meta.dlc.is_empty() { String::new() } else { format!("{}/{}", g.meta.dlc.iter().filter(|d| d.owned).count(), g.meta.dlc.len()) },
            csv_field(&g.meta.notes),
        ];
        out.push_str(&row.join(","));
        out.push('\n');
    }
    out
}

#[derive(Debug, Default, PartialEq)]
pub struct ImportSummary {
    pub games_added: usize,
    pub games_updated: usize,
    pub wishlist_added: usize,
}

pub fn parse(json: &str) -> Result<Backup, String> {
    let b: Backup = serde_json::from_str(json).map_err(|e| format!("not a CaVault backup ({e})"))?;
    if b.format != FORMAT && b.format != "gamelib-backup" {
        return Err("this file is not a CaVault backup".into());
    }
    if b.version > 1 {
        return Err("this backup was made by a newer CaVault - please update first".into());
    }
    Ok(b)
}

/// Merge a backup into `st`. Details: newest edit wins. Local paths are restored only where this device has none and
/// the file exists here. Playtime is merged only when the backup came from this same device.
pub fn import_merge(st: &mut State, b: Backup) -> ImportSummary {
    let mut sum = ImportSummary::default();
    let before: BTreeSet<String> = st.games.iter().filter(|(_, g)| !g.meta.deleted).map(|(k, _)| k.clone()).collect();
    let before_wish: BTreeSet<String> = st.wishlist.iter().filter(|(_, w)| !w.deleted).map(|(k, _)| k.clone()).collect();
    let incoming = SharedFile {
        version: 1,
        games: b.games.iter().map(|(k, g)| (k.clone(), g.meta.clone())).collect(),
        wishlist: b.wishlist.clone(),
    };
    let merged = sync::merge_shared(&st.shared_snapshot(), &incoming);
    for (id, meta) in merged.games {
        let slot = st.games.entry(id.clone()).or_default();
        if slot.meta != meta {
            slot.meta = meta;
        }
        if let Some(bg) = b.games.get(&id) {
            if slot.local.exe.is_none() {
                if let Some(exe) = bg.local.exe.as_ref().filter(|e| Path::new(e).exists()) {
                    slot.local = bg.local.clone();
                    slot.local.exe = Some(exe.clone());
                }
            }
            if b.device == st.settings.device_name {
                slot.play = sync::merge_play(&slot.play, &bg.play);
            }
        }
    }
    st.wishlist = merged.wishlist;
    if b.device == st.settings.device_name {
        st.daily = merge_daily(&st.daily, &b.daily);
        let known: BTreeSet<(String, i64)> = st.sessions.iter().map(|s| (s.id.clone(), s.start)).collect();
        st.sessions.extend(b.sessions.into_iter().filter(|s| !known.contains(&(s.id.clone(), s.start))));
        st.sessions.sort_by_key(|s| s.start);
    }
    st.ignored.extend(b.ignored);
    for (id, g) in &st.games {
        if g.meta.deleted {
            continue;
        }
        if before.contains(id) { sum.games_updated += 1 } else { sum.games_added += 1 }
    }
    sum.games_updated = sum.games_updated.min(before.len());
    sum.wishlist_added = st.wishlist.iter().filter(|(k, w)| !w.deleted && !before_wish.contains(*k)).count();
    sum
}

/// Copy `state.json` to `backups/state-YYYY-MM-DD.json` (once a day) and keep the newest `keep` copies.
pub fn auto_backup(data_dir: &Path, keep: usize) {
    let src = crate::store::state_path(data_dir);
    if !src.exists() {
        return;
    }
    let dir = data_dir.join("backups");
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let today = dir.join(format!("state-{}.json", day_key(now())));
    if !today.exists() {
        let _ = std::fs::copy(&src, &today);
    }
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("state-"))
        .map(|e| e.path())
        .collect();
    files.sort();
    let excess = files.len().saturating_sub(keep);
    for old in files.into_iter().take(excess) {
        let _ = std::fs::remove_file(old);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> State {
        let mut st = State::default();
        st.settings.device_name = "pc".into();
        st.settings.github.token = "SECRET-TOKEN".into();
        st.settings.rawg_key = "SECRET-KEY".into();
        let g = st.games.entry("doom".into()).or_default();
        g.meta = GameMeta { name: "Doom, \"the\" =1+1".into(), tags: vec!["fps".into(), "co-op".into()], updated_at: 100, ..Default::default() };
        g.play = PlayStat { seconds: 7200, launches: 3, last_played: Some(now()), ..Default::default() };
        st.record_day("doom", 600);
        st.wishlist.insert("hl".into(), WishItem { title: "Half-Life".into(), updated_at: 100, ..Default::default() });
        st
    }

    #[test]
    fn json_export_has_no_secrets_and_roundtrips() {
        let st = sample();
        let json = export_json(&st);
        assert!(!json.contains("SECRET"));
        let b = parse(&json).unwrap();
        assert_eq!(b.games["doom"].meta.tags, ["fps", "co-op"]);

        let mut fresh = State::default();
        fresh.settings.device_name = "pc".into();
        let sum = import_merge(&mut fresh, b);
        assert_eq!(sum, ImportSummary { games_added: 1, games_updated: 0, wishlist_added: 1 });
        assert_eq!(fresh.games["doom"].play.seconds, 7200, "same device: playtime restored");
        assert_eq!(fresh.recent_seconds("doom", 7), 600);
    }

    #[test]
    fn import_merges_by_newest_edit_and_ignores_foreign_playtime() {
        let backup = parse(&export_json(&sample())).unwrap();
        let mut other = State::default();
        other.settings.device_name = "laptop".into();
        let g = other.games.entry("doom".into()).or_default();
        g.meta = GameMeta { name: "Doom (newer edit)".into(), updated_at: 500, ..Default::default() };
        import_merge(&mut other, backup);
        assert_eq!(other.games["doom"].meta.name, "Doom (newer edit)", "newer local edit survives");
        assert_eq!(other.games["doom"].play.seconds, 0, "another device's playtime is not mixed into this one");
    }

    #[test]
    fn csv_is_quoted_and_formula_safe() {
        let csv = export_csv(&sample());
        let row = csv.lines().nth(1).unwrap();
        assert!(row.starts_with("\"Doom, \"\"the\"\" =1+1\""), "{row}");
        assert!(row.contains("fps; co-op") && row.contains(",2.0,"));
        assert_eq!(csv_field("=cmd()"), "'=cmd()");
        assert!(parse("{\"format\":\"other\"}").is_err());
        assert!(parse("nonsense").is_err());
    }

    #[test]
    fn auto_backup_keeps_only_the_newest() {
        let d = std::env::temp_dir().join(format!("cavault-bk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("backups")).unwrap();
        std::fs::write(d.join("state.json"), "{}").unwrap();
        for i in 1..=9 {
            std::fs::write(d.join(format!("backups/state-2020-01-0{i}.json")), "{}").unwrap();
        }
        auto_backup(&d, 7);
        let names: Vec<_> = std::fs::read_dir(d.join("backups")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_string()).collect();
        assert_eq!(names.len(), 7);
        assert!(names.contains(&format!("state-{}.json", day_key(now()))));
        assert!(!names.contains(&"state-2020-01-01.json".to_string()));
        std::fs::remove_dir_all(d).unwrap();
    }
}
