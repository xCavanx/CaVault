# CaVault
A game library for Linux and Windows. It finds the games on your computer, launches them, tracks how long you play, and keeps everything in sync between machines through a private GitHub repo. It's a single executable, written in Rust with egui.

## Getting started
Download the file for your system from Releases (or the CI artifacts) and run it. There's no installer.

Data is stored in:
- Linux: `~/.local/share/cavault/`
- Windows: `%APPDATA%\CaVault\data\`

On Linux you need OpenGL, plus `libxkbcommon-x11` if you're on X11. This was primarily setup for CachyOS and Windows, so is not tested elsewhere.

## Library
Games show as cover cards, or as rows if you switch on **List**. Click one for details, double-click to play. You can search by title, genre, tag or developer, sort by name, last played, most played or recently added, and filter by status, tag, favourites, installed here or missing cover. The **Size** slider changes the cover size.

Games you have on another computer but not this one appear dimmed (Can be filtered out by selecting Installed Here). Their playtime still counts towards the totals.

Each game has a status (Unplayed, Playing, Completed or Shelved), a favourite flag, tags, notes, year, developer and genres. The *On this device* section holds the executable, launch arguments, Wine/Proton setup and process to watch. None of that is synced.

To add a game by hand, use **+ Add game**. Only the title is required. On Linux, AppImages and scripts named `start.sh`, `launch.sh`, `run.sh` or `play.sh` are started directly.

To edit several games at once, press **Select several** or Ctrl+click. You can set status, favourite, add or remove a tag, look up covers again, unlink from this device, or remove.

### DLC and expansions
Tick the ones you own, or type in your own entries, since old expansion packs are often missing online. **Find DLC online** pulls the list from Steam, and from RAWG if you've set a key, with year, price and store link. Fetching again won't touch anything you've ticked or typed. **Wishlist** on an entry you don't own adds it to your wishlist.

## Scanning for games
On the Scan tab, add the folders your games live in, or press **Add usual game folders** (this includes Steam's `steamapps/common`). Then press **Scan now**. The **Scan** button in the top bar does the same from any tab.

Each folder directly inside a scan folder counts as one game, and so does a loose `.exe`. CaVault skips installers, uninstallers, redistributables and crash reporters, then picks the most likely executable for each game. Scan depth is adjustable.

Results go straight into the library. If you'd rather check them first, untick *Add found games to the library automatically*. You can then also ignore individual results for good. A game that matches one synced from another computer is linked to it, so you don't get duplicates.

If you remove a game, scans won't add it again on any of your synced devices. To undo that, use **Restore** under *Removed games* on the Scan tab, or add the game by hand. *Unlink from this device* only forgets the path, so a later scan can pick the game up again.

## Cover art
Missing covers are looked up in the background on Steam, and on RAWG if you've set a key. CaVault only accepts a result when the title clearly matches, so some games will stay blank. Each game is tried once. To try again, use *Settings > Cover art lookup > Retry games without art*. You can also turn the lookup off in Settings.

To set a cover yourself, open *Cover art* in the game's details. You can search under a different title, paste an image URL, pick a file, or drag an image onto the window. Covers from a URL sync to your other devices. Covers from a local file don't.

## Playtime
CaVault times a game for as long as its process is running and saves every 30 seconds. Tracking stops when CaVault closes, so it asks before quitting mid-game.

Games started from a shortcut, Steam or another launcher are timed too, as long as CaVault is open. It matches running programs to your library by path, or by program name for Wine games. This only reads process names and locations, and nothing leaves your computer. You can turn it off under *Settings > Playtime tracking*. To catch everything, have CaVault [start when you sign in](#start-at-sign-in).

Some old games launch a second program and exit straight away. For those, set **Process to watch** (e.g. `game.exe`) under *On this device*.

### Steam
For Steam games, CaVault reads the playtime the Steam client already stores on disk (`userdata/<id>/config/localconfig.vdf` and the `appmanifest_*.acf` files). You don't need an API key, and nothing is sent anywhere.

The total shown is Steam's figure plus anything CaVault has timed since it last read it, so time isn't counted twice. Steam's figure covers your whole account, so it isn't added up across devices either.

CaVault reads the files at start-up, after each session and every few minutes. *Settings > Steam* has an **Import now** button and a field for a non-standard Steam folder.

### History
The History tab charts playtime by day, week or month, with your most-played games and recent sessions, across all your synced devices. It only includes time CaVault recorded itself, from version 0.2.0 onwards. Steam's own hours and anything older only show up in the totals.

## Installing games with Wine or Proton (Linux)
**Library > Install game...** runs a setup program, such as a FitGirl repack's `setup.exe`, in its own prefix and adds the game when it's done.

1. Pick the setup file. CaVault suggests a name, install folder and prefix. In the installer, choose the suggested folder as Wine sees it (`Z:\home\you\Games\...`). If you leave the installer's default, the game is still found inside the prefix.
2. Pick a runner:
   - GE-Proton through `umu-run`. This is the recommended one. It includes DXVK, VKD3D-Proton and NVAPI, which DirectX 12 games need.
   - Any Proton build you already have, from Steam, CachyOS or `compatibilitytools.d`.
   - Wine, either the system version or a build another tool has downloaded.

   You can also set NVAPI, GameMode, MangoHud, esync/fsync and your own environment variables here.
3. Run through the installer. When it finishes, or when you press **I'm finished**, CaVault compares the program files with how they were before to work out what was installed.
4. If one program is clearly the game, it's added automatically. Otherwise you pick from a list, search a folder, or choose the file yourself.

The game keeps that runner and prefix, so **Play** just works afterwards.

Proton needs `umu-launcher` (on CachyOS or Arch, `sudo pacman -S umu-launcher`). The first start downloads GE-Proton, which is about 500 MB. Scripted installers and winetricks dependencies aren't supported.

You can give an existing game its own setup under *On this device > Wine / Proton setup*. **Run another program here...** is there for patches, DLC installers and winecfg, and **Open prefix folder** opens the prefix.

Games without their own setup use the runner in *Settings > This device*. The default is `wine`, but you could use `umu-run` or something like `env WINEPREFIX=/home/you/prefixes/old-games wine`.

On Windows, the same wizard runs the setup program natively and finds the new game.

## Wishlist
**+ Find a game to add** searches Steam. If you add a free [RAWG key](https://rawg.io/apidocs) in Settings it searches RAWG too, which is much better for old and retro games. Results come with cover, year, developer, genres, price and a store link, and you can edit all of it. If nothing turns up, use **Add by hand**.

When you buy something, **Got it - move to library** moves it across with its art and details.

Note: From my experience, accessing rawg.io on Linux (Brave) to retrieve a key does not work (Site errors). It may work on other browsers as I have not tested.

## Syncing with GitHub
1. Create a private repository, e.g. `cavault-data`. Tick *Add a README* so the branch exists.
2. In GitHub, go to *Settings > Developer settings > Personal access tokens > Fine-grained tokens* and generate a token. Limit it to that one repository and give it **Contents: Read and write**.
3. In CaVault's settings, enter `owner/repo` and the token, then press **Sync now / test connection**.

Repeat step 3 on each computer, with a different device name for each.

The repo ends up with:
```
shared.json             library details, tags, notes, DLC, cover URLs, wishlist
devices/<device>.json   one device's playtime, Steam reading, history and installed games
```

In `shared.json`, the newest edit to each item wins. Each device only writes its own file under `devices/`, so playtime can't conflict. Removing a game on one computer removes it on the others.

Sync runs at start-up, after each play session and about 20 seconds after an edit. It only uploads what changed.

Executable paths, launch options, Wine setups and your token are never synced. The token is kept in `state.json`, which has private permissions on Linux.

## Other settings

### Start at sign-in
Turn this on under *Settings > Startup*, optionally minimised. The path is refreshed every time CaVault runs, so you can move or update the executable.

- Windows: adds a Startup entry for your user. It's also listed in *Settings > Apps > Startup*, where Windows can switch it off.
- Linux: creates `~/.config/autostart/cavault.desktop`, which KDE Plasma, GNOME, XFCE and similar desktops pick up. On Hyprland, sway or i3, add `exec /path/to/cavault --minimized` to your config.

Closing the window quits CaVault.

### Backups
*Settings > Backup* exports everything as JSON, without tokens or keys, or just the library as CSV. Importing a backup merges it with what you have. The newest edit wins and nothing is deleted.

CaVault also makes a daily copy of its data in the `backups` folder and keeps the last seven.

### Updates
Under *Settings > Updates*, enter the GitHub repository that publishes your releases. CaVault checks it at start-up and shows **Update to vX** in the top bar when there's a new version. The download is checked against its `.sha256` file before it replaces the current one. Press **Restart** to finish.

The repository has to be public, unless it's the same one you sync with. Your sync token is never sent to any other repository.

## Building
```bash
cargo build --release        # target/release/cavault, or cavault.exe on Windows
cargo test
```

To build for Windows from Linux, install `gcc-mingw-w64-x86-64`, then:

```bash
rustup target add x86_64-pc-windows-gnu
cargo build --release --target x86_64-pc-windows-gnu
```

`.github/workflows/build.yml` builds and tests every push on both systems. Pushing a tag like `v0.7.1` attaches the executables and their `.sha256` files to a release.

## Versions and releases
The version is always visible in the app: next to the name in the top bar (click it to open Settings), in the window title, and at the bottom of Settings. It comes from `version` in `Cargo.toml`. What changed in each version is in [CHANGELOG.md](CHANGELOG.md).

To make a release, bump `version` in `Cargo.toml`, add a section to `CHANGELOG.md`, commit, then tag and push:

```bash
git tag v0.7.1 && git push origin main v0.7.1
```

## Code layout
| File | What's in it |
|------|--------------|
| `model.rs` | Data types, with shared, per-device and local data kept apart |
| `store.rs`, `instance.rs` | `state.json`, data folder, portable mode, migration; single-instance lock |
| `scanner.rs` | Folder scan and executable ranking |
| `installer.rs`, `runners.rs` | Install wizard logic; finding Proton and Wine builds |
| `launcher.rs` | Starting games, timing sessions, process watching |
| `watcher.rs` | Spotting games started outside CaVault |
| `steam.rs` | Reading Steam's local files |
| `sync.rs` | Merge rules and GitHub client |
| `meta.rs`, `covers.rs`, `net.rs` | Cover, detail and DLC lookup; image cache; HTTP |
| `backup.rs`, `updater.rs`, `autostart.rs` | Export, import and daily copies; self-update; start at sign-in |
| `app.rs`, `events.rs`, `theme.rs` | App state, background job messages, theme |
| `ui_*.rs` | The egui screens |

## License
CaVault is released under the [MIT License](LICENSE). You're free to use, change and share it, as long as you keep the copyright notice.
