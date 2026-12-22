//! Reads what the Steam client already knows on this computer: which games are installed and how
//! long each one has been played. Nothing is sent anywhere and no account key is needed - Steam keeps
//! the numbers in plain text files (`localconfig.vdf`, `appmanifest_*.acf`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

// ------------------------------------------------------------------ Valve text format

/// A value of Valve's KeyValues text format: either a string or a list of key/value pairs.
#[derive(Debug, Clone, PartialEq)]
pub enum Vdf {
    Str(String),
    Obj(Vec<(String, Vdf)>),
}

impl Vdf {
    /// Child with this key (case-insensitive, Steam is not consistent about it).
    pub fn get(&self, key: &str) -> Option<&Vdf> {
        match self {
            Vdf::Obj(v) => v.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v),
            Vdf::Str(_) => None,
        }
    }
    pub fn str(&self) -> Option<&str> {
        match self {
            Vdf::Str(s) => Some(s),
            Vdf::Obj(_) => None,
        }
    }
    pub fn get_str(&self, key: &str) -> Option<&str> {
        self.get(key).and_then(Vdf::str)
    }
    pub fn entries(&self) -> &[(String, Vdf)] {
        match self {
            Vdf::Obj(v) => v,
            Vdf::Str(_) => &[],
        }
    }
    /// Follow a path of keys.
    pub fn path(&self, keys: &[&str]) -> Option<&Vdf> {
        keys.iter().try_fold(self, |v, k| v.get(k))
    }
}

#[derive(Debug, PartialEq)]
enum Tok {
    Str(String),
    Open,
    Close,
}

fn tokenize(text: &str) -> Vec<Tok> {
    let mut out = vec![];
    let mut it = text.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '{' => out.push(Tok::Open),
            '}' => out.push(Tok::Close),
            '"' => {
                let mut s = String::new();
                while let Some(c) = it.next() {
                    match c {
                        '"' => break,
                        '\\' => match it.next() {
                            Some('n') => s.push('\n'),
                            Some('t') => s.push('\t'),
                            Some(o) => s.push(o), // \\ and \" (and anything odd, kept as written)
                            None => break,
                        },
                        o => s.push(o),
                    }
                }
                out.push(Tok::Str(s));
            }
            '/' if it.peek() == Some(&'/') => {
                for c in it.by_ref() {
                    if c == '\n' {
                        break;
                    }
                }
            }
            c if c.is_whitespace() => {}
            c => {
                // unquoted token (rare)
                let mut s = String::from(c);
                while let Some(&n) = it.peek() {
                    if n.is_whitespace() || n == '{' || n == '}' || n == '"' {
                        break;
                    }
                    s.push(n);
                    it.next();
                }
                out.push(Tok::Str(s));
            }
        }
    }
    out
}

/// Parse a whole `.vdf` / `.acf` file. Tolerates a truncated file (Steam may be writing it).
pub fn parse_vdf(text: &str) -> Vdf {
    let toks = tokenize(text.trim_start_matches('\u{feff}'));
    let mut pos = 0;
    Vdf::Obj(parse_obj(&toks, &mut pos, 0))
}

fn parse_obj(toks: &[Tok], pos: &mut usize, depth: usize) -> Vec<(String, Vdf)> {
    let mut out = vec![];
    while *pos < toks.len() {
        match &toks[*pos] {
            Tok::Close => {
                *pos += 1;
                return out;
            }
            Tok::Open => *pos += 1, // stray brace
            Tok::Str(key) => {
                *pos += 1;
                match toks.get(*pos) {
                    Some(Tok::Open) if depth < 64 => {
                        *pos += 1;
                        out.push((key.clone(), Vdf::Obj(parse_obj(toks, pos, depth + 1))));
                    }
                    Some(Tok::Str(v)) => {
                        out.push((key.clone(), Vdf::Str(v.clone())));
                        *pos += 1;
                    }
                    _ => {}
                }
            }
        }
    }
    out
}

// ------------------------------------------------------------------ finding Steam

