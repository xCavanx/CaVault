//! Installing a game from a setup program (for example a FitGirl repack) into its own Wine prefix, then finding what
//! it installed.
//!
//! Setup programs do not say where they put the game, so this takes a snapshot of the folders where games usually
//! land (the prefix's `C:\\Games`, `Program Files`..., and the install folder the user chose) before the setup runs and
//! looks at what is new afterwards.

use crate::events::Event;
use crate::meta::norm_title;
use crate::model::{RunnerKind, WineSetup, slugify};
use crate::scanner::{self, Candidate};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::Duration;

/// A readable game name from a setup file's location: `Ghost.of.Tsushima.DIRECTORS.CUT-FitGirl Repack/setup.exe`
/// -> "Ghost of Tsushima DIRECTORS CUT".
pub fn guess_name(installer: &Path) -> String {
    let generic = |s: &str| {
        let l = s.to_lowercase();
        ["setup", "install", "installer", "fitgirl", "repack", "dodi", "game", "files", "downloads", "desktop"].iter().any(|g| l == *g || l.starts_with("setup") || l.starts_with("install"))
    };
    let stem = installer.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let parent = installer.parent().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let raw = if generic(&stem) && !parent.is_empty() && !generic(&parent) { parent } else { stem };
    clean_release_name(&raw)
}

/// Strip release-group tags, versions and separators from a download folder name.
pub fn clean_release_name(raw: &str) -> String {
    let mut s = raw.to_string();
    // bracketed tags: [FitGirl Repack], (v1.2.3), {x}
    let mut out = String::new();
    let mut depth = 0;
    for c in s.chars() {
        match c {
            '[' | '(' | '{' => depth += 1,
            ']' | ')' | '}' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    s = out;
    for tag in ["-FitGirl Repack", "FitGirl Repack", "-FitGirl", "FitGirl", "-DODI Repack", "DODI Repack", "-GOG", "-CODEX", "-PLAZA", "-RUNE", "-ElAmigos"] {
        if let Some(i) = s.to_lowercase().find(&tag.to_lowercase()) {
            s.truncate(i);
        }
    }
    // Split into words first, so a version like "v1.10.1" is still one token. Titles that use dots as separators
    // ("Ghost.of.Tsushima") are split on the dots.
    let mut words: Vec<String> = if s.contains(' ') || s.contains('_') {
        s.split([' ', '_']).filter(|w| !w.is_empty()).map(String::from).collect()
    } else {
        s.split('.').filter(|w| !w.is_empty()).map(String::from).collect()
    };
    // a trailing version ("v1.2", "1.10.1", "Build 12345") is not part of the name
    let is_version = |w: &str| {
        let l = w.to_lowercase();
        let numeric = |t: &str| !t.is_empty() && t.chars().all(|c| c.is_ascii_digit() || c == '.');
        (l.starts_with('v') && numeric(&l[1..])) || (numeric(&l) && l.contains('.')) || l == "build" || (l.len() >= 5 && l.chars().all(|c| c.is_ascii_digit()))
    };
    while words.len() > 1 && words.last().is_some_and(|w| is_version(w) || matches!(w.to_lowercase().as_str(), "setup" | "installer" | "install")) {
        words.pop();
    }
    let name = words.join(" ");
    let name = name.trim_matches(|c: char| c == '-' || c == ' ').to_string();
    if name.is_empty() { raw.trim().to_string() } else { name }
}

/// How Wine sees a Linux path: `/home/me/Games/x` -> `Z:\home\me\Games\x` (Wine maps the whole disk to drive Z:).
pub fn wine_path(p: &Path) -> String {
    format!("Z:{}", p.to_string_lossy().replace('/', "\\"))
}

/// Where the setup program should put the game: next to the user's other games.
pub fn suggest_install_dir(name: &str, games_root: Option<&Path>) -> PathBuf {
    let base = games_root.map(Path::to_path_buf).or_else(|| directories::UserDirs::new().map(|u| u.home_dir().join("Games"))).unwrap_or_else(|| PathBuf::from("Games"));
    base.join(name.trim().replace(['/', '\\', ':'], " "))
}

pub fn default_prefix(data_dir: &Path, name: &str) -> PathBuf {
    data_dir.join("prefixes").join(slugify(name))
}

/// Folders in which a game may appear: the prefix's `C:\\Games` and `Program Files`, the folder the user was told to
/// install into (and its parent), and the folders the user keeps their games in.
pub fn watched_roots(setup: &WineSetup, install_dir: &Path, library_folders: &[PathBuf]) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = vec![];
    if cfg!(windows) {
        roots.extend(["C:\\Program Files", "C:\\Program Files (x86)", "C:\\Games"].iter().map(PathBuf::from));
    } else {
        let c = Path::new(&setup.prefix).join("drive_c");
        roots.extend([c.clone(), c.join("Games"), c.join("Program Files"), c.join("Program Files (x86)")]);
    }
    if let Some(parent) = install_dir.parent().filter(|p| p.components().count() >= 3) {
        roots.push(parent.to_path_buf());
    }
    roots.extend(library_folders.iter().filter(|p| p.is_dir()).cloned());
    roots.sort();
    roots.dedup();
    roots
}

/// Size and modification time of every program file in the watched roots, so that what an installer adds or
/// replaces can be told apart even when the game folder already existed (an earlier attempt, or created by hand).
pub type ExeSnapshot = std::collections::BTreeMap<PathBuf, (u64, u64)>;

const SNAPSHOT_DEPTH: usize = 5;
const SNAPSHOT_LIMIT: usize = 200_000;

pub fn snapshot_exes(roots: &[PathBuf]) -> ExeSnapshot {
    let mut out = ExeSnapshot::new();
    for root in roots {
        let walker = walkdir::WalkDir::new(root).max_depth(SNAPSHOT_DEPTH).follow_links(false).into_iter().filter_entry(|e| e.depth() == 0 || !(e.file_type().is_dir() && is_system_dir(e.path())));
        for e in walker.flatten() {
            if out.len() >= SNAPSHOT_LIMIT {
                return out;
            }
            if e.file_type().is_file() && e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("exe")) {
                let m = e.metadata().ok();
                let size = m.as_ref().map(|m| m.len()).unwrap_or(0);
                let mtime = m.and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
                out.insert(e.into_path(), (size, mtime));
            }
        }
    }
    out
}

