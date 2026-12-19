//! The Steam client installed on this computer: its library folders, the
//! games it has installed, their art, and the program each one starts.
//!
//! Butter only reads Steam's files. Games are found from the
//! `appmanifest_<id>.acf` files in each library folder that
//! `libraryfolders.vdf` lists, and the program a game starts is looked for in
//! its install folder: Steam's own record of it is in a binary cache whose
//! format changes between Steam releases.

pub mod vdf;

use std::collections::HashSet;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use crate::apps;
use crate::bottle;
use crate::config::Paths;
use crate::macho::{self, Arch};
use crate::util;

/// `StateFlags` bit Steam sets once an app is fully installed.
const FULLY_INSTALLED: u64 = 4;

/// Apps Steam installs for its own use, which are not games.
const TOOLS: &[u32] = &[
    228_980, // Steamworks Common Redistributables
    241_100, // Steam Controller Configs
];

/// How deep in a game's folder its program is looked for.
const SEARCH_DEPTH: u32 = 2;

/// Where Steam serves the art of every app, by app id and file name.
const ART_CDN: &str = "https://cdn.cloudflare.steamstatic.com/steam/apps";

/// Where Steam keeps a compatibility tool's files for each game, in a
/// library folder.
const COMPAT_DATA: &str = "steamapps/compatdata";

/// The folder in a game's compatibility data that Rosemary's Steam tool uses
/// as its prefix. Proton keeps its Wine prefix in the same folder.
const TOOL_PREFIX: &str = "pfx";

/// Folders a Mac game's archive may leave beside the game.
const IGNORED_FOLDERS: &[&str] = &["__MACOSX"];

/// A game Steam has installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Game {
    /// The Steam app id.
    pub id: u32,
    pub name: String,
    /// The folder it is installed in.
    pub dir: PathBuf,
    /// The library folder that holds it.
    pub library: PathBuf,
    /// The Steam installation that owns it.
    pub root: PathBuf,
}

impl Game {
    /// The program Steam most likely starts: an `.app` bundle in the game's
    /// folder, else a Mac executable. Several are told apart by their name.
    pub fn find_program(&self) -> Option<PathBuf> {
        let folder = self
            .dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned());
        let names: Vec<&str> = [Some(self.name.as_str()), folder.as_deref()]
            .into_iter()
            .flatten()
            .collect();
        find_program(&self.dir, &names)
    }
}

/// The Steam installations on this computer: the folders holding
/// `steamapps`.
pub fn roots() -> Vec<PathBuf> {
    let home = gtk::glib::home_dir();
    let candidates: Vec<PathBuf> = if cfg!(target_os = "macos") {
        vec![home.join("Library/Application Support/Steam")]
    } else {
        vec![
            home.join(".steam/steam"),
            home.join(".local/share/Steam"),
            home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"),
        ]
    };
    unique(
        candidates
            .into_iter()
            .filter(|root| root.join("steamapps").is_dir()),
    )
}

/// The prefix Rosemary's Steam compatibility tool made for `game`, if it made
/// one and Butter can write to it. A game once run with Proton has a Wine
/// prefix in the same folder, so only a folder Rosemary has made a prefix of
/// counts. None on macOS, where Steam runs Mac games itself.
pub fn tool_prefix(game: &Game) -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        return None;
    }
    // Steam keeps the data with the game, but older releases kept all of it
    // in the main library folder.
    [&game.library, &game.root]
        .into_iter()
        .map(|folder| {
            folder
                .join(COMPAT_DATA)
                .join(game.id.to_string())
                .join(TOOL_PREFIX)
        })
        .find(|prefix| bottle::is_rosemary_prefix(prefix) && util::is_writable(prefix))
}

