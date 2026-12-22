//! Finds installed games by walking user-chosen folders.
//!
//! Every direct child of a scan root is treated as one potential game: a folder is a game if it
//! contains a launchable file (`.exe`, `.AppImage`, a `start.sh`...) somewhere below it; a loose
//! executable directly inside a root is a game on its own (this covers CD images that were turned
//! into a single `.exe`). Installers, uninstallers, redistributables and crash reporters are filtered
//! out and the remaining executables are ranked so that the most likely "real" one comes first.

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use walkdir::WalkDir;

#[derive(Default)]
pub struct Progress {
    pub dirs: AtomicUsize,
    pub cancel: AtomicBool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub name: String,
    pub dir: PathBuf,
    /// Best guess first.
    pub exes: Vec<PathBuf>,
}

/// Normalised key used to compare paths ("is this exe already in the library?").
pub fn path_key(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    if cfg!(windows) { s.to_lowercase() } else { s }
}

/// Folders worth suggesting as scan roots on this machine (only ones that exist).
pub fn default_roots() -> Vec<PathBuf> {
    let mut c: Vec<PathBuf> = vec![];
    if cfg!(windows) {
        for d in ["C", "D", "E", "F"] {
            c.push(format!(r"{d}:\Games").into());
            c.push(format!(r"{d}:\GOG Games").into());
        }
        c.push(r"C:\Program Files (x86)\Steam\steamapps\common".into());
        c.push(r"C:\Program Files\Epic Games".into());
        c.push(r"C:\Program Files (x86)\GOG Galaxy\Games".into());
    } else if let Some(home) = directories::UserDirs::new().map(|u| u.home_dir().to_path_buf()) {
        for d in ["Games", "games", "GOG Games", ".local/share/Steam/steamapps/common", ".wine/drive_c/Games"] {
            c.push(home.join(d));
        }
        c.push(home.join(".wine/drive_c/Program Files (x86)"));
        c.push(home.join(".wine/drive_c/Program Files"));
    }
    c.into_iter().filter(|p| p.is_dir()).collect()
}

const NOISE: &[&str] = &[
    "unins", "uninst", "setup", "install", "vcredist", "vc_redist", "dxsetup", "dxwebsetup", "dotnet",
    "oalinst", "crash", "updater", "redist", "physx", "autorun", "readme",
];
const DEPRIORITISED: &[&str] = &["config", "configure", "settings", "editor", "server", "benchmark", "tool", "launcher"];
const START_SCRIPTS: &[&str] = &["start", "launch", "run", "play"];

fn is_launchable(p: &Path) -> bool {
    let ext = p.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some("exe") | Some("appimage") => true,
        Some("sh") => {
            let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
            START_SCRIPTS.contains(&stem.as_str())
        }
        _ => false,
    }
}

fn is_noise(p: &Path) -> bool {
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
    NOISE.iter().any(|n| stem.contains(n))
}

pub fn skip_dir(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.starts_with('.')
        || n.starts_with("microsoft")
        || n.starts_with("windows")
        || n.starts_with("common files")
        || n.starts_with("$")
        || matches!(
            n.as_str(),
            "system32" | "syswow64" | "system volume information" | "internet explorer" | "redist"
                | "_commonredist" | "directx" | "vcredist" | "dotnet" | "node_modules" | "crashes" | "logs"
                | "__macosx" | "installer" | "uninstall"
        )
}

fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect()
}

/// "Half_Life_v1.1" -> "Half Life"
pub fn clean_name(raw: &str) -> String {
    let mut s = raw.replace('_', " ");
    if !s.contains(' ') {
        s = s.replace('.', " ");
    }
    let mut words: Vec<&str> = s.split_whitespace().collect();
    if words.len() > 1 {
        if let Some(last) = words.last() {
            let l = last.to_ascii_lowercase();
            let is_version = l.len() <= 8 && l.starts_with('v') && l[1..].chars().next().is_some_and(|c| c.is_ascii_digit());
            if is_version {
                words.pop();
            }
        }
    }
    let out = words.join(" ");
    if out.is_empty() { raw.to_string() } else { out }
}

fn score(exe: &Path, dir: &Path, size: u64) -> i64 {
    let stem = norm(exe.file_stem().and_then(|s| s.to_str()).unwrap_or(""));
    let dname = norm(dir.file_name().and_then(|s| s.to_str()).unwrap_or(""));
    let depth = exe.strip_prefix(dir).map(|r| r.components().count().saturating_sub(1)).unwrap_or(0);
    let mut s = 0i64;
    if !stem.is_empty() && stem == dname {
        s += 100;
    } else if stem.len() >= 3 && dname.len() >= 3 && (dname.contains(&stem) || stem.contains(&dname)) {
        s += 40;
    }
    s -= 8 * depth as i64;
    s += (size >> 20).min(20) as i64;
    let lower = exe.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
    if DEPRIORITISED.iter().any(|d| lower.contains(d)) {
        s -= 25;
    }
    s
}