/// Where Steam is installed on this computer (`override_dir` wins when it is a Steam folder).
pub fn find_steam_dir(override_dir: &str) -> Option<PathBuf> {
    let is_steam = |p: &Path| p.join("steamapps").is_dir() || p.join("userdata").is_dir();
    let o = override_dir.trim();
    if !o.is_empty() {
        let p = PathBuf::from(o);
        return is_steam(&p).then_some(p);
    }
    let mut cands: Vec<PathBuf> = vec![];
    #[cfg(windows)]
    {
        use winreg::RegKey;
        use winreg::enums::*;
        if let Ok(k) = RegKey::predef(HKEY_CURRENT_USER).open_subkey(r"Software\Valve\Steam") {
            if let Ok(p) = k.get_value::<String, _>("SteamPath") {
                cands.push(p.into());
            }
        }
        cands.push(r"C:\Program Files (x86)\Steam".into());
        cands.push(r"C:\Program Files\Steam".into());
    }
    if let Some(home) = directories::UserDirs::new().map(|u| u.home_dir().to_path_buf()) {
        for d in [".local/share/Steam", ".steam/steam", ".steam/root", ".var/app/com.valvesoftware.Steam/.local/share/Steam", "snap/steam/common/.local/share/Steam"] {
            cands.push(home.join(d));
        }
    }
    cands.into_iter().find(|p| is_steam(p))
}

/// The Steam folder plus every extra library folder (other drives) listed in `libraryfolders.vdf`.
pub fn library_dirs(steam: &Path) -> Vec<PathBuf> {
    let mut out = vec![steam.to_path_buf()];
    if let Ok(text) = std::fs::read_to_string(steam.join("steamapps").join("libraryfolders.vdf")) {
        let root = parse_vdf(&text);
        if let Some(lf) = root.get("libraryfolders") {
            for (_, v) in lf.entries() {
                // new format: "0" { "path" "..." ... }   old format: "1" "D:\\SteamLibrary"
                let p = match v {
                    Vdf::Obj(_) => v.get_str("path"),
                    Vdf::Str(s) => Some(s.as_str()),
                };
                if let Some(p) = p {
                    let pb = PathBuf::from(p);
                    if pb.join("steamapps").is_dir() && !out.contains(&pb) {
                        out.push(pb);
                    }
                }
            }
        }
    }
    out
}

// ------------------------------------------------------------------ installed games

#[derive(Debug, Clone, PartialEq)]
pub struct SteamApp {
    pub appid: u32,
    pub name: String,
    /// `<library>/steamapps/common/<installdir>`
    pub dir: PathBuf,
}

pub fn parse_manifest(text: &str, library: &Path) -> Option<SteamApp> {
    let root = parse_vdf(text);
    let st = root.get("AppState")?;
    let appid: u32 = st.get_str("appid")?.trim().parse().ok()?;
    let name = st.get_str("name").unwrap_or("").trim().to_string();
    let installdir = st.get_str("installdir")?.trim();
    if installdir.is_empty() {
        return None;
    }
    Some(SteamApp { appid, name, dir: library.join("steamapps").join("common").join(installdir) })
}

pub fn installed_apps(libs: &[PathBuf]) -> Vec<SteamApp> {
    let mut out = vec![];
    for lib in libs {
        let Ok(rd) = std::fs::read_dir(lib.join("steamapps")) else { continue };
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if n.starts_with("appmanifest_") && n.ends_with(".acf") {
                if let Some(app) = std::fs::read_to_string(e.path()).ok().and_then(|t| parse_manifest(&t, lib)) {
                    out.push(app);
                }
            }
        }
    }
    out.sort_by_key(|a| a.appid);
    out
}

// ------------------------------------------------------------------ playtime

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Played {
    pub seconds: u64,
    pub last_played: Option<i64>,
}

/// Playtime per app id from the text of one `localconfig.vdf`.
pub fn parse_playtimes(text: &str) -> BTreeMap<u32, Played> {
    let root = parse_vdf(text);
    let mut out = BTreeMap::new();
    let apps = root.path(&["UserLocalConfigStore", "Software", "Valve", "Steam", "apps"]).or_else(|| root.path(&["UserLocalConfigStore", "Software", "Valve", "Steam", "Apps"]));
    for (k, v) in apps.map(Vdf::entries).unwrap_or(&[]) {
        let Ok(id) = k.trim().parse::<u32>() else { continue };
        let minutes: u64 = v.get_str("Playtime").and_then(|s| s.trim().parse().ok()).unwrap_or(0);
        let last = v.get_str("LastPlayed").and_then(|s| s.trim().parse::<i64>().ok()).filter(|t| *t > 0);
        if minutes > 0 || last.is_some() {
            out.insert(id, Played { seconds: minutes * 60, last_played: last });
        }
    }
    out
}

