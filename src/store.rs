//! Loading and saving `state.json` plus the cover-art cache.

use crate::model::State;
use std::path::{Path, PathBuf};

/// Where all data lives.
///
/// *Portable mode*: if a file called `portable.txt` (or a folder called `cavault-data`) sits next to the executable,
/// everything is stored beside it, so the app can run from a USB stick or a games folder.
///
/// This program used to be called GameLib; data from that version is moved to the new location on first start.
pub fn data_dir() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let legacy = dir.join("gamelib-data");
            if dir.join("portable.txt").exists() || dir.join("cavault-data").is_dir() || legacy.is_dir() {
                let new = dir.join("cavault-data");
                migrate_dir(&legacy, &new);
                return new;
            }
        }
    }
    let project = |name: &str| directories::ProjectDirs::from("", "", name).map(|d| d.data_dir().to_path_buf());
    let new = project("CaVault").unwrap_or_else(|| PathBuf::from("cavault-data"));
    if let Some(old) = project("GameLib") {
        migrate_dir(&old, &new);
    }
    new
}

/// Move `old` to `new` unless `new` already exists. Falls back to copying when a plain rename is not possible
/// (different drives). Returns true if something was moved.
pub fn migrate_dir(old: &Path, new: &Path) -> bool {
    if new.exists() || !old.is_dir() {
        return false;
    }
    if let Some(parent) = new.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if std::fs::rename(old, new).is_ok() {
        return true;
    }
    if copy_dir(old, new).is_ok() {
        let _ = std::fs::remove_dir_all(old);
        return true;
    }
    let _ = std::fs::remove_dir_all(new); // never leave a half-copied folder behind
    false
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

pub fn covers_dir(data: &Path) -> PathBuf {
    data.join("covers")
}

pub fn state_path(data: &Path) -> PathBuf {
    data.join("state.json")
}

pub fn load(data: &Path) -> (State, Option<String>) {
    let path = state_path(data);
    let Ok(text) = std::fs::read_to_string(&path) else {
        return (State::default(), None);
    };
    match serde_json::from_str::<State>(&text) {
        Ok(s) => (s, None),
        Err(e) => {
            // Never silently overwrite a file we could not read: keep a copy.
            let backup = path.with_extension(format!("json.broken-{}", crate::model::now()));
            let _ = std::fs::copy(&path, &backup);
            (
                State::default(),
                Some(format!("state.json could not be read ({e}). A copy was kept at {}", backup.display())),
            )
        }
    }
}

pub fn save(data: &Path, state: &State) -> std::io::Result<()> {
    std::fs::create_dir_all(data)?;
    let json = serde_json::to_string_pretty(state).map_err(std::io::Error::other)?;
    let tmp = data.join("state.json.tmp");
    std::fs::write(&tmp, json)?;
    // The file holds the GitHub token, so keep it private on unix.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, state_path(data))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tempdir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cavault-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn old_data_folder_is_moved_to_the_new_name_once() {
        let root = tempdir("mig");
        let (old, new) = (root.join("gamelib"), root.join("cavault"));
        std::fs::create_dir_all(old.join("covers")).unwrap();
        std::fs::write(old.join("state.json"), "{\"settings\":{}}").unwrap();
        std::fs::write(old.join("covers/g-x.jpg"), "img").unwrap();
        assert!(migrate_dir(&old, &new));
        assert!(!old.exists());
        assert_eq!(std::fs::read_to_string(new.join("state.json")).unwrap(), "{\"settings\":{}}");
        assert!(new.join("covers/g-x.jpg").exists());
        // nothing happens the second time, and an existing new folder is never overwritten
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("state.json"), "OLD").unwrap();
        assert!(!migrate_dir(&old, &new));
        assert_eq!(std::fs::read_to_string(new.join("state.json")).unwrap(), "{\"settings\":{}}");
        // the copy fallback keeps nested files
        let (a, b) = (root.join("a"), root.join("b"));
        std::fs::create_dir_all(a.join("x/y")).unwrap();
        std::fs::write(a.join("x/y/f"), "1").unwrap();
        copy_dir(&a, &b).unwrap();
        assert_eq!(std::fs::read_to_string(b.join("x/y/f")).unwrap(), "1");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn roundtrip() {
        let d = tempdir("rt");
        let mut s = State::default();
        s.settings.device_name = "pc1".into();
        save(&d, &s).unwrap();
        let (l, err) = load(&d);
        assert!(err.is_none());
        assert_eq!(l.settings.device_name, "pc1");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn corrupt_file_is_backed_up_not_lost() {
        let d = tempdir("bad");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(state_path(&d), "{ nope").unwrap();
        let (_, err) = load(&d);
        assert!(err.is_some());
        let backups = std::fs::read_dir(&d).unwrap().filter(|e| {
            e.as_ref().unwrap().file_name().to_string_lossy().contains("broken")
        });
        assert_eq!(backups.count(), 1);
        std::fs::remove_dir_all(d).unwrap();
    }
}
