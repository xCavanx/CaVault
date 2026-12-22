//! Starting games and measuring how long they run.
//!
//! A session is "the launched process is alive". Many old games hand over to a second process and exit
//! immediately; for those, set a *process name to watch* on the game and the session continues until that
//! process disappears. Playtime is reported to the UI every 30 s, so a crash or closing CaVault mid-game
//! loses at most half a minute.

use crate::events::Event;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};
use sysinfo::{ProcessesToUpdate, System};

#[derive(Clone, Debug)]
pub struct Spec {
    pub exe: PathBuf,
    pub args: String,
    /// Per-game runner override (empty = use the global one).
    pub runner: String,
    pub track_process: String,
    /// Per-game Wine/Proton setup (Linux); `RunnerKind::Global` = not set up.
    pub wine: crate::model::WineSetup,
    /// Command of umu-launcher.
    pub umu_cmd: String,
}

/// The command that runs a Windows program with a per-game Wine/Proton setup: `[gamemoderun] <runner> <program> <args>`
/// with the prefix and options in the environment.
pub fn wine_command(setup: &crate::model::WineSetup, umu_cmd: &str, program: &Path, args: &str) -> Result<Command, String> {
    use crate::model::RunnerKind;
    let prefix = setup.prefix.trim();
    if prefix.is_empty() {
        return Err("This game's Wine setup has no prefix folder.".into());
    }
    std::fs::create_dir_all(prefix).map_err(|e| format!("cannot create the Wine prefix {prefix}: {e}"))?;

    let mut launcher: Vec<String> = vec![];
    if setup.gamemode {
        launcher.push("gamemoderun".into());
    }
    let mut env: Vec<(String, String)> = vec![("WINEPREFIX".into(), prefix.to_string())];
    match setup.kind {
        RunnerKind::Umu => {
            let umu = split_args(if umu_cmd.trim().is_empty() { "umu-run" } else { umu_cmd });
            if umu.is_empty() {
                return Err("No umu-run command is set (Settings).".into());
            }
            launcher.extend(umu);
            let proton = if setup.runner.trim().is_empty() { "GE-Proton" } else { setup.runner.trim() };
            env.push(("PROTONPATH".into(), proton.to_string()));
            env.push(("GAMEID".into(), "0".into()));
            if setup.nvapi {
                env.push(("PROTON_ENABLE_NVAPI".into(), "1".into()));
            }
            if setup.mangohud {
                env.push(("MANGOHUD".into(), "1".into()));
            }
        }
        RunnerKind::Wine => {
            let wine = if setup.runner.trim().is_empty() { "wine" } else { setup.runner.trim() };
            if setup.mangohud {
                launcher.push("mangohud".into());
            }
            launcher.push(wine.to_string());
            if setup.sync {
                env.push(("WINEESYNC".into(), "1".into()));
                env.push(("WINEFSYNC".into(), "1".into()));
            }
            env.push(("WINEDEBUG".into(), "-all".into()));
        }
        RunnerKind::Global => return Err("No runner chosen for this game's Wine setup.".into()),
    }
    let mut cmd = Command::new(launcher.remove(0));
    cmd.args(launcher).arg(program).args(split_args(args));
    cmd.envs(env);
    cmd.envs(crate::model::parse_env(&setup.env)); // the user's own variables win
    if let Some(dir) = program.parent() {
        cmd.current_dir(dir);
    }
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    Ok(cmd)
}

/// Split on whitespace, honouring double and single quotes. Backslashes are literal (Windows paths).
pub fn split_args(s: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut has = false;
    for c in s.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), c) => cur.push(c),
            (None, '"' | '\'') => {
                quote = Some(c);
                has = true;
            }
            (None, c) if c.is_whitespace() => {
                if has || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                    has = false;
                }
            }
            (None, c) => cur.push(c),
        }
    }
    if has || !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn is_windows_exe(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("exe"))
}

pub fn build_command(spec: &Spec, global_runner: &str) -> Result<Command, String> {
    if !spec.exe.exists() {
        return Err(format!("{} does not exist (moved or deleted?)", spec.exe.display()));
    }
    if cfg!(unix) && spec.wine.kind != crate::model::RunnerKind::Global && is_windows_exe(&spec.exe) {
        return wine_command(&spec.wine, &spec.umu_cmd, &spec.exe, &spec.args);
    }
    let mut cmd;
    if cfg!(unix) && is_windows_exe(&spec.exe) {
        let runner = if spec.runner.trim().is_empty() { global_runner } else { &spec.runner };
        let mut parts = split_args(runner);
        if parts.is_empty() {
            return Err("This is a Windows .exe but no Wine/Proton runner is set (Settings -> Linux runner).".into());
        }
        cmd = Command::new(parts.remove(0));
        cmd.args(parts).arg(&spec.exe);
    } else {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Ok(meta) = std::fs::metadata(&spec.exe) {
                let mut perm = meta.permissions();
                if perm.mode() & 0o111 == 0 {
                    perm.set_mode(perm.mode() | 0o755);
                    let _ = std::fs::set_permissions(&spec.exe, perm);
                }
            }
        }
        cmd = Command::new(&spec.exe);
    }
    cmd.args(split_args(&spec.args));
    if let Some(dir) = spec.exe.parent() {
        cmd.current_dir(dir);
    }
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    Ok(cmd)
}