/// Playtime of every Steam user that has signed in on this computer (the largest number per game wins).
pub fn read_playtimes(steam: &Path) -> BTreeMap<u32, Played> {
    let mut out: BTreeMap<u32, Played> = BTreeMap::new();
    let Ok(rd) = std::fs::read_dir(steam.join("userdata")) else { return out };
    for e in rd.flatten() {
        let Ok(text) = std::fs::read_to_string(e.path().join("config").join("localconfig.vdf")) else { continue };
        for (id, p) in parse_playtimes(&text) {
            let slot = out.entry(id).or_default();
            slot.seconds = slot.seconds.max(p.seconds);
            slot.last_played = slot.last_played.max(p.last_played);
        }
    }
    out
}

// ------------------------------------------------------------------ matching

/// Everything read from Steam at one moment.
#[derive(Debug, Default, Clone)]
pub struct Snapshot {
    pub steam_dir: Option<PathBuf>,
    pub apps: Vec<SteamApp>,
    pub played: BTreeMap<u32, Played>,
}

pub fn snapshot(override_dir: &str) -> Snapshot {
    let Some(dir) = find_steam_dir(override_dir) else { return Snapshot::default() };
    let libs = library_dirs(&dir);
    Snapshot { apps: installed_apps(&libs), played: read_playtimes(&dir), steam_dir: Some(dir) }
}

/// "steam:220" -> 220
pub fn appid_from_ext(ext_id: &str) -> Option<u32> {
    ext_id.strip_prefix("steam:")?.trim().parse().ok()
}