/// Every game the Steam installations have fully installed, by name.
pub fn installed() -> Vec<Game> {
    let mut seen = HashSet::new();
    let mut games = Vec::new();
    for root in roots() {
        for folder in library_folders(&root) {
            let Ok(entries) = std::fs::read_dir(folder.join("steamapps")) else {
                continue;
            };
            for entry in entries.flatten() {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if !(name.starts_with("appmanifest_") && name.ends_with(".acf")) {
                    continue;
                }
                let game = std::fs::read_to_string(entry.path())
                    .ok()
                    .and_then(|text| parse_manifest(&text, &folder, &root));
                if let Some(game) = game
                    && seen.insert(game.id)
                {
                    games.push(game);
                }
            }
        }
    }
    games.sort_by_key(|g| g.name.to_lowercase());
    games
}

/// The library folders of the Steam installation at `root`, itself first.
fn library_folders(root: &Path) -> Vec<PathBuf> {
    let text = ["steamapps/libraryfolders.vdf", "config/libraryfolders.vdf"]
        .iter()
        .find_map(|file| std::fs::read_to_string(root.join(file)).ok())
        .unwrap_or_default();
    unique(std::iter::once(root.to_path_buf()).chain(folders_in(&text)))
}

/// The folders `libraryfolders.vdf` lists.
fn folders_in(text: &str) -> Vec<PathBuf> {
    let root = vdf::parse(text);
    let Some(folders) = root.get("libraryfolders") else {
        return Vec::new();
    };
    folders
        .entries()
        .iter()
        .filter_map(|(_, folder)| folder.text("path"))
        .map(PathBuf::from)
        .collect()
}

/// The game an `appmanifest_<id>.acf` in `library` describes, if it is a
/// game and fully installed.
fn parse_manifest(text: &str, library: &Path, root: &Path) -> Option<Game> {
    let manifest = vdf::parse(text);
    let state = manifest.get("AppState")?;
    let id: u32 = state.text("appid")?.parse().ok()?;
    let flags: u64 = state.text("StateFlags")?.parse().ok()?;
    let install_dir = state.text("installdir").filter(|d| !d.is_empty())?;
    if flags & FULLY_INSTALLED == 0 || TOOLS.contains(&id) {
        return None;
    }
    Some(Game {
        id,
        name: state
            .text("name")
            .filter(|n| !n.is_empty())
            .unwrap_or(install_dir)
            .to_string(),
        dir: library.join("steamapps/common").join(install_dir),
        library: library.to_path_buf(),
        root: root.to_path_buf(),
    })
}

/// The bundle or Mac executable in `dir` best matching one of `names`.
pub fn find_program(dir: &Path, names: &[&str]) -> Option<PathBuf> {
    let mut bundles = Vec::new();
    let mut executables = Vec::new();
    collect_programs(dir, SEARCH_DEPTH, &mut bundles, &mut executables);
    let wanted: Vec<String> = names.iter().map(|n| simplify(n)).collect();
    let rank = |path: &PathBuf| {
        let stem = simplify(&path.file_stem().unwrap_or_default().to_string_lossy());
        let matches = !stem.is_empty()
            && wanted
                .iter()
                .any(|w| !w.is_empty() && (stem.contains(w.as_str()) || w.contains(&stem)));
        // A match first, then the shallowest, then by name.
        (!matches, path.components().count(), path.clone())
    };
    let best = |list: Vec<PathBuf>| list.into_iter().min_by_key(rank);
    best(bundles).or_else(|| best(executables))
}

fn collect_programs(dir: &Path, depth: u32, bundles: &mut Vec<PathBuf>, exes: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') || IGNORED_FOLDERS.contains(&name.as_ref()) {
            continue;
        }
        let path = entry.path();
        if apps::is_bundle(&path) {
            bundles.push(path);
        } else if path.is_dir() {
            if depth > 1 {
                collect_programs(&path, depth - 1, bundles, exes);
            }
        } else if is_executable(&path) && macho::is_macho(&path) {
            exes.push(path);
        }
    }
}

