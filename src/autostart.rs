//! "Start CaVault when I sign in".
//!
//! * **Linux**: a `cavault.desktop` file in the XDG autostart folder (`~/.config/autostart`). KDE Plasma, GNOME, XFCE,
//!   Cinnamon, MATE and friends run these at login. Tiling window managers (Hyprland, sway, i3...) do not read the folder;
//!   add `exec cavault --minimized` to their config instead.
//! * **Windows**: a value in `HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Run` (it then also appears in
//!   Settings > Apps > Startup, where Windows lets you switch it off).
//!
//! The registered command always points at the executable that is running now, and is refreshed at every start, so
//! moving or updating the program does not break it.

pub const MINIMIZED_FLAG: &str = "--minimized";

#[cfg_attr(not(windows), allow(dead_code))]
/// The command line registered for login: `"<exe>" [--minimized]`.
pub fn command_line(exe: &std::path::Path, minimized: bool) -> String {
    format!("\"{}\"{}", exe.display(), if minimized { format!(" {MINIMIZED_FLAG}") } else { String::new() })
}

#[cfg(not(windows))]
mod imp {
    use std::path::{Path, PathBuf};

    /// Quote one argument for a desktop-entry `Exec=` line.
    fn exec_quote(s: &str) -> String {
        let mut out = String::from("\"");
        for c in s.chars() {
            if matches!(c, '"' | '`' | '$' | '\\') {
                out.push('\\');
            }
            out.push(c);
        }
        out.push('"');
        out
    }

    pub fn desktop_entry(exe: &Path, minimized: bool) -> String {
        format!(
            "[Desktop Entry]\nType=Application\nName=CaVault\nComment=Game library and playtime tracker\nExec={}{}\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
            exec_quote(&exe.to_string_lossy()),
            if minimized { format!(" {}", super::MINIMIZED_FLAG) } else { String::new() }
        )
    }

    pub fn dir() -> PathBuf {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| directories::BaseDirs::new().map(|b| b.home_dir().join(".config")))
            .unwrap_or_else(|| PathBuf::from(".config"))
            .join("autostart")
    }

    pub fn enabled_in(dir: &Path) -> bool {
        dir.join("cavault.desktop").exists()
    }

    pub fn set_in(dir: &Path, on: bool, exe: &Path, minimized: bool) -> Result<(), String> {
        let file = dir.join("cavault.desktop");
        if on {
            let want = desktop_entry(exe, minimized);
            if std::fs::read_to_string(&file).is_ok_and(|have| have == want) {
                return Ok(());
            }
            std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
            std::fs::write(&file, want).map_err(|e| format!("cannot write {}: {e}", file.display()))
        } else {
            match std::fs::remove_file(&file) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("cannot remove {}: {e}", file.display())),
                _ => Ok(()),
            }
        }
    }

    /// This program used to be called GameLib: replace an autostart entry made under that name.
    pub fn migrate_legacy_in(dir: &Path, exe: &Path, minimized: bool) -> bool {
        let old = dir.join("gamelib.desktop");
        if !old.exists() {
            return false;
        }
        let _ = std::fs::remove_file(old);
        set_in(dir, true, exe, minimized).is_ok()
    }

    pub fn migrate_legacy(exe: &Path, minimized: bool) -> bool {
        migrate_legacy_in(&dir(), exe, minimized)
    }

    pub fn enabled() -> bool {
        enabled_in(&dir())
    }
    pub fn set(on: bool, exe: &Path, minimized: bool) -> Result<(), String> {
        set_in(&dir(), on, exe, minimized)
    }
    pub fn location() -> String {
        dir().join("cavault.desktop").display().to_string()
    }
}

#[cfg(windows)]
mod imp {
    use std::path::Path;
    use winreg::RegKey;
    use winreg::enums::*;

    const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const NAME: &str = "CaVault";

    pub fn enabled() -> bool {
        RegKey::predef(HKEY_CURRENT_USER).open_subkey(KEY).and_then(|k| k.get_value::<String, _>(NAME)).is_ok()
    }