/// Folders that exist in every fresh Wine prefix or Windows install and are never the game.
fn is_system_dir(p: &Path) -> bool {
    let n = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    scanner::skip_dir(&n)
        || n.starts_with("program files")
        || matches!(
            n.as_str(),
            "users" | "programdata" | "windows nt" | "windows media player" | "windows photo viewer" | "windows defender" | "windows mail" | "wine"
                | "msbuild" | "reference assemblies" | "windowsapps" | "modifiablewindowsapps" | "uninstall information" | "dosdevices"
        )
}

/// What the setup program added: the game folders (directly inside a watched root) that contain a new or changed
/// program, each with its executables ranked by the scanner.
pub fn new_games(before: &ExeSnapshot, roots: &[PathBuf]) -> Vec<Candidate> {
    let after = snapshot_exes(roots);
    let mut groups: BTreeSet<PathBuf> = BTreeSet::new();
    for (file, stamp) in &after {
        if before.get(file) == Some(stamp) {
            continue;
        }
        // the game folder is the first folder below the deepest watched root that holds the file
        let Some(root) = roots.iter().filter(|r| file.starts_with(r)).max_by_key(|r| r.components().count()) else { continue };
        let Some(first) = file.strip_prefix(root).ok().and_then(|rel| rel.components().next()) else { continue };
        let group = root.join(first.as_os_str());
        if group.is_dir() && !roots.contains(&group) && !is_system_dir(&group) {
            groups.insert(group);
        }
    }
    groups.into_iter().filter_map(|g| scanner::scan_one(&g, 4)).collect()
}

fn title_score(folder: &str, game: &str) -> u8 {
    let (a, b) = (norm_title(folder), norm_title(game));
    if a.is_empty() || b.is_empty() {
        return 0;
    }
    let prefix = a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count();
    let shorter = a.len().min(b.len());
    if a == b {
        3
    } else if a.contains(&b) || b.contains(&a) || (prefix >= 8 && prefix * 10 >= shorter * 7) {
        2
    } else {
        0
    }
}