fn is_executable(path: &Path) -> bool {
    const ANY_EXECUTE: u32 = 0o111;
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & ANY_EXECUTE != 0)
}

/// Lowercase letters and digits only, to compare names with file names.
fn simplify(name: &str) -> String {
    name.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// The file a program runs: the executable inside a bundle, or itself.
pub fn executable(program: &Path) -> Option<PathBuf> {
    if apps::is_bundle(program) {
        apps::executable(program)
    } else {
        Some(program.to_path_buf())
    }
}

/// The processors a program has code for. A bundle whose executable is a
/// script, as some ports start their game through, counts the Mac
/// executables beside it.
pub fn architectures(program: &Path) -> Vec<Arch> {
    let Some(main) = executable(program) else {
        return Vec::new();
    };
    let archs = macho::architectures(&main);
    if !archs.is_empty() || !apps::is_bundle(program) {
        return archs;
    }
    let Ok(entries) = std::fs::read_dir(program.join("Contents/MacOS")) else {
        return Vec::new();
    };
    let mut archs: Vec<Arch> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| is_executable(p))
        .flat_map(|p| macho::architectures(&p))
        .collect();
    archs.sort();
    archs.dedup();
    archs
}

/// A kind of art Steam shows for a game.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Art {
    /// The portrait cover in the library's grid.
    Capsule,
    /// The wide banner at the top of a game's page.
    Hero,
    /// The game's logo, drawn over the hero.
    Logo,
}

impl Art {
    /// The file Steam caches it as, and serves it as.
    fn file(self) -> &'static str {
        match self {
            Art::Capsule => "library_600x900.jpg",
            Art::Hero => "library_hero.jpg",
            Art::Logo => "logo.png",
        }
    }

    /// The name, without extension, of art the user chose in Steam.
    fn custom_name(self, id: u32) -> String {
        match self {
            Art::Capsule => format!("{id}p"),
            Art::Hero => format!("{id}_hero"),
            Art::Logo => format!("{id}_logo"),
        }
    }
}

/// The art Steam shows for `game`: the user's own choice, or what Steam
/// has cached. None if Steam has neither.
pub fn local_art(game: &Game, kind: Art) -> Option<PathBuf> {
    custom_art(&game.root, &kind.custom_name(game.id)).or_else(|| cached_art(game, kind))
}

/// Art set in Steam with "Set Custom Artwork", kept per Steam account.
fn custom_art(root: &Path, name: &str) -> Option<PathBuf> {
    const EXTENSIONS: &[&str] = &["png", "jpg", "jpeg"];
    let users = std::fs::read_dir(root.join("userdata")).ok()?;
    users.flatten().find_map(|user| {
        let grid = user.path().join("config/grid");
        EXTENSIONS
            .iter()
            .map(|ext| grid.join(format!("{name}.{ext}")))
            .find(|p| p.is_file())
    })
}

/// Art in Steam's `librarycache`: in a folder per app, perhaps one level
/// further down, or in older Steam releases beside it, named for the app.
fn cached_art(game: &Game, kind: Art) -> Option<PathBuf> {
    let cache = game.root.join("appcache/librarycache");
    let folder = cache.join(game.id.to_string());
    let direct = folder.join(kind.file());
    if direct.is_file() {
        return Some(direct);
    }
    let nested = std::fs::read_dir(&folder).ok().and_then(|entries| {
        entries
            .flatten()
            .map(|e| e.path().join(kind.file()))
            .find(|p| p.is_file())
    });
    nested.or_else(|| {
        Some(cache.join(format!("{}_{}", game.id, kind.file()))).filter(|p| p.is_file())
    })
}

