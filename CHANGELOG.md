# Changelog

All notable changes to CaVault, newest first. The version number is `version` in `Cargo.toml`; it is shown in the
app's top bar, window title and Settings. Add an entry here for every release, and push the matching tag (`v0.7.1`).

Versions up to 0.7.0 were written down afterwards from the project's history, so their wording is a summary.

## 0.7.1 - 2026-12-22
- The version is now visible in the app: next to the name in the top bar (click it to open Settings), in the window
  title, and at the bottom of Settings together with the operating system and architecture.
- README brought up to date with every current feature; removed notes about features that no longer exist.
- Added this changelog and an MIT license.

## 0.7.0 - 2026-12-14
- **Steam playtime:** games that are Steam games (found through Steam's store lookup, program inside a Steam library
  folder, or title matching an installed Steam game) show the playtime the Steam client keeps locally, plus anything
  CaVault timed after the last reading. Never counted twice, and Steam's account-wide number is not added up across devices.
- New Settings > Steam: on/off, optional Steam folder, **Import now**. Read at start-up, after a session and every few minutes.
- Steam readings sync in the per-device file.

## 0.6.2 - 2026-12-14
- **Lutris support removed completely:** its settings, the per-game Lutris options, and the database reader (smaller binary).
  Games that had been linked to Lutris start with the normal runner; a one-time notice names them.
- Wine builds that other tools already downloaded are still offered as runners, labelled by folder name only.

## 0.6.1
- **Install wizard finds the game by itself:** it compares every program file in the prefix, the install folder and your game
  folders before and after the installer, so new *and* replaced programs are noticed even when the folder already existed.
  The game is added automatically when one program is clearly it; you are only asked when it is ambiguous.
- Fixed duplicate candidates, release names that kept version numbers or "Setup", and phantom playtime when a launcher
  never handed over to the game.

## 0.6.0
- **Install game...** wizard (Library): runs a setup program (e.g. a FitGirl repack) in its own Wine prefix with a runner you
  choose - GE-Proton through `umu-run`, another Proton build, or a Wine build - then adds the game.
- Per-game **Wine / Proton setup** under *On this device*: runner, prefix, NVAPI, GameMode, MangoHud, esync/fsync, environment
  variables, *Run another program here...*, *Open prefix folder*.

## 0.5.2, 0.5.1, 0.5.0
- Starting games through Lutris (native and Flatpak installs, database fallback, a visible "Starts with ..." line under Play).
  Superseded by 0.6.0 and removed in 0.6.2.
- Renamed from **GameLib** to **CaVault**; existing data, backups, start-at-sign-in entries and `GAMELIB_*` environment
  variables are migrated automatically.

## 0.4.1
- **Scan button in the top bar** on every tab, with progress and a Stop button.
- **Removed games stay removed:** scans never bring back a game you removed; a *Removed games* list with **Restore**.

## 0.4.0
- **DLC & expansions** section for every game: tick what you own, add entries by hand, or **Find DLC online** (Steam, and
  RAWG with a key). DLC syncs and appears in the CSV export.

## 0.3.0
- **Start at sign-in** (Windows Startup entry, Linux XDG autostart file), optionally minimised.
- Only one copy of the app can run per data folder.

## 0.2.0
- **Games started outside the app** (shortcuts, Steam, other launchers) are noticed and timed while it is open.
- **History** tab: playtime per day, week or month, most-played games and a session feed.
- **Backup / export / import** (JSON, CSV) and a daily safety copy.
- **Self-update** from GitHub releases, verified with a `.sha256` file.
- **Bulk editing** of several games at once, and tags.
- **Cover search for all titles** (Steam, optionally RAWG) with title matching.
- Smaller covers plus a **Size** slider; star ratings removed.

## 0.1.0
- First version: scan folders for games (including loose `.exe` files from old CDs), launch them and record playtime,
  sync through a private GitHub repository, wishlist with cover art and details, Windows and Linux builds.
- Scan adds found games automatically; covers shown in the library; copy and paste works with text from other programs.
