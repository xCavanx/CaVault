//! Notices library games that were started *outside* CaVault (desktop shortcuts, Steam, another launcher)
//! and counts their playtime too.
//!
//! A background thread looks at the process list every few seconds. A running process belongs to a game if
//!  * its executable path is the game's executable (reliable, used on Windows and for native Linux games), or
//!  * for `.exe` games only: its process name equals the executable's file name (this is how Wine shows Windows
//!    games, and it covers programs whose path cannot be read; names shared by two library games are ignored).
//!    Scripts and native programs are matched by path only - names like `start.sh` are far too generic - or
//!  * it matches the game's "process to watch" name.
//! Games that CaVault launched itself are skipped (they are already being timed). Only names and paths of
//! running processes are read, locally; nothing about them is stored or uploaded except the resulting playtime.

use crate::events::Event;
use crate::launcher::name_matches;
use crate::scanner::path_key;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

#[derive(Clone, Debug)]
pub struct WatchEntry {
    pub id: String,
    pub exe_key: String,
    /// Lower-case executable file name, e.g. "hospital.exe".
    pub file: String,
    /// Lower-case "process to watch" name (may be empty).
    pub track: String,
}

impl WatchEntry {
    pub fn new(id: &str, exe: &Path, track: &str) -> Self {
        WatchEntry {
            id: id.to_string(),
            exe_key: path_key(exe),
            file: exe.file_name().map(|f| f.to_string_lossy().to_lowercase()).unwrap_or_default(),
            track: track.trim().to_lowercase(),
        }
    }
}

#[derive(Default)]
pub struct WatchState {
    pub enabled: bool,
    pub entries: Vec<WatchEntry>,
    /// Games CaVault is already timing itself.
    pub skip: HashSet<String>,
}

pub type Shared = Arc<Mutex<WatchState>>;

/// Which library games does this running process belong to?
pub fn matching_games<'a>(entries: &'a [WatchEntry], ambiguous: &HashSet<String>, name: &str, exe: Option<&Path>) -> Vec<&'a str> {
    let exe_key = exe.map(path_key);
    let lname = name.to_lowercase();
    entries
        .iter()
        .filter(|e| {
            exe_key.as_deref() == Some(e.exe_key.as_str())
                || (e.file.ends_with(".exe") && !ambiguous.contains(&e.file) && name_matches(&lname, &e.file))
                || (!e.track.is_empty() && name_matches(&lname, &e.track))
        })
        .map(|e| e.id.as_str())
        .collect()
}

fn ambiguous_names(entries: &[WatchEntry]) -> HashSet<String> {
    let mut seen: HashMap<&str, usize> = HashMap::new();
    for e in entries {
        *seen.entry(e.file.as_str()).or_default() += 1;
    }
    seen.into_iter().filter(|(_, n)| *n > 1).map(|(f, _)| f.to_string()).collect()
}

struct Active {
    started: Instant,
    last_seen: Instant,
    reported: u64,
    missing: u32,
}