/// Art for `game` from Steam's servers, kept in Butter's cache. A game
/// without that art is remembered, so it is asked for once. Blocks.
pub fn download_art(game: &Game, kind: Art) -> Option<PathBuf> {
    let path = Paths::get()
        .steam_art()
        .join(format!("{}_{}", game.id, kind.file()));
    if let Ok(meta) = std::fs::metadata(&path) {
        // An empty file marks art Steam does not have.
        return (meta.len() > 0).then_some(path);
    }
    let url = format!("{ART_CDN}/{}/{}", game.id, kind.file());
    let bytes = crate::github::agent()
        .get(&url)
        .call()
        .ok()
        .and_then(|mut response| response.body_mut().read_to_vec().ok());
    std::fs::create_dir_all(path.parent()?).ok()?;
    crate::util::write_atomic(&path, bytes.as_deref().unwrap_or_default()).ok()?;
    bytes.is_some().then_some(path)
}

/// Steam's in-game overlay, which Steam loads into the games it starts. It
/// holds code for every processor Steam runs on.
pub fn overlay(root: &Path) -> Option<PathBuf> {
    const LIBRARY: &str = "gameoverlayrenderer.dylib";
    [
        root.join("Steam.AppBundle/Steam/Contents/MacOS"),
        PathBuf::from("/Applications/Steam.app/Contents/MacOS"),
    ]
    .into_iter()
    .map(|dir| dir.join(LIBRARY))
    .find(|p| p.is_file())
}