/// `/proc` and Wine truncate process names to 15 characters, so compare allowing for that.
pub fn name_matches(actual: &str, wanted: &str) -> bool {
    let (a, w) = (actual.to_lowercase(), wanted.to_lowercase());
    a == w || (a.len() >= 15 && w.starts_with(&a))
}

fn tracked_alive(sys: &mut Option<System>, wanted: &str) -> bool {
    let Some(sys) = sys else { return false };
    sys.refresh_processes(ProcessesToUpdate::All, true);
    sys.processes().values().any(|p| name_matches(&p.name().to_string_lossy(), wanted))
}

/// Launch the game and start a watcher thread. Errors starting the process are returned immediately.
pub fn start(id: String, spec: Spec, global_runner: &str, tx: Sender<Event>, ctx: eframe::egui::Context) -> Result<(), String> {
    let mut cmd = build_command(&spec, global_runner)?;
    let mut child = cmd.spawn().map_err(|e| {
        let hint = if e.kind() == std::io::ErrorKind::NotFound && spec.wine.kind == crate::model::RunnerKind::Umu {
            format!(" {}", crate::runners::UMU_INSTALL_HINT)
        } else if e.raw_os_error() == Some(740) { " This game needs administrator rights: start CaVault as administrator, or ask the game to run unelevated in its Properties > Compatibility tab.".to_string() } else { String::new() };
        format!("Could not start {}: {e}.{hint}", spec.exe.display())
    })?;
    // A per-game Wine setup starts the game through a launcher (umu/wine), so the game's own process is found by its
    // executable's name unless a process to watch was set.
    let own_setup = cfg!(unix) && spec.wine.kind != crate::model::RunnerKind::Global;
    let mut track = spec.track_process.trim().to_string();
    if track.is_empty() && own_setup {
        track = spec.exe.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
    }
    // Proton can take a while to start the first time (shader/prefix setup)
    // A per-game Wine setup keeps its launcher alive while the game runs, so a short grace period is enough;
    // other launchers may hand over to another process and exit, so they get longer.
    let handover = Duration::from_secs(if own_setup { 15 } else { 60 });

    std::thread::spawn(move || {
        let began = Instant::now();
        let mut reported = 0u64;
        let mut sys = System::new().ok(); // None: process watching unsupported on this system
        let mut child_done_at: Option<Instant> = None;
        let mut note = None;
        let mut seen_tracked = false;
        let mut tracked_now = false;
        let mut tick = 0u32;

        loop {
            std::thread::sleep(Duration::from_secs(1));
            tick += 1;

            if child_done_at.is_none() {
                match child.try_wait() {
                    Ok(Some(status)) => {
                        child_done_at = Some(Instant::now());
                        if !status.success() && began.elapsed() < Duration::from_secs(5) {
                            note = Some(format!("exited immediately with {status}"));
                        }
                    }
                    Ok(None) => {}
                    Err(_) => child_done_at = Some(Instant::now()),
                }
            }

            if !track.is_empty() && tick % 3 == 0 {
                tracked_now = tracked_alive(&mut sys, &track);
                seen_tracked |= tracked_now;
            }

            let waiting_for_handover = !track.is_empty()
                && !seen_tracked
                && child_done_at.is_some_and(|t| t.elapsed() < handover);
            // Once the game itself has been seen, its process decides when the session ends.
            let alive = if own_setup && seen_tracked { tracked_now } else { child_done_at.is_none() || tracked_now || waiting_for_handover };

            // Time spent waiting for a hand-over that never happened is not play time: until the game's own process
            // has been seen, a session lasts as long as the launched process did.
            let elapsed = match child_done_at {
                Some(done) if !seen_tracked => done.duration_since(began).as_secs(),
                _ => began.elapsed().as_secs(),
            };
            let finished = !alive;
            if finished || elapsed.saturating_sub(reported) >= 30 {
                let secs = elapsed.saturating_sub(reported);
                reported = elapsed;
                let ev = if finished {
                    Event::SessionEnded { id: id.clone(), secs, note: note.take() }
                } else {
                    Event::SessionTick { id: id.clone(), secs }
                };
                if tx.send(ev).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
            if finished {
                return;
            }
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arg_splitting() {
        assert_eq!(split_args("-windowed -w 800"), ["-windowed", "-w", "800"]);
        assert_eq!(split_args(r#"--path "C:\My Games\x" -v"#), ["--path", r"C:\My Games\x", "-v"]);
        assert_eq!(split_args("env WINEPREFIX='/home/me/my pfx' wine"), ["env", "WINEPREFIX=/home/me/my pfx", "wine"]);
        assert!(split_args("   ").is_empty());
        assert_eq!(split_args(r#""" a"#), ["", "a"]);
    }

    #[test]
    fn process_name_truncation() {
        assert!(name_matches("Game.EXE", "game.exe"));
        assert!(name_matches("verylongexecut", "verylongexecutable.exe") == false);
        assert!(name_matches("verylongexecuta", "verylongexecutable.exe"));
    }

    #[cfg(unix)]
    fn env_of(cmd: &Command) -> std::collections::BTreeMap<String, String> {
        cmd.get_envs().filter_map(|(k, v)| Some((k.to_string_lossy().to_string(), v?.to_string_lossy().to_string()))).collect()
    }

    #[cfg(unix)]
    #[test]
    fn umu_setup_builds_the_right_command() {
        use crate::model::{RunnerKind, WineSetup};
        let dir = std::env::temp_dir().join(format!("cavault-wine-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("Game.exe");
        std::fs::write(&exe, "x").unwrap();
        let setup = WineSetup {
            kind: RunnerKind::Umu,
            runner: "/opt/GE-Proton10-1".into(),
            prefix: dir.join("pfx").to_string_lossy().to_string(),
            env: "DXVK_HUD=fps\nPROTONPATH=/user/wins".into(),
            nvapi: true,
            gamemode: true,
            mangohud: true,
            sync: true,
        };
        let cmd = wine_command(&setup, "umu-run", &exe, "-windowed").unwrap();
        assert_eq!(cmd.get_program(), "gamemoderun");
        let args: Vec<_> = cmd.get_args().map(|a| a.to_string_lossy().to_string()).collect();
        assert_eq!(args, ["umu-run", &exe.to_string_lossy(), "-windowed"]);
        let env = env_of(&cmd);
        assert_eq!(env["WINEPREFIX"], dir.join("pfx").to_string_lossy());
        assert_eq!((env["GAMEID"].as_str(), env["PROTON_ENABLE_NVAPI"].as_str(), env["MANGOHUD"].as_str(), env["DXVK_HUD"].as_str()), ("0", "1", "1", "fps"));
        assert_eq!(env["PROTONPATH"], "/user/wins", "the user's own variables win over the defaults");
        assert!(dir.join("pfx").is_dir(), "the prefix folder is created");
        assert_eq!(cmd.get_current_dir(), Some(dir.as_path()));

        // plain GE-Proton, nothing else
        let plain = WineSetup { kind: RunnerKind::Umu, runner: String::new(), prefix: dir.join("p2").to_string_lossy().to_string(), ..Default::default() };
        let cmd = wine_command(&plain, "umu-run", &exe, "").unwrap();
        assert_eq!(cmd.get_program(), "umu-run");
        assert_eq!(env_of(&cmd)["PROTONPATH"], "GE-Proton");
        assert!(!env_of(&cmd).contains_key("PROTON_ENABLE_NVAPI"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn wine_setup_builds_the_right_command() {
        use crate::model::{RunnerKind, WineSetup};
        let dir = std::env::temp_dir().join(format!("cavault-wine2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("Game.exe");
        std::fs::write(&exe, "x").unwrap();
        let setup = WineSetup { kind: RunnerKind::Wine, runner: "/runners/wine-ge/bin/wine".into(), prefix: dir.join("pfx").to_string_lossy().to_string(), mangohud: true, ..Default::default() };
        let cmd = wine_command(&setup, "", &exe, "").unwrap();
        assert_eq!(cmd.get_program(), "mangohud");
        let args: Vec<_> = cmd.get_args().map(|a| a.to_string_lossy().to_string()).collect();
        assert_eq!(args, ["/runners/wine-ge/bin/wine", &exe.to_string_lossy()]);
        let env = env_of(&cmd);
        assert_eq!((env["WINEESYNC"].as_str(), env["WINEFSYNC"].as_str(), env["WINEDEBUG"].as_str()), ("1", "1", "-all"));
        // misconfigured setups are refused with a reason
        assert!(wine_command(&WineSetup { prefix: String::new(), ..setup.clone() }, "", &exe, "").unwrap_err().contains("no prefix"));
        assert!(wine_command(&WineSetup { kind: RunnerKind::Global, ..setup }, "", &exe, "").is_err());
        // build_command picks the setup for a .exe and ignores it for other programs
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn exe_on_linux_goes_through_runner() {
        let dir = std::env::temp_dir().join(format!("cavault-launch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("Game.EXE");
        std::fs::write(&exe, b"x").unwrap();
        let spec = Spec { exe: exe.clone(), args: "-fast".into(), runner: String::new(), track_process: String::new(), wine: Default::default(), umu_cmd: String::new() };
        let cmd = build_command(&spec, "env FOO=1 wine").unwrap();
        assert_eq!(cmd.get_program(), "env");
        let args: Vec<_> = cmd.get_args().map(|a| a.to_string_lossy().to_string()).collect();
        assert_eq!(args, ["FOO=1", "wine", &exe.to_string_lossy(), "-fast"]);
        // per-game override wins
        let spec2 = Spec { runner: "umu-run".into(), ..spec.clone() };
        assert_eq!(build_command(&spec2, "wine").unwrap().get_program(), "umu-run");
        // empty runner is a clear error
        assert!(build_command(&Spec { runner: String::new(), ..spec }, "  ").is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A launcher that starts the real game and exits straight away: without "process to watch" we would
    /// record ~1 s; with it, the session lasts as long as the game process.
    #[cfg(unix)]
    #[test]
    fn launcher_handoff_is_followed_via_process_name() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("cavault-handoff-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        crate::testutil::install_sleeper(&dir.join("realgame"));
        let script = dir.join("start.sh");
        std::fs::write(&script, format!("#!/bin/sh\ncd \"$(dirname \"$0\")\"\n{}=7 nohup ./realgame --exact {} --nocapture --test-threads=1 >/dev/null 2>&1 &\n", crate::testutil::SLEEP_ENV, crate::testutil::SLEEPER_TEST)).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        let run = |watch: &str| {
            let (tx, rx) = std::sync::mpsc::channel();
            let spec = Spec { exe: script.clone(), args: String::new(), runner: String::new(), track_process: watch.into(), wine: Default::default(), umu_cmd: String::new() };
            start("g".into(), spec, "wine", tx, eframe::egui::Context::default()).unwrap();
            match rx.recv_timeout(Duration::from_secs(30)).unwrap() {
                Event::SessionEnded { secs, .. } => secs,
                _ => panic!("expected SessionEnded"),
            }
        };
        assert!(run("") <= 3, "no watching: session ends when the launcher does");
        std::thread::sleep(Duration::from_secs(8)); // let the first background game finish
        let watched = run("realgame");
        assert!((6..=14).contains(&watched), "watched session was {watched}s");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The launched program exits at once and the game's own process never shows up (a crash on start): the
    /// waiting for a hand-over must not be counted as play time.
    #[cfg(unix)]
    #[test]
    fn waiting_for_a_hand_over_that_never_happens_is_not_play_time() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("cavault-nohand-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // a per-game Wine setup whose "wine" runs for 2 s and exits (grace period for a hand-over: 15 s)
        let fake_wine = dir.join("fake-wine");
        std::fs::write(&fake_wine, "#!/bin/sh\nsleep 2\n").unwrap();
        std::fs::set_permissions(&fake_wine, std::fs::Permissions::from_mode(0o755)).unwrap();
        let exe = dir.join("Game.exe");
        std::fs::write(&exe, "x").unwrap();
        let wine = crate::model::WineSetup { kind: crate::model::RunnerKind::Wine, runner: fake_wine.to_string_lossy().to_string(), prefix: dir.join("pfx").to_string_lossy().to_string(), ..Default::default() };
        let (tx, rx) = std::sync::mpsc::channel();
        let spec = Spec { exe, args: String::new(), runner: String::new(), track_process: "nonexistent-game.exe".into(), wine, umu_cmd: String::new() };
        start("g".into(), spec, "wine", tx, eframe::egui::Context::default()).unwrap();
        // the session may linger for the hand-over window, but must report only the 2 s the launcher really ran
        match rx.recv_timeout(Duration::from_secs(60)).unwrap() {
            Event::SessionEnded { secs, .. } => assert!((2..=4).contains(&secs), "credited {secs}s"),
            _ => panic!("expected SessionEnded"),
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn session_measures_runtime_and_reports_end() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("cavault-sess-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("start.sh");
        std::fs::write(&script, "#!/bin/sh\nsleep 2\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let spec = Spec { exe: script, args: String::new(), runner: String::new(), track_process: String::new(), wine: Default::default(), umu_cmd: String::new() };
        start("t".into(), spec, "wine", tx, eframe::egui::Context::default()).unwrap();
        match rx.recv_timeout(Duration::from_secs(10)).unwrap() {
            Event::SessionEnded { id, secs, note } => {
                assert_eq!(id, "t");
                assert!((2..=4).contains(&secs), "secs = {secs}");
                assert!(note.is_none());
            }
            _ => panic!("expected SessionEnded"),
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
