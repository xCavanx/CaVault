//! Self-update from the GitHub releases of a repository (Settings > Updates).
//!
//! Checking is automatic; installing is one click. The executable matching this OS is downloaded, its SHA-256 is
//! verified when the release publishes a `<file>.sha256`, it must look like a real executable for this OS, and
//! only then does it replace the running program (Linux: atomic rename; Windows: the `self-replace` technique,
//! since a running .exe cannot be overwritten). The new version starts when you press *Restart*.

use crate::net;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub tag: String,
    pub notes: String,
    pub asset_name: String,
    pub asset_url: String,
    /// API URL of the asset (needed for private repositories, with a token).
    pub asset_api_url: String,
    pub sha_url: Option<String>,
}

pub fn parse_version(s: &str) -> Option<Vec<u64>> {
    let core = s.trim().trim_start_matches(['v', 'V']).split(['-', '+']).next()?;
    let parts: Option<Vec<u64>> = core.split('.').map(|p| p.parse().ok()).collect();
    parts.filter(|p| !p.is_empty())
}

pub fn is_newer(latest: &str, current: &str) -> bool {
    match (parse_version(latest), parse_version(current)) {
        (Some(mut a), Some(mut b)) => {
            let n = a.len().max(b.len());
            a.resize(n, 0);
            b.resize(n, 0);
            a > b
        }
        _ => false,
    }
}

fn platform_token() -> &'static str {
    match std::env::consts::OS {
        "windows" => "windows",
        "macos" => "macos",
        _ => "linux",
    }
}

/// Choose this platform's executable among a release's assets.
pub fn pick_asset(assets: &[Value]) -> Option<Release> {
    let named = |a: &Value| a["name"].as_str().unwrap_or("").to_string();
    let token = platform_token();
    let arch = std::env::consts::ARCH;
    let mut candidates: Vec<&Value> = assets
        .iter()
        .filter(|a| {
            let n = named(a).to_lowercase();
            n.contains(token) && !n.ends_with(".sha256") && !n.ends_with(".sig") && !n.ends_with(".txt") && !n.ends_with(".zip")
        })
        .collect();
    candidates.sort_by_key(|a| !named(a).to_lowercase().contains(arch)); // matching architecture first
    let a = candidates.first()?;
    let name = named(a);
    let sha = assets.iter().find(|x| named(x).eq_ignore_ascii_case(&format!("{name}.sha256"))).and_then(|x| x["browser_download_url"].as_str()).map(String::from);
    Some(Release {
        tag: String::new(),
        notes: String::new(),
        asset_name: name,
        asset_url: a["browser_download_url"].as_str().unwrap_or("").to_string(),
        asset_api_url: a["url"].as_str().unwrap_or("").to_string(),
        sha_url: sha,
    })
}

pub fn parse_release(v: &Value) -> Result<Release, String> {
    let tag = v["tag_name"].as_str().ok_or("the release has no tag")?.to_string();
    let assets = v["assets"].as_array().cloned().unwrap_or_default();
    let mut r = pick_asset(&assets).ok_or_else(|| format!("release {tag} has no file for {}", platform_token()))?;
    r.tag = tag;
    r.notes = v["body"].as_str().unwrap_or("").trim().chars().take(600).collect();
    Ok(r)
}

fn auth(token: &str) -> Vec<(&'static str, String)> {
    let mut h = vec![("Accept", "application/vnd.github+json".to_string()), ("X-GitHub-Api-Version", "2022-11-28".to_string())];
    if !token.trim().is_empty() {
        h.push(("Authorization", format!("Bearer {}", token.trim())));
    }
    h
}