fn exe_size(p: &Path) -> u64 {
    std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)
}

/// Order the found folders by how likely each is the game, and say whether the first one is certain enough to use
/// without asking: it is the only one, or its folder name matches the game and no other does as well, or its main
/// executable is far larger than anyone else's.
pub fn rank(game: &str, mut found: Vec<Candidate>) -> (Vec<Candidate>, bool) {
    let key = |c: &Candidate| (title_score(&c.name, game), c.exes.first().map(|e| exe_size(e)).unwrap_or(0));
    found.sort_by(|a, b| key(b).cmp(&key(a)));
    let sure = match found.as_slice() {
        [] => false,
        [_] => true,
        [a, b, ..] => {
            let (ka, kb) = (key(a), key(b));
            (ka.0 >= 2 && ka.0 > kb.0) || (ka.1 >= 10_000_000 && ka.1 >= kb.1 * 3)
        }
    };
    (found, sure)
}

/// The command that runs the setup program: with the game's Wine setup on Linux, natively on Windows.
pub fn installer_command(setup: &WineSetup, umu_cmd: &str, installer: &Path) -> Result<Command, String> {
    if !installer.is_file() {
        return Err(format!("{} does not exist", installer.display()));
    }
    if cfg!(windows) {
        // `start /wait` goes through ShellExecute, so installers that need administrator rights show the normal prompt
        let mut cmd = Command::new("cmd");
        cmd.args(["/C", "start", "", "/wait"]).arg(installer);
        if let Some(dir) = installer.parent() {
            cmd.current_dir(dir);
        }
        return Ok(cmd);
    }
    if setup.kind == RunnerKind::Global {
        return Err("Choose a runner for the installer first.".into());
    }
    crate::launcher::wine_command(setup, umu_cmd, installer, "")
}