fn scan_game_dir(
    dir: &Path,
    depth: u8,
    known: &HashSet<String>,
    ignored: &BTreeSet<String>,
    prog: &Progress,
) -> Option<Candidate> {
    let mut found: Vec<(i64, PathBuf)> = vec![];
    let walker = WalkDir::new(dir)
        .max_depth(depth.max(1) as usize)
        .follow_links(false)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|e| e.depth() == 0 || !(e.file_type().is_dir() && skip_dir(&e.file_name().to_string_lossy())));
    for entry in walker.flatten() {
        if prog.cancel.load(Ordering::Relaxed) {
            return None;
        }
        if entry.file_type().is_dir() {
            prog.dirs.fetch_add(1, Ordering::Relaxed);
            continue;
        }
        let p = entry.path();
        if !is_launchable(p) || is_noise(p) {
            continue;
        }
        let key = path_key(p);
        if known.contains(&key) {
            return None; // the folder is already in the library
        }
        if ignored.contains(&key) {
            continue;
        }
        let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
        found.push((score(p, dir, size), p.to_path_buf()));
    }
    if found.is_empty() {
        return None;
    }
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let name = clean_name(&dir.file_name()?.to_string_lossy());
    Some(Candidate { name, dir: dir.to_path_buf(), exes: found.into_iter().map(|(_, p)| p).collect() })
}

/// Look for the game executable inside one folder (used to find what an installer just added).
pub fn scan_one(dir: &Path, depth: u8) -> Option<Candidate> {
    scan_game_dir(dir, depth, &HashSet::new(), &BTreeSet::new(), &Progress::default())
}

pub fn scan(
    roots: &[PathBuf],
    depth: u8,
    known: &HashSet<String>,
    ignored: &BTreeSet<String>,
    prog: &Progress,
) -> Vec<Candidate> {
    let mut out = vec![];
    for root in roots {
        let Ok(rd) = std::fs::read_dir(root) else { continue };
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            if prog.cancel.load(Ordering::Relaxed) {
                return out;
            }
            let p = e.path();
            let fname = e.file_name().to_string_lossy().to_string();
            if p.is_dir() {
                if skip_dir(&fname) {
                    continue;
                }
                prog.dirs.fetch_add(1, Ordering::Relaxed);
                if let Some(c) = scan_game_dir(&p, depth, known, ignored, prog) {
                    out.push(c);
                }
            } else if is_launchable(&p) && !is_noise(&p) {
                let key = path_key(&p);
                if known.contains(&key) || ignored.contains(&key) {
                    continue;
                }
                let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or(fname);
                out.push(Candidate { name: clean_name(&stem), dir: root.clone(), exes: vec![p] });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn touch(p: &Path, bytes: usize) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, vec![0u8; bytes]).unwrap();
    }

    fn tree(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cavault-scan-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn finds_games_and_ranks_the_real_exe_first() {
        let root = tree("rank");
        touch(&root.join("Theme Hospital/HOSPITAL.EXE"), 4_000_000);
        touch(&root.join("Theme Hospital/setup.exe"), 9_000_000);
        touch(&root.join("Theme Hospital/unins000.exe"), 100);
        touch(&root.join("Theme Hospital/Config.exe"), 2_000_000);
        touch(&root.join("Theme Hospital/DirectX/dxsetup.exe"), 100);
        touch(&root.join("Quake_v1.08/bin/quake.exe"), 10);
        touch(&root.join("Quake_v1.08/bin/glquake.exe"), 5_000_000);
        touch(&root.join("Quake_v1.08/id1/pak0.pak"), 10);
        touch(&root.join("Empty Folder/readme.txt"), 10);
        touch(&root.join("Loose Game.exe"), 10);
        touch(&root.join("notes.txt"), 10);

        let found = scan(&[root.clone()], 3, &HashSet::new(), &BTreeSet::new(), &Progress::default());
        let names: Vec<_> = found.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["Loose Game", "Quake", "Theme Hospital"]);

        let th = found.iter().find(|c| c.name == "Theme Hospital").unwrap();
        assert!(th.exes[0].ends_with("HOSPITAL.EXE") || th.exes[0].to_string_lossy().to_lowercase().ends_with("hospital.exe"));
        assert!(th.exes.iter().all(|e| !e.to_string_lossy().contains("setup") && !e.to_string_lossy().contains("unins")));
        assert!(th.exes.last().unwrap().ends_with("Config.exe"), "config tools sink to the bottom");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn known_and_ignored_are_not_suggested_again() {
        let root = tree("known");
        touch(&root.join("A/a.exe"), 10);
        touch(&root.join("B/b.exe"), 10);
        touch(&root.join("C/c.exe"), 10);
        let mut known = HashSet::new();
        known.insert(path_key(&root.join("A/a.exe")));
        let mut ignored = BTreeSet::new();
        ignored.insert(path_key(&root.join("B/b.exe")));
        let found = scan(&[root.clone()], 3, &known, &ignored, &Progress::default());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "C");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn depth_limit_is_respected() {
        let root = tree("depth");
        touch(&root.join("G/a/b/c/deep.exe"), 10);
        assert!(scan(&[root.clone()], 2, &HashSet::new(), &BTreeSet::new(), &Progress::default()).is_empty());
        assert_eq!(scan(&[root.clone()], 5, &HashSet::new(), &BTreeSet::new(), &Progress::default()).len(), 1);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn name_cleaning() {
        assert_eq!(clean_name("Half_Life_v1.1"), "Half Life");
        assert_eq!(clean_name("Mr. Driller"), "Mr. Driller");
        assert_eq!(clean_name("Doom.II"), "Doom II");
        assert_eq!(clean_name("v2"), "v2");
    }
}