/// Returns the newest release if it is newer than this version.
pub fn check(base: &str, repo: &str, token: &str) -> Result<Option<Release>, String> {
    if !repo.contains('/') {
        return Err("set the update repository as owner/repo".into());
    }
    let url = format!("{}/repos/{}/releases/latest", base.trim_end_matches('/'), repo.trim().trim_matches('/'));
    let bytes = net::get_bytes_with(&url, &auth(token), 2 * 1024 * 1024).map_err(|e| {
        if e.contains("404") { format!("no published release found in {repo} (private repos need the sync token to have access)") } else { e }
    })?;
    let v: Value = serde_json::from_slice(&bytes).map_err(|e| format!("unexpected answer from GitHub: {e}"))?;
    let rel = parse_release(&v)?;
    Ok(if is_newer(&rel.tag, CURRENT) { Some(rel) } else { None })
}

fn looks_like_executable(bytes: &[u8]) -> bool {
    bytes.len() > 200 * 1024 && if cfg!(windows) { bytes.starts_with(b"MZ") } else { bytes.starts_with(b"\x7fELF") }
}

/// Download into `dest`, verifying checksum and format. `use_api` selects the authenticated asset endpoint (private repos).
pub fn download(rel: &Release, token: &str, use_api: bool, dest: &Path) -> Result<(), String> {
    let bytes = if use_api && !token.trim().is_empty() && !rel.asset_api_url.is_empty() {
        let mut h = auth(token);
        h[0].1 = "application/octet-stream".into();
        net::get_bytes_with(&rel.asset_api_url, &h, 300 * 1024 * 1024)?
    } else {
        net::get_bytes(&rel.asset_url, 300 * 1024 * 1024)?
    };
    if let Some(sha_url) = &rel.sha_url {
        let text = String::from_utf8_lossy(&net::get_bytes(sha_url, 64 * 1024)?).to_string();
        let want = text.split_whitespace().next().unwrap_or("").to_lowercase();
        let got = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect::<String>();
        if want != got {
            return Err("the downloaded file does not match its published checksum - not installing".into());
        }
    }
    if !looks_like_executable(&bytes) {
        return Err("the downloaded file is not a program for this system - not installing".into());
    }
    std::fs::write(dest, bytes).map_err(|e| format!("could not save the download: {e}"))
}

/// Replace `target` with the file `new` (same directory not required).
#[cfg(not(windows))]
pub fn install_to(new: &Path, target: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let name = target.file_name().ok_or("bad target")?.to_string_lossy().to_string();
    let staged = target.with_file_name(format!(".{name}.update"));
    std::fs::copy(new, &staged).map_err(|e| format!("cannot write next to the program ({e}) - is it in a read-only folder?"))?;
    std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
    std::fs::rename(&staged, target).map_err(|e| {
        let _ = std::fs::remove_file(&staged);
        format!("could not replace the program: {e}")
    })
}