    pub fn set(on: bool, exe: &Path, minimized: bool) -> Result<(), String> {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let (key, _) = hkcu.create_subkey(KEY).map_err(|e| format!("cannot open the Startup registry key: {e}"))?;
        if on {
            let want = super::command_line(exe, minimized);
            if key.get_value::<String, _>(NAME).is_ok_and(|have| have == want) {
                return Ok(());
            }
            key.set_value(NAME, &want).map_err(|e| format!("cannot register CaVault for startup: {e}"))
        } else {
            match key.delete_value(NAME) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("cannot remove the startup entry: {e}")),
                _ => Ok(()),
            }
        }
    }

    /// This program used to be called GameLib: replace a startup entry made under that name.
    pub fn migrate_legacy(exe: &Path, minimized: bool) -> bool {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let Ok(key) = hkcu.open_subkey_with_flags(KEY, KEY_READ | KEY_WRITE) else { return false };
        if key.get_value::<String, _>("GameLib").is_err() {
            return false;
        }
        let _ = key.delete_value("GameLib");
        set(true, exe, minimized).is_ok()
    }

    pub fn location() -> String {
        format!(r"HKEY_CURRENT_USER\{KEY}\{NAME}")
    }
}

pub use imp::{enabled, location, set};

/// Rewrite the registered command if it points somewhere else than the running program (moved, updated...).
pub fn refresh(minimized: bool) {
    if let Ok(exe) = std::env::current_exe() {
        if imp::migrate_legacy(&exe, minimized) || enabled() {
            let _ = set(true, &exe, minimized);
        }
    }
}

#[cfg(all(test, not(windows)))]
mod tests {
    use super::imp::*;
    use std::path::Path;

    fn tmp(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("cavault-auto-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn desktop_entry_quotes_awkward_paths() {
        let e = desktop_entry(Path::new("/home/me/My Games/game lib/cavault"), true);
        assert!(e.contains("Exec=\"/home/me/My Games/game lib/cavault\" --minimized\n"), "{e}");
        let e = desktop_entry(Path::new("/opt/we\"ird$/cavault"), false);
        assert!(e.contains("Exec=\"/opt/we\\\"ird\\$/cavault\"\n"), "{e}");
        assert!(e.starts_with("[Desktop Entry]\nType=Application\n"));
    }

    #[test]
    fn entry_made_under_the_old_name_is_converted() {
        let dir = tmp("legacy").join("autostart");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("gamelib.desktop"), "[Desktop Entry]\nExec=\"/old/gamelib\"\n").unwrap();
        assert!(migrate_legacy_in(&dir, Path::new("/new/cavault"), true));
        assert!(!dir.join("gamelib.desktop").exists());
        let now = std::fs::read_to_string(dir.join("cavault.desktop")).unwrap();
        assert!(now.contains("/new/cavault") && now.contains("--minimized"));
        assert!(!migrate_legacy_in(&dir, Path::new("/new/cavault"), true), "nothing left to convert");
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }

    #[test]
    fn enable_disable_and_refresh_roundtrip() {
        let dir = tmp("rt").join("autostart");
        let exe = Path::new("/usr/local/bin/cavault");
        assert!(!enabled_in(&dir));
        set_in(&dir, true, exe, true).unwrap();
        assert!(enabled_in(&dir));
        let first = std::fs::read_to_string(dir.join("cavault.desktop")).unwrap();
        assert!(first.contains("--minimized"));
        // changing the option rewrites the entry; an unchanged one is left alone
        set_in(&dir, true, exe, false).unwrap();
        assert!(!std::fs::read_to_string(dir.join("cavault.desktop")).unwrap().contains("--minimized"));
        // moved program -> entry follows it
        set_in(&dir, true, Path::new("/new/place/cavault"), false).unwrap();
        assert!(std::fs::read_to_string(dir.join("cavault.desktop")).unwrap().contains("/new/place/cavault"));
        set_in(&dir, false, exe, true).unwrap();
        assert!(!enabled_in(&dir));
        set_in(&dir, false, exe, true).unwrap(); // removing twice is fine
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }
}

#[cfg(test)]
mod common_tests {
    #[test]
    fn command_line_is_quoted() {
        let c = super::command_line(std::path::Path::new("C:\\Program Files\\CaVault\\cavault.exe"), true);
        assert_eq!(c, "\"C:\\Program Files\\CaVault\\cavault.exe\" --minimized");
        assert_eq!(super::command_line(std::path::Path::new("/x/cavault"), false), "\"/x/cavault\"");
    }
}
