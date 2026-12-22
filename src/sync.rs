//! Cross-device sync through a GitHub repository (the "contents" REST API - no git binary needed).
//!
//! Repo layout:
//! ```text
//! shared.json              library metadata + wishlist, merged last-writer-wins per item
//! devices/<device>.json    playtime + installed list of ONE device, only ever written by that device
//! ```
//! Because every device only writes its own `devices/*.json`, playtime can never conflict; totals are the
//! sum over devices. Shared items carry an `updated_at` stamp and deletions are tombstones, so edits and
//! removals made on any device converge everywhere. A sync is: pull everything, merge, push only what changed.

use crate::model::*;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

const TOMBSTONE_KEEP_SECS: i64 = 180 * 86_400;
const FORMAT_VERSION: u32 = 1;

pub trait Remote {
    /// Verify access (repo exists, token may write). Called once per sync.
    fn check(&self) -> Result<(), String> {
        Ok(())
    }
    fn get(&self, path: &str) -> Result<Option<Vec<u8>>, String>;
    fn put(&self, path: &str, data: &[u8], message: &str) -> Result<(), String>;
    /// File names (not paths) inside a directory; an absent directory is an empty list.
    fn list(&self, dir: &str) -> Result<Vec<String>, String>;
}

pub struct SyncInput {
    pub device: String,
    pub shared: SharedFile,
    pub own: DeviceFile,
}

#[derive(Debug, Clone)]
pub struct SyncResult {
    pub shared: SharedFile,
    pub own_play: BTreeMap<String, PlayStat>,
    pub own_daily: Daily,
    /// Other devices only (never this one).
    pub devices: BTreeMap<String, DeviceFile>,
    pub files_written: usize,
    pub at: i64,
}

// ------------------------------------------------------------------- merging

/// Last-writer-wins per key; identical stamps resolve deterministically so every device picks the same one.
fn merge_map<T: Stamped + Clone + Serialize>(a: &BTreeMap<String, T>, b: &BTreeMap<String, T>, cutoff: i64) -> BTreeMap<String, T> {
    let mut out = BTreeMap::new();
    for key in a.keys().chain(b.keys()) {
        if out.contains_key(key) {
            continue;
        }
        let winner = match (a.get(key), b.get(key)) {
            (Some(x), Some(y)) => {
                if x.stamp() != y.stamp() {
                    if x.stamp() > y.stamp() { x } else { y }
                } else {
                    let (sx, sy) = (serde_json::to_string(x).unwrap_or_default(), serde_json::to_string(y).unwrap_or_default());
                    if sx >= sy { x } else { y }
                }
            }
            (Some(x), None) => x,
            (None, Some(y)) => y,
            (None, None) => continue,
        };
        // Old tombstones have long since reached every device; drop them.
        if winner.is_deleted() && winner.stamp() < cutoff {
            continue;
        }
        out.insert(key.clone(), winner.clone());
    }
    out
}

pub fn merge_shared(a: &SharedFile, b: &SharedFile) -> SharedFile {
    let cutoff = now() - TOMBSTONE_KEEP_SECS;
    SharedFile {
        version: FORMAT_VERSION,
        games: merge_map(&a.games, &b.games, cutoff),
        wishlist: merge_map(&a.wishlist, &b.wishlist, cutoff),
    }
}

/// Playtime only ever grows, so the larger value is the newer one.
pub fn merge_play(a: &PlayStat, b: &PlayStat) -> PlayStat {
    PlayStat {
        seconds: a.seconds.max(b.seconds),
        launches: a.launches.max(b.launches),
        last_played: a.last_played.max(b.last_played),
        steam_seconds: a.steam_seconds.max(b.steam_seconds),
        steam_base: a.steam_base.max(b.steam_base),
    }
}

fn merge_play_maps(a: &BTreeMap<String, PlayStat>, b: &BTreeMap<String, PlayStat>) -> BTreeMap<String, PlayStat> {
    let mut out = a.clone();
    for (k, v) in b {
        out.entry(k.clone()).and_modify(|e| *e = merge_play(e, v)).or_insert_with(|| v.clone());
    }
    out
}

// ---------------------------------------------------------------------- sync

fn parse<T: serde::de::DeserializeOwned>(path: &str, bytes: &[u8]) -> Result<T, String> {
    serde_json::from_slice(bytes).map_err(|e| format!("{path} in the repo is not valid ({e})"))
}

