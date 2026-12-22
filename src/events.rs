//! Messages sent from background threads to the UI thread.

use crate::meta::SearchResult;
use crate::scanner::Candidate;
use crate::sync::SyncResult;
use std::path::PathBuf;

/// What a metadata/cover lookup is for.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// A wishlist entry that does not exist yet (carries the id reserved for it).
    NewWish(String),
    Game(String),
    Wish(String),
}

impl Target {
    /// Key of the cached cover image for this target.
    pub fn cover_key(&self) -> String {
        match self {
            Target::NewWish(id) | Target::Wish(id) => cover_key_wish(id),
            Target::Game(id) => cover_key_game(id),
        }
    }
}

pub fn cover_key_game(id: &str) -> String {
    format!("g-{id}")
}
pub fn cover_key_wish(id: &str) -> String {
    format!("w-{id}")
}

#[derive(Clone, Debug)]
pub enum PickPurpose {
    /// The install wizard's setup program / install folder / game executable / prefix folder.
    InstallerFile,
    InstallFolder,
    InstallExe,
    /// Look for programs in a folder chosen by the user.
    InstallSearchFolder,
    /// A Wine prefix folder: the wizard's (None) or a game's (Some(id)).
    PrefixFolder(Option<String>),
    /// Run another program in a game's prefix (a patch, a DLC installer...).
    RunInPrefix(String),
    ExportJson,
    ExportCsv,
    ImportBackup,
    GameExe(String),
    ScanRoot,
    Cover(Target),
}

pub enum Event {
    /// A library game was seen running that CaVault did not launch itself.
    ExternalStarted { id: String },
    SessionTick { id: String, secs: u64 },
    SessionEnded { id: String, secs: u64, note: Option<String> },
    /// What the Steam client knows (read in the background); the flag says whether the user asked for it.
    SteamRead(crate::steam::Snapshot, bool),
    ScanDone(Vec<Candidate>),
    Sync(Result<SyncResult, String>),
    Search { ticket: u64, res: Result<Vec<SearchResult>, String> },
    /// Small preview image for a search result (None if it could not be fetched).
    Thumb { url: String, bytes: Option<Vec<u8>> },
    Applied { target: Target, res: Result<(SearchResult, Option<String>), String> },
    /// A cover file was (re)written to the cache. `Ok(url)` is the URL that worked.
    Cover { key: String, res: Result<String, String> },
    Picked { purpose: PickPurpose, path: PathBuf },
    /// Unattended art lookup for a library game: Ok(None) = no confident match.
    DlcFetched { id: String, res: Result<(Vec<crate::model::Dlc>, String), String> },
    /// The setup program of the install wizard ended (Err = could not start / cancelled).
    InstallerExited(Result<(), String>),
    UpdateChecked(Result<Option<crate::updater::Release>, String>),
    UpdateInstalled(Result<(), String>),
    AutoArt { id: String, res: Result<Option<(SearchResult, Option<String>)>, String> },
}