pub fn install(new: &Path) -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    #[cfg(windows)]
    self_replace::self_replace(new).map_err(|e| format!("could not replace the program: {e}"))?;
    #[cfg(not(windows))]
    install_to(new, &exe)?;
    Ok(exe)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn versions() {
        assert!(is_newer("v0.3.0", "0.2.0"));
        assert!(is_newer("1.0", "0.9.9"));
        assert!(is_newer("0.2.1", "0.2"));
        assert!(!is_newer("v0.2.0", "0.2.0"));
        assert!(!is_newer("0.1.9", "0.2.0"));
        assert!(!is_newer("nightly", "0.2.0"));
        assert_eq!(parse_version("v1.2.3-beta+5"), Some(vec![1, 2, 3]));
    }

    #[test]
    fn picks_the_right_asset() {
        let assets = vec![
            json!({"name": "cavault-windows-x86_64.exe", "browser_download_url": "https://x/win.exe", "url": "api-win"}),
            json!({"name": "cavault-windows-x86_64.exe.sha256", "browser_download_url": "https://x/win.sha"}),
            json!({"name": "cavault-linux-aarch64", "browser_download_url": "https://x/arm", "url": "api-arm"}),
            json!({"name": "cavault-linux-x86_64", "browser_download_url": "https://x/lin", "url": "api-lin"}),
            json!({"name": "cavault-linux-x86_64.sha256", "browser_download_url": "https://x/lin.sha"}),
            json!({"name": "Source code.zip", "browser_download_url": "https://x/src"}),
        ];
        let r = pick_asset(&assets).unwrap();
        if cfg!(windows) {
            assert_eq!((r.asset_name.as_str(), r.sha_url.as_deref()), ("cavault-windows-x86_64.exe", Some("https://x/win.sha")));
        } else if std::env::consts::ARCH == "x86_64" {
            assert_eq!((r.asset_name.as_str(), r.asset_url.as_str(), r.sha_url.as_deref()), ("cavault-linux-x86_64", "https://x/lin", Some("https://x/lin.sha")));
        }
        assert!(pick_asset(&[json!({"name": "notes.txt"})]).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn install_replaces_the_target_and_keeps_it_runnable() {
        use std::os::unix::fs::PermissionsExt;
        let d = std::env::temp_dir().join(format!("cavault-upd-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let (new, target) = (d.join("new"), d.join("cavault"));
        std::fs::write(&target, b"old").unwrap();
        std::fs::write(&new, b"new!").unwrap();
        install_to(&new, &target).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"new!");
        assert_eq!(std::fs::metadata(&target).unwrap().permissions().mode() & 0o111, 0o111);
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 2, "no staging file left behind");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn full_update_flow_with_checksum_against_a_local_release_server() {
        let mut program = b"\x7fELF".to_vec();
        program.extend(std::iter::repeat_n(7u8, 300 * 1024));
        let sha: String = Sha256::digest(&program).iter().map(|b| format!("{b:02x}")).collect();

        // the release JSON needs the server's own address, so bind first
        let probe = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);
        let base = format!("http://127.0.0.1:{port}");
        let release = json!({"tag_name": "v9.9.9", "body": "Shiny things", "assets": [
            {"name": "cavault-linux-x86_64", "browser_download_url": format!("{base}/dl/bin"), "url": ""},
            {"name": "cavault-linux-x86_64.sha256", "browser_download_url": format!("{base}/dl/sha")},
            {"name": "cavault-windows-x86_64.exe", "browser_download_url": format!("{base}/dl/win")},
        ]});
        let routes = vec![
            ("/repos/o/r/releases/latest".to_string(), release.to_string().into_bytes()),
            ("/dl/bin".to_string(), program.clone()),
            ("/dl/sha".to_string(), format!("{sha}  cavault-linux-x86_64\n").into_bytes()),
            ("/dl/badsha".to_string(), "0".repeat(64).into_bytes()),
        ];
        let l = TcpListener::bind(format!("127.0.0.1:{port}")).unwrap();
        std::thread::spawn(move || {
            for mut s in l.incoming().flatten() {
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).unwrap_or(0);
                let path = String::from_utf8_lossy(&buf[..n]).split_whitespace().nth(1).unwrap_or("").to_string();
                let body = routes.iter().find(|(p, _)| *p == path).map(|(_, b)| b.clone()).unwrap_or(b"{}".to_vec());
                let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = s.write_all(&body);
            }
        });

        let rel = check(&base, "o/r", "").unwrap().expect("9.9.9 is newer than the current version");
        assert_eq!(rel.tag, "v9.9.9");
        assert_eq!(rel.notes, "Shiny things");
        let d = std::env::temp_dir().join(format!("cavault-flow-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let dl = d.join("download");
        download(&rel, "", false, &dl).unwrap();
        assert_eq!(std::fs::read(&dl).unwrap(), program);

        // a tampered file is refused
        let mut bad = rel.clone();
        bad.sha_url = Some(format!("{base}/dl/badsha"));
        assert!(download(&bad, "", false, &d.join("x")).unwrap_err().contains("checksum"));
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn non_programs_are_refused() {
        assert!(!looks_like_executable(b"<html>404</html>"));
        assert!(!looks_like_executable(&[0x7f, b'E', b'L', b'F']));
    }
}