fn to_json<T: Serialize>(v: &T) -> Vec<u8> {
    let mut b = serde_json::to_vec_pretty(v).unwrap_or_default();
    b.push(b'\n');
    b
}

fn safe_device(name: &str) -> String {
    sanitize_device_name(name)
}

pub fn sync(remote: &dyn Remote, input: SyncInput) -> Result<SyncResult, String> {
    remote.check()?;
    let device = safe_device(&input.device);
    let mut written = 0;
    let msg = format!("CaVault sync from {device}");

    // 1. shared metadata + wishlist
    let remote_shared: SharedFile = match remote.get("shared.json")? {
        Some(b) => parse("shared.json", &b)?,
        None => SharedFile::default(),
    };
    if remote_shared.version > FORMAT_VERSION {
        return Err("The repo was written by a newer CaVault version - please update this app.".into());
    }
    let merged = merge_shared(&input.shared, &remote_shared);
    if merged != remote_shared {
        remote.put("shared.json", &to_json(&merged), &msg)?;
        written += 1;
    }

    // 2. this device's own file (never let our playtime go backwards, e.g. after a reinstall)
    let own_path = format!("devices/{device}.json");
    let remote_own: DeviceFile = match remote.get(&own_path)? {
        Some(b) => parse(&own_path, &b)?,
        None => DeviceFile::default(),
    };
    let own_play = merge_play_maps(&input.own.play, &remote_own.play);
    let own = DeviceFile {
        version: FORMAT_VERSION,
        device: device.clone(),
        os: input.own.os.clone(),
        updated_at: now(),
        play: own_play.clone(),
        daily: merge_daily(&input.own.daily, &remote_own.daily),
        installed: input.own.installed.clone(),
    };
    if own.play != remote_own.play || own.daily != remote_own.daily || own.installed != remote_own.installed || own.os != remote_own.os {
        remote.put(&own_path, &to_json(&own), &msg)?;
        written += 1;
    }

    // 3. everyone else
    let mut devices = BTreeMap::new();
    for file in remote.list("devices")? {
        let Some(stem) = file.strip_suffix(".json") else { continue };
        if stem == device {
            continue;
        }
        let path = format!("devices/{file}");
        if let Some(bytes) = remote.get(&path)? {
            // A broken file from another device must not block syncing everything else.
            if let Ok(mut d) = serde_json::from_slice::<DeviceFile>(&bytes) {
                d.device = stem.to_string();
                devices.insert(stem.to_string(), d);
            }
        }
    }

    Ok(SyncResult { shared: merged, own_play, own_daily: own.daily.clone(), devices, files_written: written, at: now() })
}

/// Fold a finished sync into the live state. Edits made while the sync was running are kept because
/// the merge is by timestamp again.
pub fn apply(state: &mut State, res: SyncResult) {
    let merged = merge_shared(&state.shared_snapshot(), &res.shared);
    state.games.retain(|id, _| merged.games.contains_key(id));
    // removals made on any device stay removed here too (this record outlives the tombstone)
    for (id, meta) in &merged.games {
        if meta.deleted {
            state.removed.entry(id.clone()).or_insert_with(|| RemovedGame { name: meta.name.clone(), exes: vec![], at: meta.updated_at });
        } else {
            state.unmark_removed(id);
        }
    }
    for (id, meta) in merged.games {
        state.games.entry(id).or_default().meta = meta;
    }
    state.wishlist = merged.wishlist;
    for (id, stat) in res.own_play {
        if let Some(g) = state.games.get_mut(&id) {
            g.play = merge_play(&g.play, &stat);
        }
    }
    state.daily = merge_daily(&state.daily, &res.own_daily);
    state.devices = res.devices;
    state.devices.remove(&state.settings.device_name);
    state.last_sync = Some(res.at);
}

// ------------------------------------------------------------------- GitHub

/// CAVAULT_GITHUB_API lets GitHub Enterprise Server users (https://HOST/api/v3) point CaVault at their server.
pub fn api_base() -> String {
    let base = crate::net::env_any(&["CAVAULT_GITHUB_API", "GAMELIB_GITHUB_API"]).filter(|b| b.starts_with("http")).unwrap_or_else(|| "https://api.github.com".into());
    base.trim_end_matches('/').to_string()
}