/// Run the setup in the background; the UI is told when it ends. `cancel` stops it.
pub fn run(mut cmd: Command, cancel: Arc<AtomicBool>, tx: Sender<Event>, ctx: eframe::egui::Context) {
    std::thread::spawn(move || {
        let result = match cmd.spawn() {
            Err(e) => {
                let hint = if e.kind() == std::io::ErrorKind::NotFound && !cfg!(windows) { format!(" {}", crate::runners::UMU_INSTALL_HINT) } else { String::new() };
                Err(format!("could not start the installer: {e}.{hint}"))
            }
            Ok(mut child) => loop {
                if cancel.load(Ordering::Relaxed) {
                    let _ = child.kill();
                    let _ = child.wait();
                    break Err("cancelled".to_string());
                }
                match child.try_wait() {
                    Ok(Some(_)) => break Ok(()),
                    Ok(None) => std::thread::sleep(Duration::from_millis(500)),
                    Err(e) => break Err(e.to_string()),
                }
            },
        };
        let _ = tx.send(Event::InstallerExited(result));
        ctx.request_repaint();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_cleaned_from_release_folders() {
        let g = |p: &str| guess_name(Path::new(p));
        assert_eq!(g("/dl/Ghost.of.Tsushima.DIRECTORS.CUT-FitGirl Repack/setup.exe"), "Ghost of Tsushima DIRECTORS CUT");
        assert_eq!(g("/dl/Cyberpunk 2077 [FitGirl Repack]/setup.exe"), "Cyberpunk 2077");
        assert_eq!(g("/dl/Elden_Ring_v1.10.1_(Build 12345)/installer.exe"), "Elden Ring");
        assert_eq!(g("/dl/Some Game/Some Game Setup.exe"), "Some Game");
        assert_eq!(g("/home/me/Downloads/setup.exe"), "setup", "nothing better to use");
        assert_eq!(clean_release_name("Half-Life 2"), "Half-Life 2");
        assert_eq!(clean_release_name("[FitGirl Repack]"), "[FitGirl Repack]".trim());
    }

    #[test]
    fn wine_sees_linux_paths_on_drive_z() {
        assert_eq!(wine_path(Path::new("/home/me/Games/Ghost of Tsushima")), "Z:\\home\\me\\Games\\Ghost of Tsushima");
        assert_eq!(suggest_install_dir("A/B: C", Some(Path::new("/home/me/Games"))), PathBuf::from("/home/me/Games/A B  C"));
        assert_eq!(default_prefix(Path::new("/data"), "Ghost of Tsushima"), PathBuf::from("/data/prefixes/ghost-of-tsushima"));
    }

    fn touch(p: &Path, size: usize) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, vec![0u8; size]).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn finds_what_the_installer_added_and_ignores_prefix_noise() {
        let root = std::env::temp_dir().join(format!("cavault-inst-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let prefix = root.join("pfx");
        let games_root = root.join("home/me/Games");
        touch(&games_root.join("Existing Game/old.exe"), 100);
        let install_dir = games_root.join("Ghost of Tsushima");
        let setup = WineSetup { prefix: prefix.to_string_lossy().to_string(), ..Default::default() };
        let roots = watched_roots(&setup, &install_dir, &[]);
        let before = snapshot_exes(&roots);

        // what a fresh prefix looks like (all of it is "new" because the prefix did not exist before)
        touch(&prefix.join("drive_c/windows/system32/notepad.exe"), 10);
        touch(&prefix.join("drive_c/Program Files/Internet Explorer/iexplore.exe"), 10);
        touch(&prefix.join("drive_c/Program Files (x86)/Windows NT/Accessories/wordpad.exe"), 10);
        touch(&prefix.join("drive_c/users/me/AppData/x.exe"), 10);
        // what the installer put there: one game on drive Z: (the install folder), two inside the prefix
        touch(&install_dir.join("GhostOfTsushima.exe"), 5_000_000);
        touch(&install_dir.join("unins000.exe"), 100);
        touch(&prefix.join("drive_c/Games/Other Game/other.exe"), 2_000_000);
        touch(&prefix.join("drive_c/Program Files (x86)/Fancy Studio/fancy.exe"), 1_000_000);

        let found = new_games(&before, &watched_roots(&setup, &install_dir, &[]));
        let mut names: Vec<String> = found.iter().map(|c| c.name.clone()).collect();
        names.sort();
        assert_eq!(names, ["Fancy Studio", "Ghost of Tsushima", "Other Game"]);
        let got = found.iter().find(|c| c.name == "Ghost of Tsushima").unwrap();
        assert!(got.exes[0].ends_with("GhostOfTsushima.exe"), "the uninstaller is not offered: {:?}", got.exes);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// The reported problem: the game folder already existed before the installer ran (an earlier attempt, or created
    /// by hand), so "new folder" detection found nothing and the user had to pick the executable by hand.
    #[cfg(unix)]
    #[test]
    fn finds_the_game_even_when_its_folder_already_existed() {
        let root = std::env::temp_dir().join(format!("cavault-inst-old-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let games_root = root.join("home/me/Games");
        let install_dir = games_root.join("Ghost of Tsushima");
        std::fs::create_dir_all(&install_dir).unwrap(); // already there
        touch(&install_dir.join("leftover.txt.exe"), 10); // an old file in it
        touch(&games_root.join("Other Game/other.exe"), 3_000_000); // an unrelated game that must not be reported
        let setup = WineSetup { prefix: root.join("pfx").to_string_lossy().to_string(), ..Default::default() };
        let roots = watched_roots(&setup, &install_dir, std::slice::from_ref(&games_root));
        let before = snapshot_exes(&roots);
        touch(&install_dir.join("GhostOfTsushima.exe"), 6_000_000);
        let found = new_games(&before, &roots);
        assert_eq!(found.len(), 1, "{:?}", found.iter().map(|c| &c.name).collect::<Vec<_>>());
        assert!(found[0].exes[0].ends_with("GhostOfTsushima.exe"));
        // an existing program that the installer replaces (a patch) counts as changed too
        let before2 = snapshot_exes(&roots);
        touch(&games_root.join("Other Game/other.exe"), 3_500_000);
        let patched = new_games(&before2, &roots);
        assert_eq!(patched.len(), 1);
        assert_eq!(patched[0].name, "Other Game");
        std::fs::remove_dir_all(root).unwrap();
    }

    fn cand(name: &str, exe_size_bytes: usize, dir: &Path) -> Candidate {
        let exe = dir.join(name).join(format!("{name}.exe"));
        touch(&exe, exe_size_bytes);
        Candidate { name: name.into(), dir: dir.join(name), exes: vec![exe] }
    }

    #[test]
    fn the_game_is_chosen_without_asking_when_it_is_clear() {
        let root = std::env::temp_dir().join(format!("cavault-rank-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        // one folder: certain
        let (r, sure) = rank("Ghost of Tsushima DIRECTORS CUT", vec![cand("GhostOfTsushima", 1000, &root)]);
        assert!(sure && r.len() == 1);
        // the folder name matches the game, the other one is a redistributable: certain, and first
        let (r, sure) = rank("Ghost of Tsushima DC", vec![cand("Fancy Redist Tool", 9_000_000, &root), cand("Ghost of Tsushima", 4_000_000, &root)]);
        assert!(sure);
        assert_eq!(r[0].name, "Ghost of Tsushima");
        // nothing matches the name but one program is far bigger than the rest: certain
        let (r, sure) = rank("Some Title", vec![cand("Small Thing", 2_000_000, &root), cand("Big Engine", 60_000_000, &root)]);
        assert!(sure && r[0].name == "Big Engine");
        // two similar candidates and no clear winner: ask
        let (_, sure) = rank("Some Title", vec![cand("Alpha", 30_000_000, &root), cand("Beta", 25_000_000, &root)]);
        assert!(!sure);
        assert_eq!(rank("x", vec![]), (vec![], false));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn installer_runs_in_its_own_prefix_and_reports_the_end() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("cavault-inst-run-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // a stand-in for `wine`: records its environment and "installs" a game into the prefix
        let fake = dir.join("fake-wine");
        std::fs::write(&fake, "#!/bin/sh\nmkdir -p \"$WINEPREFIX/drive_c/Games/Fake Game\"\necho \"$@\" > \"$WINEPREFIX/args.txt\"\nhead -c 3000000 /dev/zero > \"$WINEPREFIX/drive_c/Games/Fake Game/fake.exe\"\nsleep 1\n").unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        let setup = WineSetup { kind: RunnerKind::Wine, runner: fake.to_string_lossy().to_string(), prefix: dir.join("pfx").to_string_lossy().to_string(), ..Default::default() };
        let setup_exe = dir.join("setup.exe");
        std::fs::write(&setup_exe, "MZ").unwrap();
        assert!(installer_command(&setup, "", &dir.join("missing.exe")).is_err());
        assert!(installer_command(&WineSetup::default(), "", &setup_exe).is_err(), "no runner chosen");

        let roots = watched_roots(&setup, &dir.join("games/x"), &[]);
        let before = snapshot_exes(&roots);
        let cmd = installer_command(&setup, "", &setup_exe).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        run(cmd, Arc::new(AtomicBool::new(false)), tx, eframe::egui::Context::default());
        match rx.recv_timeout(Duration::from_secs(20)).unwrap() {
            Event::InstallerExited(Ok(())) => {}
            _ => panic!("the installer should have run and exited"),
        }
        let found = new_games(&before, &roots);
        assert_eq!(found.len(), 1);
        assert!(found[0].exes[0].ends_with("fake.exe"));
        assert!(std::fs::read_to_string(dir.join("pfx/args.txt")).unwrap().contains("setup.exe"));

        // cancelling stops a running installer
        let slow = dir.join("slow");
        std::fs::write(&slow, "#!/bin/sh\nsleep 30\n").unwrap();
        std::fs::set_permissions(&slow, std::fs::Permissions::from_mode(0o755)).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        run(Command::new(&slow), cancel.clone(), tx, eframe::egui::Context::default());
        std::thread::sleep(Duration::from_millis(700));
        cancel.store(true, Ordering::Relaxed);
        match rx.recv_timeout(Duration::from_secs(10)).unwrap() {
            Event::InstallerExited(Err(e)) => assert_eq!(e, "cancelled"),
            _ => panic!("expected cancellation"),
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