/// `grace` = how many consecutive polls a game may be missing before its session is considered over
/// (launchers restart, games re-exec themselves).
pub fn spawn(shared: Shared, tx: Sender<Event>, ctx: eframe::egui::Context, poll: Duration, grace: u32) {
    std::thread::spawn(move || {
        let Some(mut sys) = System::new().ok() else { return };
        let kind = ProcessRefreshKind::nothing().with_exe(UpdateKind::OnlyIfNotSet);
        let mut active: HashMap<String, Active> = HashMap::new();
        loop {
            std::thread::sleep(poll);
            let (enabled, entries, skip) = {
                let s = shared.lock().unwrap();
                (s.enabled, s.entries.clone(), s.skip.clone())
            };
            let mut present: HashSet<String> = HashSet::new();
            if enabled && !entries.is_empty() {
                let amb = ambiguous_names(&entries);
                sys.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
                for p in sys.processes().values() {
                    for id in matching_games(&entries, &amb, &p.name().to_string_lossy(), p.exe()) {
                        if !skip.contains(id) {
                            present.insert(id.to_string());
                        }
                    }
                }
            }
            let now = Instant::now();
            let mut events = vec![];
            for id in &present {
                match active.get_mut(id) {
                    Some(a) => {
                        a.last_seen = now;
                        a.missing = 0;
                    }
                    None => {
                        active.insert(id.clone(), Active { started: now, last_seen: now, reported: 0, missing: 0 });
                        events.push(Event::ExternalStarted { id: id.clone() });
                    }
                }
            }
            let mut ended = vec![];
            for (id, a) in active.iter_mut() {
                let seen = a.last_seen.duration_since(a.started).as_secs();
                if !present.contains(id) {
                    a.missing += 1;
                }
                if !enabled || a.missing >= grace {
                    events.push(Event::SessionEnded { id: id.clone(), secs: seen.saturating_sub(a.reported), note: None });
                    ended.push(id.clone());
                } else if present.contains(id) && seen.saturating_sub(a.reported) >= 30 {
                    events.push(Event::SessionTick { id: id.clone(), secs: seen - a.reported });
                    a.reported = seen;
                }
            }
            for id in ended {
                active.remove(&id);
            }
            if !events.is_empty() {
                for ev in events {
                    if tx.send(ev).is_err() {
                        return;
                    }
                }
                ctx.request_repaint();
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn entry(id: &str, exe: &str, track: &str) -> WatchEntry {
        WatchEntry::new(id, &PathBuf::from(exe), track)
    }

    #[test]
    fn matching_rules() {
        let entries = vec![
            entry("hospital", "/games/Theme Hospital/HOSPITAL.EXE", ""),
            entry("quake", "/games/Quake/quake.exe", "glquake"),
            entry("a", "/games/A/game.exe", ""),
            entry("b", "/games/B/game.exe", ""),
            entry("script", "/games/S/start.sh", ""),
            entry("native", "/games/N/outsidegame", ""),
        ];
        let amb = ambiguous_names(&entries);
        let m = |name: &str, exe: Option<&str>| matching_games(&entries, &amb, name, exe.map(Path::new));
        // by exact path
        assert_eq!(m("whatever", Some("/games/Quake/quake.exe")), ["quake"]);
        // by process name (how Wine shows .exe games), case-insensitive
        assert_eq!(m("hospital.exe", None), ["hospital"]);
        // by the user's "process to watch"
        assert_eq!(m("glquake", None), ["quake"]);
        // two games sharing "game.exe": the name alone must not guess - only the path can tell them apart
        assert!(m("game.exe", None).is_empty());
        assert_eq!(m("game.exe", Some("/games/B/game.exe")), ["b"]);
        assert!(m("firefox", Some("/usr/bin/firefox")).is_empty());
        // generic script / native names never match by name alone, only by exact path
        assert!(m("start.sh", None).is_empty());
        assert!(m("outsidegame", None).is_empty());
        assert_eq!(m("outsidegame", Some("/games/N/outsidegame")), ["native"]);
    }

    #[cfg(unix)]
    #[test]
    fn detects_a_game_started_outside_cavault() {
        let dir = std::env::temp_dir().join(format!("cavault-watch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("outsidegame");
        std::fs::copy("/bin/sleep", &exe).unwrap();

        let shared: Shared = Arc::new(Mutex::new(WatchState { enabled: true, entries: vec![WatchEntry::new("og", &exe, "")], skip: HashSet::new() }));
        let (tx, rx) = std::sync::mpsc::channel();
        spawn(shared.clone(), tx, eframe::egui::Context::default(), Duration::from_millis(500), 2);

        // started by "the user", not by CaVault
        let mut child = std::process::Command::new(&exe).arg("5").spawn().unwrap();
        let first = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(matches!(first, Event::ExternalStarted { ref id } if id == "og"));
        let _ = child.wait();
        match rx.recv_timeout(Duration::from_secs(10)).unwrap() {
            Event::SessionEnded { id, secs, .. } => {
                assert_eq!(id, "og");
                assert!((3..=6).contains(&secs), "session was {secs}s");
            }
            _ => panic!("expected the session to end"),
        }

        // a game CaVault is timing itself is left alone
        shared.lock().unwrap().skip.insert("og".into());
        let mut child = std::process::Command::new(&exe).arg("3").spawn().unwrap();
        assert!(rx.recv_timeout(Duration::from_secs(4)).is_err(), "must not double-count");
        let _ = child.wait();
        std::fs::remove_dir_all(dir).unwrap();
    }
}