pub struct GitHub {
    agent: ureq::Agent,
    base: String,
    repo: String,
    branch: String,
    token: String,
    shas: Mutex<HashMap<String, String>>,
}

impl GitHub {
    pub fn new(s: &GithubSettings) -> Self {
        Self::with_agent(s, api_base(), crate::net::agent(false))
    }

    fn with_agent(s: &GithubSettings, base: String, agent: ureq::Agent) -> Self {
        GitHub {
            agent,
            base,
            repo: s.repo.trim().trim_matches('/').to_string(),
            branch: if s.branch.trim().is_empty() { "main".into() } else { s.branch.trim().into() },
            token: s.token.trim().to_string(),
            shas: Mutex::new(HashMap::new()),
        }
    }

    fn url(&self, path: &str) -> String {
        if path.is_empty() {
            format!("{}/repos/{}", self.base, self.repo)
        } else {
            format!("{}/repos/{}/contents/{path}", self.base, self.repo)
        }
    }

    fn describe(&self, status: u16, body: &str) -> String {
        let msg = serde_json::from_str::<serde_json::Value>(body)
            .ok()
            .and_then(|v| v.get("message").and_then(|m| m.as_str().map(String::from)))
            .unwrap_or_default();
        let hint = match status {
            401 => " - the token is invalid or expired",
            403 => " - the token lacks permission, or GitHub is rate-limiting you",
            404 => " - repository or branch not found, or the token cannot see it",
            _ => "",
        };
        format!("GitHub returned {status}{hint}{}", if msg.is_empty() { String::new() } else { format!(" ({msg})") })
    }

    fn call_get(&self, path: &str) -> Result<(u16, String), String> {
        let mut req = self
            .agent
            .get(&self.url(path))
            .header("Authorization", format!("Bearer {}", self.token))
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28");
        if !path.is_empty() {
            req = req.query("ref", &self.branch);
        }
        let mut resp = req.call().map_err(|e| format!("Could not reach GitHub: {e}"))?;
        let status = resp.status().as_u16();
        let body = resp.body_mut().read_to_string().map_err(|e| e.to_string())?;
        Ok((status, body))
    }

    /// Returns (content, sha) for a file, or None if it does not exist.
    fn fetch(&self, path: &str) -> Result<Option<(Vec<u8>, String)>, String> {
        let (status, body) = self.call_get(path)?;
        match status {
            200 => {
                let v: serde_json::Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
                let sha = v["sha"].as_str().unwrap_or_default().to_string();
                if v["encoding"].as_str() != Some("base64") {
                    return Err(format!("{path} is larger than 1 MB, which the GitHub contents API cannot read"));
                }
                let clean: String = v["content"].as_str().unwrap_or_default().split_whitespace().collect();
                let bytes = B64.decode(clean).map_err(|e| format!("{path}: bad base64 ({e})"))?;
                self.shas.lock().unwrap().insert(path.to_string(), sha.clone());
                Ok(Some((bytes, sha)))
            }
            404 => {
                // remember that it is absent, so the following create needs no extra lookup
                self.shas.lock().unwrap().insert(path.to_string(), String::new());
                Ok(None)
            }
            s => Err(self.describe(s, &body)),
        }
    }

    fn put_once(&self, path: &str, data: &[u8], message: &str, sha: Option<String>) -> Result<(u16, String), String> {
        let mut body = serde_json::json!({
            "message": message,
            "content": B64.encode(data),
            "branch": self.branch,
        });
        if let Some(sha) = sha {
            body["sha"] = sha.into();
        }
        let mut resp = self
            .agent
            .put(&self.url(path))
            .header("Authorization", format!("Bearer {}", self.token))
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .content_type("application/json")
            .send(body.to_string())
            .map_err(|e| format!("Could not reach GitHub: {e}"))?;
        let status = resp.status().as_u16();
        let text = resp.body_mut().read_to_string().unwrap_or_default();
        if (200..300).contains(&status)
            && let Ok(v) = serde_json::from_str::<serde_json::Value>(&text)
            && let Some(sha) = v["content"]["sha"].as_str()
        {
            self.shas.lock().unwrap().insert(path.to_string(), sha.to_string());
        }
        Ok((status, text))
    }
}