/// Which Steam app is this library game? By the online-lookup id, then by the folder the executable
/// lives in, then by the title of an installed Steam game.
pub fn match_app(snap: &Snapshot, name: &str, ext_id: &str, exe: Option<&str>) -> Option<u32> {
    if let Some(id) = appid_from_ext(ext_id) {
        if snap.played.contains_key(&id) || snap.apps.iter().any(|a| a.appid == id) {
            return Some(id);
        }
    }
    if let Some(exe) = exe {
        let ex = crate::scanner::path_key(Path::new(exe));
        let hit = snap.apps.iter().filter(|a| {
            let d = crate::scanner::path_key(&a.dir);
            let d = d.trim_end_matches('/');
            ex.len() > d.len() && ex.starts_with(d) && ex.as_bytes()[d.len()] == b'/'
        });
        // the longest folder wins when libraries are nested
        if let Some(a) = hit.max_by_key(|a| a.dir.as_os_str().len()) {
            return Some(a.appid);
        }
    }
    if !name.trim().is_empty() {
        let mut hits = snap.apps.iter().filter(|a| crate::model::same_title(&a.name, name));
        if let (Some(a), None) = (hits.next(), hits.next()) {
            return Some(a.appid);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOCALCONFIG: &str = r#"
"UserLocalConfigStore"
{
	"Software"
	{
		"Valve"
		{
			"Steam"
			{
				"apps"
				{
					"220"
					{
						"LastPlayed"		"1700000000"
						"Playtime"		"125"
						"Playtime2wks"		"0"
					}
					"70"
					{
						"Playtime"		"61"
					}
					"999"
					{
						"cloud"
						{
							"last_sync_state"		"synchronized"
						}
					}
					"notanumber"
					{
						"Playtime"		"5"
					}
				}
			}
		}
	}
}
"#;

    #[test]
    fn parses_playtime_per_app() {
        let p = parse_playtimes(LOCALCONFIG);
        assert_eq!(p.len(), 2, "apps without playtime and non-numeric keys are skipped: {p:?}");
        assert_eq!(p[&220], Played { seconds: 125 * 60, last_played: Some(1_700_000_000) });
        assert_eq!(p[&70], Played { seconds: 61 * 60, last_played: None });
    }

    #[test]
    fn parses_manifest_and_escapes() {
        let acf = "\"AppState\"\n{\n\t\"appid\"\t\t\"220\"\n\t\"name\"\t\t\"Half-Life 2 \\\"GOTY\\\"\"\n\t\"installdir\"\t\t\"Half-Life 2\"\n}\n";
        let a = parse_manifest(acf, Path::new("/lib")).unwrap();
        assert_eq!(a.appid, 220);
        assert_eq!(a.name, "Half-Life 2 \"GOTY\"");
        assert_eq!(a.dir, Path::new("/lib/steamapps/common/Half-Life 2"));
        assert!(parse_manifest("\"AppState\" { \"appid\" \"x\" }", Path::new("/lib")).is_none());
    }

    #[test]
    fn tolerates_garbage_and_truncation() {
        let _ = parse_vdf("");
        let _ = parse_vdf("{{{{ }}} \"a\" \"b");
        let v = parse_vdf("// comment\n\"a\" { \"b\" \"c\" \"d\" { \"e\" \"f\"");
        assert_eq!(v.path(&["a", "b"]).and_then(Vdf::str), Some("c"));
        assert_eq!(v.path(&["A", "D", "E"]).and_then(Vdf::str), Some("f"));
        let deep = "\"a\" {".repeat(500);
        let _ = parse_vdf(&deep);
    }

    #[test]
    fn matching_order() {
        let snap = Snapshot {
            steam_dir: None,
            apps: vec![
                SteamApp { appid: 220, name: "Half-Life 2".into(), dir: "/lib/steamapps/common/Half-Life 2".into() },
                SteamApp { appid: 70, name: "Half-Life".into(), dir: "/lib/steamapps/common/Half-Life".into() },
            ],
            played: BTreeMap::from([(400, Played { seconds: 60, last_played: None })]),
        };
        // by lookup id (even for a game that is not installed any more)
        assert_eq!(match_app(&snap, "Portal", "steam:400", None), Some(400));
        // an id Steam has never heard of does not match
        assert_eq!(match_app(&snap, "Portal", "steam:401", None), None);
        // by install folder - "Half-Life" must not swallow "Half-Life 2"
        assert_eq!(match_app(&snap, "whatever", "", Some("/lib/steamapps/common/Half-Life 2/hl2.exe")), Some(220));
        assert_eq!(match_app(&snap, "whatever", "", Some("/lib/steamapps/common/Half-Life/hl.exe")), Some(70));
        assert_eq!(match_app(&snap, "whatever", "", Some("/lib/steamapps/common/Half-Life 3/x.exe")), None);
        // by title
        assert_eq!(match_app(&snap, "half life 2", "", Some("/games/hl2/hl2.exe")), Some(220));
        assert_eq!(match_app(&snap, "Quake", "rawg:5", Some("/games/quake.exe")), None);
    }

    #[test]
    fn reads_a_steam_folder_on_disk() {
        let tmp = std::env::temp_dir().join(format!("cavault-steam-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let steam = tmp.join("Steam");
        let other = tmp.join("SteamLibrary");
        std::fs::create_dir_all(steam.join("steamapps")).unwrap();
        std::fs::create_dir_all(other.join("steamapps")).unwrap();
        std::fs::create_dir_all(steam.join("userdata/111/config")).unwrap();
        std::fs::create_dir_all(steam.join("userdata/222/config")).unwrap();
        std::fs::write(
            steam.join("steamapps/libraryfolders.vdf"),
            format!(
                "\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n\t\"1\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n}}\n",
                // Steam writes a backslash in a path as \\
                steam.display().to_string().replace('\\', "\\\\"),
                other.display().to_string().replace('\\', "\\\\")
            ),
        )
        .unwrap();
        std::fs::write(other.join("steamapps/appmanifest_70.acf"), "\"AppState\"\n{\n\"appid\" \"70\"\n\"name\" \"Half-Life\"\n\"installdir\" \"Half-Life\"\n}").unwrap();
        std::fs::write(steam.join("userdata/111/config/localconfig.vdf"), LOCALCONFIG).unwrap();
        std::fs::write(steam.join("userdata/222/config/localconfig.vdf"), "\"UserLocalConfigStore\" { \"Software\" { \"Valve\" { \"Steam\" { \"apps\" { \"220\" { \"Playtime\" \"500\" } } } } } }").unwrap();

        let snap = snapshot(steam.to_str().unwrap());
        assert_eq!(snap.apps.len(), 1);
        assert_eq!(snap.apps[0].dir, other.join("steamapps/common/Half-Life"));
        assert_eq!(snap.played[&220].seconds, 500 * 60, "largest number across Steam users wins");
        assert_eq!(snap.played[&220].last_played, Some(1_700_000_000));
        assert!(snapshot("/definitely/not/steam").steam_dir.is_none());
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
