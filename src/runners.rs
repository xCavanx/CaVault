//! Finds the Wine and Proton builds on this computer, so a game can be given its own runner.
//!
//! * **umu-launcher** (`umu-run`) runs Proton outside Steam: it sets up the prefix, DXVK, VKD3D-Proton and NVAPI the way
//!   Steam would. With `PROTONPATH=GE-Proton` it downloads the latest GE-Proton itself.
//! * **Proton builds** already on disk (Steam's, GE-Proton in `compatibilitytools.d`, CachyOS' Proton) can be used by umu too.
//! * **Wine builds**: the system `wine`, and builds that other tools have already downloaded (they are ordinary Wine folders).

#![cfg_attr(windows, allow(dead_code))]

use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub label: String,
    pub path: String,
}

#[derive(Clone, Debug, Default)]
pub struct Runners {
    /// Full path of `umu-run`, if installed.
    pub umu: Option<String>,
    pub protons: Vec<Found>,
    pub wines: Vec<Found>,
}

pub const UMU_INSTALL_HINT: &str = "umu-launcher is not installed. On CachyOS / Arch: sudo pacman -S umu-launcher";

fn which_in(dirs: &[PathBuf], name: &str) -> Option<PathBuf> {
    dirs.iter().map(|d| d.join(name)).find(|p| p.is_file())
}

fn children(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    v.sort();
    v
}

/// Look in the given places. `data_home` is `$XDG_DATA_HOME` (`~/.local/share`).
pub fn detect_in(home: &Path, data_home: &Path, path_dirs: &[PathBuf]) -> Runners {
    let mut out = Runners { umu: which_in(path_dirs, "umu-run").map(|p| p.to_string_lossy().to_string()), ..Default::default() };

    let compat_dirs = [
        data_home.join("Steam/compatibilitytools.d"),
        home.join(".steam/root/compatibilitytools.d"),
        home.join(".steam/steam/compatibilitytools.d"),
        home.join(".var/app/com.valvesoftware.Steam/data/Steam/compatibilitytools.d"),
        PathBuf::from("/usr/share/steam/compatibilitytools.d"),
    ];
    let mut proton_dirs: Vec<PathBuf> = compat_dirs.iter().flat_map(|d| children(d)).collect();
    for steam in [data_home.join("Steam/steamapps/common"), home.join(".steam/steam/steamapps/common")] {
        proton_dirs.extend(children(&steam).into_iter().filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("Proton"))));
    }
    for d in proton_dirs {
        if d.join("proton").is_file() {
            let label = d.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let path = d.to_string_lossy().to_string();
            if !out.protons.iter().any(|f| f.path == path) {
                out.protons.push(Found { label, path });
            }
        }
    }
    out.protons.sort_by(|a, b| crate::model::sort_key(&b.label).cmp(&crate::model::sort_key(&a.label))); // newest-looking names first

    if let Some(w) = which_in(path_dirs, "wine") {
        out.wines.push(Found { label: "System Wine".into(), path: w.to_string_lossy().to_string() });
    }
    // folders where other tools keep the Wine builds they downloaded; they are ordinary Wine installations
    let wine_roots = [
        data_home.join("lutris/runners/wine"),
        home.join(".var/app/net.lutris.Lutris/data/lutris/runners/wine"),
        data_home.join("bottles/runners"),
    ];
    let mut found: Vec<Found> = vec![];
    for root in wine_roots {
        for d in children(&root) {
            let bin = d.join("bin/wine");
            if bin.is_file() {
                let name = d.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                found.push(Found { label: name, path: bin.to_string_lossy().to_string() });
            }
        }
    }
    found.sort_by(|a, b| crate::model::sort_key(&b.label).cmp(&crate::model::sort_key(&a.label)));
    out.wines.extend(found);
    out
}

pub fn detect() -> Runners {
    let Some(base) = directories::BaseDirs::new() else { return Runners::default() };
    let path_dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    detect_in(base.home_dir(), base.data_dir(), &path_dirs)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn touch(p: &Path, exec: bool) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, "x").unwrap();
        if exec {
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    #[test]
    fn finds_umu_proton_and_wine_builds() {
        let root = std::env::temp_dir().join(format!("cavault-runners-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (home, data, bin) = (root.join("home"), root.join("home/.local/share"), root.join("bin"));
        touch(&bin.join("umu-run"), true);
        touch(&bin.join("wine"), true);
        touch(&data.join("Steam/compatibilitytools.d/GE-Proton9-27/proton"), true);
        touch(&data.join("Steam/compatibilitytools.d/GE-Proton10-1/proton"), true);
        touch(&data.join("Steam/compatibilitytools.d/not-a-proton/readme.txt"), false);
        touch(&data.join("Steam/steamapps/common/Proton - Experimental/proton"), true);
        touch(&data.join("lutris/runners/wine/wine-ge-8-26-x86_64/bin/wine"), true);
        touch(&data.join("lutris/runners/wine/empty-dir/readme"), false);
        let r = detect_in(&home, &data, &[bin.clone()]);
        assert_eq!(r.umu.as_deref(), Some(bin.join("umu-run").to_string_lossy().as_ref()));
        let proton: Vec<&str> = r.protons.iter().map(|f| f.label.as_str()).collect();
        assert_eq!(proton, ["Proton - Experimental", "GE-Proton10-1", "GE-Proton9-27"], "only folders that contain `proton`");
        assert_eq!(r.wines[0].label, "System Wine");
        assert_eq!(r.wines[1].label, "wine-ge-8-26-x86_64");
        assert_eq!(r.wines.len(), 2);
        // nothing installed: nothing found, nothing breaks
        let none = detect_in(&root.join("nowhere"), &root.join("nowhere/data"), &[]);
        assert!(none.umu.is_none() && none.protons.is_empty() && none.wines.is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }
}