impl Remote for GitHub {
    fn check(&self) -> Result<(), String> {
        let (status, body) = self.call_get("")?;
        if status != 200 {
            return Err(self.describe(status, &body));
        }
        let v: serde_json::Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
        if v["permissions"]["push"].as_bool() == Some(false) {
            return Err("The token can read this repository but not write to it (needs Contents: Read and write).".into());
        }
        Ok(())
    }

    fn get(&self, path: &str) -> Result<Option<Vec<u8>>, String> {
        Ok(self.fetch(path)?.map(|(b, _)| b))
    }

    fn put(&self, path: &str, data: &[u8], message: &str) -> Result<(), String> {
        let known = self.shas.lock().unwrap().get(path).cloned();
        let mut sha = match known {
            Some(s) if s.is_empty() => None, // known to be absent
            Some(s) => Some(s),
            None => self.fetch(path)?.map(|(_, s)| s),
        };
        for attempt in 0..2 {
            let (status, body) = self.put_once(path, data, message, sha.clone())?;
            match status {
                200 | 201 => return Ok(()),
                // our sha was stale (someone else wrote in between): re-read it once and retry
                409 | 422 if attempt == 0 => sha = self.fetch(path)?.map(|(_, s)| s),
                s => return Err(self.describe(s, &body)),
            }
        }
        Err("GitHub kept rejecting the update (conflict) - try syncing again".into())
    }