/// `paths` without repeats, the same folder reached two ways included.
fn unique(paths: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    paths
        .into_iter()
        .filter(|p| seen.insert(p.canonicalize().unwrap_or_else(|_| p.clone())))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::macho::tests::{thin, universal};
    use machish::spec::constants::{CPU_TYPE_ARM64, CPU_TYPE_X86_64};

    const MH_MAGIC_64: u32 = 0xfeed_facf;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("butter-steam-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_executable(path: &Path, bytes: &[u8]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn manifest(id: u32, name: &str, flags: u32, dir: &str) -> String {
        format!(
            "\"AppState\"\n{{\n\t\"appid\"\t\t\"{id}\"\n\t\"name\"\t\t\"{name}\"\n\
             \t\"StateFlags\"\t\t\"{flags}\"\n\t\"installdir\"\t\t\"{dir}\"\n}}\n"
        )
    }

    #[test]
    fn reads_installed_games_from_a_manifest() {
        let (library, root) = (Path::new("/lib"), Path::new("/steam"));
        let game = parse_manifest(&manifest(105600, "Terraria", 4, "Terraria"), library, root);
        assert_eq!(
            game,
            Some(Game {
                id: 105600,
                name: "Terraria".into(),
                dir: "/lib/steamapps/common/Terraria".into(),
                library: library.into(),
                root: root.into(),
            })
        );
    }

    #[test]
    fn skips_unfinished_installs_and_steam_tools() {
        let (library, root) = (Path::new("/lib"), Path::new("/steam"));
        let downloading = manifest(10, "Half-Life", 1026, "Half-Life");
        assert_eq!(parse_manifest(&downloading, library, root), None);
        let tools = manifest(228980, "Steamworks Common Redistributables", 4, "Redist");
        assert_eq!(parse_manifest(&tools, library, root), None);
    }

    #[test]
    fn lists_every_library_folder() {
        let text =
            r#""libraryfolders" { "0" { "path" "/a" } "1" { "path" "/Volumes/Games/Steam" } }"#;
        assert_eq!(
            folders_in(text),
            [PathBuf::from("/a"), PathBuf::from("/Volumes/Games/Steam")]
        );
    }

    #[test]
    fn prefers_the_bundle_named_for_the_game() {
        let dir = scratch("bundles");
        for bundle in ["CrashReporter.app", "HatinTimeGame.app"] {
            std::fs::create_dir_all(dir.join(bundle)).unwrap();
        }
        write_executable(&dir.join("tool"), &thin(MH_MAGIC_64, CPU_TYPE_X86_64));
        let found = find_program(&dir, &["A Hat in Time", "HatinTime"]);
        assert_eq!(found, Some(dir.join("HatinTimeGame.app")));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn finds_a_bare_executable_when_there_is_no_bundle() {
        let dir = scratch("bare");
        write_executable(
            &dir.join("osx/starbound"),
            &thin(MH_MAGIC_64, CPU_TYPE_ARM64),
        );
        write_executable(&dir.join("launch.sh"), b"#!/bin/sh\n");
        std::fs::create_dir_all(dir.join("__MACOSX/Other.app")).unwrap();
        assert_eq!(
            find_program(&dir, &["Starbound"]),
            Some(dir.join("osx/starbound"))
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn counts_executables_beside_a_launcher_script() {
        let dir = scratch("script");
        let bundle = dir.join("Terraria.app");
        write_executable(&bundle.join("Contents/MacOS/Terraria"), b"#!/bin/bash\n");
        write_executable(
            &bundle.join("Contents/MacOS/Terraria.bin.osx"),
            &universal(&[CPU_TYPE_X86_64, CPU_TYPE_ARM64]),
        );
        assert_eq!(macho::describe(&architectures(&bundle)), "Intel, ARM64");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn finds_the_steam_tools_prefix_but_not_protons() {
        let root = scratch("compat");
        let library = root.join("games");
        let game = Game {
            id: 7,
            name: "Seven".into(),
            dir: library.join("steamapps/common/Seven"),
            library: library.clone(),
            root: root.clone(),
        };
        // Proton's Wine prefix alone is not a Rosemary prefix.
        let pfx = library.join("steamapps/compatdata/7/pfx");
        std::fs::create_dir_all(pfx.join("drive_c")).unwrap();
        std::fs::write(pfx.join("system.reg"), b"WINE REGISTRY").unwrap();
        assert_eq!(tool_prefix(&game), None);
        // Rosemary makes its prefix beside Proton's once the game switches.
        std::fs::create_dir_all(pfx.join(".rosemary")).unwrap();
        assert_eq!(tool_prefix(&game), None, "not finished yet");
        std::fs::write(pfx.join(".rosemary/state.yaml"), b"version: 1\n").unwrap();
        assert_eq!(tool_prefix(&game), Some(pfx));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn finds_the_steam_tools_prefix_in_the_main_library() {
        let root = scratch("compat-main");
        let game = Game {
            id: 7,
            name: "Seven".into(),
            dir: root.join("other/steamapps/common/Seven"),
            library: root.join("other"),
            root: root.clone(),
        };
        let pfx = root.join("steamapps/compatdata/7/pfx");
        std::fs::create_dir_all(pfx.join(".rosemary")).unwrap();
        std::fs::write(pfx.join(".rosemary/state.yaml"), b"version: 1\n").unwrap();
        assert_eq!(tool_prefix(&game), Some(pfx));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn finds_art_in_either_cache_layout() {
        let root = scratch("art");
        let game = Game {
            id: 7,
            name: "Seven".into(),
            dir: root.join("steamapps/common/Seven"),
            library: root.clone(),
            root: root.clone(),
        };
        assert_eq!(local_art(&game, Art::Capsule), None);
        let cache = root.join("appcache/librarycache");
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::write(cache.join("7_library_600x900.jpg"), b"old").unwrap();
        assert_eq!(
            local_art(&game, Art::Capsule),
            Some(cache.join("7_library_600x900.jpg"))
        );
        std::fs::create_dir_all(cache.join("7/abc")).unwrap();
        std::fs::write(cache.join("7/abc/library_hero.jpg"), b"new").unwrap();
        assert_eq!(
            local_art(&game, Art::Hero),
            Some(cache.join("7/abc/library_hero.jpg"))
        );
        let grid = root.join("userdata/1/config/grid");
        std::fs::create_dir_all(&grid).unwrap();
        std::fs::write(grid.join("7p.png"), b"mine").unwrap();
        assert_eq!(local_art(&game, Art::Capsule), Some(grid.join("7p.png")));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