    fn list(&self, dir: &str) -> Result<Vec<String>, String> {
        let (status, body) = self.call_get(dir)?;
        match status {
            200 => {
                let v: serde_json::Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
                Ok(v.as_array()
                    .into_iter()
                    .flatten()
                    .filter(|e| e["type"].as_str() == Some("file"))
                    .filter_map(|e| e["name"].as_str().map(String::from))
                    .collect())
            }
            404 => Ok(vec![]),
            s => Err(self.describe(s, &body)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Mem {
        files: RefCell<BTreeMap<String, Vec<u8>>>,
        puts: RefCell<usize>,
    }

    impl Remote for Mem {
        fn get(&self, path: &str) -> Result<Option<Vec<u8>>, String> {
            Ok(self.files.borrow().get(path).cloned())
        }
        fn put(&self, path: &str, data: &[u8], _: &str) -> Result<(), String> {
            *self.puts.borrow_mut() += 1;
            self.files.borrow_mut().insert(path.into(), data.to_vec());
            Ok(())
        }
        fn list(&self, dir: &str) -> Result<Vec<String>, String> {
            let prefix = format!("{dir}/");
            Ok(self.files.borrow().keys().filter_map(|k| k.strip_prefix(&prefix).map(String::from)).collect())
        }
    }

    /// A simulated machine: a State plus the glue that the real app does around `sync`.
    struct Dev(State);

    impl Dev {
        fn new(name: &str) -> Dev {
            let mut s = State::default();
            s.settings.device_name = name.into();
            Dev(s)
        }
        fn add_game(&mut self, id: &str, name: &str, at: i64) {
            let g = self.0.games.entry(id.into()).or_default();
            g.meta = GameMeta { name: name.into(), updated_at: at, ..Default::default() };
            g.local.exe = Some(format!("/games/{id}"));
        }
        fn play_or_add(&mut self, id: &str) {
            self.add_game(id, id, 90);
            self.play(id, 600);
        }
        fn play(&mut self, id: &str, secs: u64) {
            let g = self.0.games.get_mut(id).unwrap();
            g.play.seconds += secs;
            g.play.launches += 1;
            g.play.last_played = Some(now());
        }
        fn sync(&mut self, remote: &Mem) -> SyncResult {
            let res = sync(
                remote,
                SyncInput { device: self.0.settings.device_name.clone(), shared: self.0.shared_snapshot(), own: self.0.own_device_file() },
            )
            .unwrap();
            apply(&mut self.0, res.clone());
            res
        }
    }

    #[test]
    fn two_devices_converge_and_playtime_sums() {
        let remote = Mem::default();
        let (mut pc, mut laptop) = (Dev::new("cachy-pc"), Dev::new("win-laptop"));

        pc.add_game("doom", "Doom", 100);
        pc.play("doom", 3600);
        pc.sync(&remote);

        laptop.add_game("doom", "Doom", 100);
        laptop.play("doom", 600);
        laptop.add_game("quake", "Quake", 150);
        laptop.sync(&remote);
        // the laptop sees the PC's time, and a total over both devices
        assert_eq!(laptop.0.total_seconds("doom"), 4200);
        assert_eq!(laptop.0.installed_elsewhere("doom"), ["cachy-pc"]);

        pc.sync(&remote);
        assert_eq!(pc.0.total_seconds("doom"), 4200);
        assert_eq!(pc.0.total_launches("doom"), 2);
        // quake arrived on the PC as a known-but-not-installed game
        let q = &pc.0.games["quake"];
        assert_eq!(q.meta.name, "Quake");
        assert!(q.local.exe.is_none());
        assert_eq!(pc.0.installed_elsewhere("quake"), ["win-laptop"]);
        // local paths never leave a machine
        let shared = String::from_utf8(remote.files.borrow()["shared.json"].clone()).unwrap();
        assert!(!shared.contains("/games/"));
    }

    #[test]
    fn newest_edit_wins_and_second_sync_is_a_noop() {
        let remote = Mem::default();
        let (mut a, mut b) = (Dev::new("a"), Dev::new("b"));
        a.add_game("g", "Game", 100);
        a.sync(&remote);
        b.sync(&remote);
        a.0.games.get_mut("g").unwrap().meta.notes = "from a".into();
        a.0.games.get_mut("g").unwrap().meta.updated_at = 200;
        b.0.games.get_mut("g").unwrap().meta.notes = "from b".into();
        b.0.games.get_mut("g").unwrap().meta.updated_at = 300;
        a.sync(&remote);
        b.sync(&remote);
        a.sync(&remote);
        assert_eq!(a.0.games["g"].meta.notes, "from b");
        assert_eq!(b.0.games["g"].meta.notes, "from b");

        let before = *remote.puts.borrow();
        let r = b.sync(&remote);
        a.sync(&remote);
        assert_eq!(r.files_written, 0);
        assert_eq!(*remote.puts.borrow(), before, "no writes when nothing changed");
    }

    #[test]
    fn deletions_propagate_via_tombstones() {
        let remote = Mem::default();
        let t = now();
        let (mut a, mut b) = (Dev::new("a"), Dev::new("b"));
        a.add_game("g", "Game", t);
        a.sync(&remote);
        b.sync(&remote);
        let m = &mut a.0.games.get_mut("g").unwrap().meta;
        m.deleted = true;
        m.updated_at = t + 100;
        a.sync(&remote);
        b.sync(&remote);
        assert!(b.0.games["g"].meta.deleted);
        assert!(b.0.is_removed_title("Game"), "the other device's removal sticks here too");
        // re-adding later (newer stamp) resurrects it everywhere
        b.add_game("g", "Game", t + 200);
        b.sync(&remote);
        a.sync(&remote);
        assert!(!a.0.games["g"].meta.deleted);
        assert!(!a.0.is_removed_title("Game"), "re-adding clears the removed record");
    }

    #[test]
    fn daily_history_syncs_between_devices() {
        let remote = Mem::default();
        let (mut a, mut b) = (Dev::new("a"), Dev::new("b"));
        a.add_game("g", "G", 100);
        a.0.record_day("g", 1800);
        a.sync(&remote);
        b.sync(&remote);
        assert_eq!(b.0.recent_seconds("g", 7), 1800);
        // a second sync does not rewrite files
        assert_eq!(a.sync(&remote).files_written, 0);
        // history is not lost if this device's local data is wiped
        let mut fresh = Dev::new("a");
        fresh.sync(&remote);
        assert_eq!(fresh.0.recent_seconds("g", 7), 1800);
    }

    #[test]
    fn own_playtime_cannot_go_backwards() {
        let remote = Mem::default();
        let mut a = Dev::new("a");
        a.add_game("g", "Game", 100);
        a.play("g", 5000);
        a.sync(&remote);
        // app data lost, device re-registered under the same name
        let mut fresh = Dev::new("a");
        fresh.sync(&remote);
        assert_eq!(fresh.0.games["g"].play.seconds, 5000);
    }

    #[test]
    fn wishlist_merges_and_old_tombstones_are_pruned() {
        let remote = Mem::default();
        let (mut a, mut b) = (Dev::new("a"), Dev::new("b"));
        a.0.wishlist.insert("hl2".into(), WishItem { title: "Half-Life 2".into(), updated_at: 10, ..Default::default() });
        b.0.wishlist.insert("tf".into(), WishItem { title: "Team Fortress".into(), updated_at: 11, ..Default::default() });
        a.sync(&remote);
        b.sync(&remote);
        a.sync(&remote);
        assert_eq!(a.0.wishlist.len(), 2);
        assert_eq!(b.0.wishlist.len(), 2);

        let ancient = WishItem { deleted: true, updated_at: 5, ..Default::default() };
        let mut sf = SharedFile::default();
        sf.wishlist.insert("old".into(), ancient);
        assert!(merge_shared(&sf, &SharedFile::default()).wishlist.is_empty());
    }

    #[test]
    fn newer_format_is_refused_and_broken_peer_file_is_ignored() {
        let remote = Mem::default();
        remote.put("shared.json", br#"{"version": 99}"#, "").unwrap();
        let mut a = Dev::new("a");
        let r = sync(&remote, SyncInput { device: "a".into(), shared: a.0.shared_snapshot(), own: a.0.own_device_file() });
        assert!(r.unwrap_err().contains("newer"));

        let remote = Mem::default();
        remote.put("devices/broken.json", b"{ nope", "").unwrap();
        a.add_game("g", "G", 1);
        let res = a.sync(&remote);
        assert!(res.devices.is_empty());
    }

    // ---- the real HTTP client against a mock of the GitHub contents API

    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex as StdMutex};

    type Files = Arc<StdMutex<BTreeMap<String, (Vec<u8>, String)>>>;

    fn spawn_mock(token: &'static str) -> (String, Files) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let files: Files = Arc::default();
        let f = files.clone();
        std::thread::spawn(move || {
            let counter = Arc::new(StdMutex::new(0u32));
            for stream in listener.incoming().flatten() {
                let (f, counter) = (f.clone(), counter.clone());
                std::thread::spawn(move || mock_handle(stream, token, f, counter));
            }
        });
        (base, files)
    }

    fn mock_handle(mut stream: std::net::TcpStream, token: &str, files: Files, counter: Arc<StdMutex<u32>>) {
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let mut parts = line.split_whitespace();
        let (method, target) = (parts.next().unwrap().to_string(), parts.next().unwrap().to_string());
        let (mut auth, mut len) = (String::new(), 0usize);
        loop {
            let mut h = String::new();
            reader.read_line(&mut h).unwrap();
            if h.trim().is_empty() {
                break;
            }
            let lower = h.to_lowercase();
            if let Some(v) = lower.strip_prefix("authorization:") {
                auth = v.trim().to_string();
            }
            if let Some(v) = lower.strip_prefix("content-length:") {
                len = v.trim().parse().unwrap();
            }
        }
        let mut body = vec![0u8; len];
        reader.read_exact(&mut body).unwrap();
        let path = target.split('?').next().unwrap().to_string();
        let mut reply = |status: u16, json: serde_json::Value| {
            let b = json.to_string();
            let _ = write!(stream, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}", b.len());
        };
        if auth != format!("bearer {}", token.to_lowercase()) {
            return reply(401, serde_json::json!({"message": "Bad credentials"}));
        }
        let Some(rest) = path.strip_prefix("/repos/o/r") else { return reply(404, serde_json::json!({"message":"Not Found"})) };
        if rest.is_empty() {
            return reply(200, serde_json::json!({"permissions": {"push": true}}));
        }
        let key = rest.strip_prefix("/contents/").unwrap().to_string();
        let mut files = files.lock().unwrap();
        match method.as_str() {
            "GET" => {
                if let Some((data, sha)) = files.get(&key) {
                    // real GitHub wraps base64 at 60 columns
                    let b64 = B64.encode(data).as_bytes().chunks(60).map(|c| String::from_utf8_lossy(c).to_string()).collect::<Vec<_>>().join("\n");
                    return reply(200, serde_json::json!({"sha": sha, "encoding": "base64", "content": b64}));
                }
                let prefix = format!("{key}/");
                let list: Vec<_> = files.keys().filter_map(|k| k.strip_prefix(&prefix)).map(|n| serde_json::json!({"name": n, "type": "file"})).collect();
                if list.is_empty() { reply(404, serde_json::json!({"message":"Not Found"})) } else { reply(200, serde_json::Value::Array(list)) }
            }
            "PUT" => {
                let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
                let data = B64.decode(v["content"].as_str().unwrap()).unwrap();
                let given = v["sha"].as_str();
                match (files.get(&key), given) {
                    (Some(_), None) => return reply(422, serde_json::json!({"message": "\"sha\" wasn't supplied."})),
                    (Some((_, cur)), Some(g)) if cur != g => return reply(409, serde_json::json!({"message": "does not match"})),
                    (None, Some(_)) => return reply(422, serde_json::json!({"message": "Invalid request"})),
                    _ => {}
                }
                let existed = files.contains_key(&key);
                let mut c = counter.lock().unwrap();
                *c += 1;
                let sha = format!("sha{}", *c);
                files.insert(key, (data, sha.clone()));
                reply(if existed { 200 } else { 201 }, serde_json::json!({"content": {"sha": sha}}))
            }
            _ => reply(405, serde_json::json!({"message": "no"})),
        }
    }

    fn client(base: &str, token: &str) -> GitHub {
        let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).proxy(None).build().into();
        let s = GithubSettings { repo: "o/r".into(), branch: "main".into(), token: token.into(), auto_sync: true };
        GitHub::with_agent(&s, base.into(), agent)
    }

    #[test]
    fn github_client_end_to_end_over_http() {
        let (base, files) = spawn_mock("tok");
        let (mut pc, mut laptop) = (Dev::new("cachy-pc"), Dev::new("win-laptop"));
        let run = |dev: &mut Dev| {
            let gh = client(&base, "tok");
            let res = sync(&gh, SyncInput { device: dev.0.settings.device_name.clone(), shared: dev.0.shared_snapshot(), own: dev.0.own_device_file() }).unwrap();
            apply(&mut dev.0, res.clone());
            res
        };
        pc.add_game("doom", "Doom \u{1F47E} \"quoted\"", 100); // non-ASCII + quotes survive base64/JSON
        pc.play("doom", 3600);
        assert_eq!(run(&mut pc).files_written, 2);
        laptop.play_or_add("doom");
        laptop.0.wishlist.insert("hl2".into(), WishItem { title: "Half-Life 2".into(), updated_at: 50, ..Default::default() });
        run(&mut laptop);
        run(&mut pc);
        assert_eq!(pc.0.total_seconds("doom"), 3600 + 600);
        assert_eq!(pc.0.games["doom"].meta.name, "Doom \u{1F47E} \"quoted\"");
        assert_eq!(pc.0.wishlist["hl2"].title, "Half-Life 2");
        assert!(files.lock().unwrap().contains_key("devices/cachy-pc.json"));
        assert!(files.lock().unwrap().contains_key("devices/win-laptop.json"));
        // steady state: nothing to upload
        assert_eq!(run(&mut pc).files_written, 0);
        assert_eq!(run(&mut laptop).files_written, 0);
    }

    #[test]
    fn github_client_reports_auth_and_recovers_from_stale_sha() {
        let (base, _files) = spawn_mock("good");
        let err = client(&base, "bad").check().unwrap_err();
        assert!(err.contains("401") && err.contains("Bad credentials"), "{err}");

        let a = client(&base, "good");
        let b = client(&base, "good");
        a.check().unwrap();
        a.put("x.json", b"one", "m").unwrap();
        b.put("x.json", b"two", "m").unwrap(); // b learns the sha itself, then writes
        // a still remembers the old sha -> 409 -> it must refetch and retry once
        a.put("x.json", b"three", "m").unwrap();
        assert_eq!(b.get("x.json").unwrap().unwrap(), b"three");
        assert_eq!(a.get("missing.json").unwrap(), None);
        assert!(a.list("nothing").unwrap().is_empty());
    }

    #[test]
    fn identical_stamps_resolve_the_same_way_on_both_sides() {
        let mk = |n: &str| {
            let mut s = SharedFile::default();
            s.games.insert("g".into(), GameMeta { name: n.into(), updated_at: 7, ..Default::default() });
            s
        };
        assert_eq!(merge_shared(&mk("x"), &mk("y")), merge_shared(&mk("y"), &mk("x")));
    }
}
