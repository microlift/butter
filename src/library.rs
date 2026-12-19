//! The Library: the games Steam has installed, and how Butter runs each one.
//!
//! Every game runs under Rosemary. By default it runs with settings of its
//! own, kept in the Library's folder as a bottle, so a game has every option a
//! bottle has. Those settings use the prefix Rosemary's Steam tool made for
//! the game if there is one, so the game keeps the files it has when Steam
//! starts it; otherwise no prefix (`ROSEMARY_PREFIX=off`). A game can instead
//! run in one of the user's bottles. Either way it is one of the bottle's
//! programs, told its Steam app id.
//!
//! Steam's overlay is inserted with `DYLD_INSERT_LIBRARIES` into Rosemary,
//! a host process, never into the guest: the overlay is a universal library,
//! so on an ARM64 Mac Rosemary loads its ARM64 code, which draws over the
//! game whatever slice of it Rosemary runs.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::Context;
use serde::{Deserialize, Serialize};

use crate::bottle::{self, Backend, Bottle, Config, Program};
use crate::config::Paths;
use crate::macho::Arch;
use crate::steam::{self, Game};
use crate::util;

const FILE: &str = "games.toml";

/// Where Rosemary, a host process, is given the overlay. Rosemary reads the
/// guest's own `DYLD_` variables from `ROSEMARY_ENVIRON` only.
const OVERLAY_VARIABLE: &str = "DYLD_INSERT_LIBRARIES";

fn yes() -> bool {
    true
}

/// How Butter runs one game.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameSettings {
    /// One of the user's bottles to run it in; none runs it with its own
    /// settings.
    #[serde(default)]
    pub bottle: Option<String>,
    /// Run with its own settings in the prefix Rosemary's Steam tool made,
    /// if there is one, rather than with no prefix.
    #[serde(default = "yes")]
    pub steam_prefix: bool,
    /// The program to start, in place of the one Butter found.
    #[serde(default)]
    pub program: Option<PathBuf>,
    #[serde(default)]
    pub args: Vec<String>,
    /// The slice of a universal program Rosemary runs.
    #[serde(default)]
    pub slice: Backend,
    /// Insert Steam's overlay into Rosemary.
    #[serde(default = "yes")]
    pub overlay: bool,
}

impl Default for GameSettings {
    fn default() -> GameSettings {
        GameSettings {
            bottle: None,
            steam_prefix: true,
            program: None,
            args: Vec::new(),
            slice: Backend::Auto,
            overlay: true,
        }
    }
}

/// What a choice of slice is called: the backend Rosemary runs it with
/// decides which slice of a universal program runs.
pub fn slice_label(slice: Backend) -> String {
    match slice {
        Backend::Auto => "Automatic".into(),
        Backend::Native => match Arch::host() {
            Some(arch) => format!("{} (Native)", arch.label()),
            None => "Native".into(),
        },
        Backend::Emulated => "Intel (Emulated)".into(),
    }
}

/// Every game's settings, by app id.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default)]
    games: BTreeMap<String, GameSettings>,
}

impl Settings {
    pub fn load() -> Settings {
        std::fs::read_to_string(Paths::get().library().join(FILE))
            .ok()
            .and_then(|text| toml::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> anyhow::Result<()> {
        let dir = Paths::get().library();
        std::fs::create_dir_all(&dir)?;
        util::write_atomic(&dir.join(FILE), toml::to_string_pretty(self)?.as_bytes())
    }

    pub fn game(&self, id: u32) -> GameSettings {
        self.games.get(&id.to_string()).cloned().unwrap_or_default()
    }

    pub fn set_game(&mut self, id: u32, settings: GameSettings) {
        if settings == GameSettings::default() {
            self.games.remove(&id.to_string());
        } else {
            self.games.insert(id.to_string(), settings);
        }
    }
}

/// Change one game's settings and save them.
pub fn update_game(
    id: u32,
    change: impl FnOnce(&mut GameSettings),
) -> anyhow::Result<GameSettings> {
    let mut settings = Settings::load();
    let mut game = settings.game(id);
    change(&mut game);
    settings.set_game(id, game.clone());
    settings.save()?;
    Ok(game)
}

/// The game's own settings, in the prefix `settings` choose, and whether
/// they differ from what is saved. Ones not saved yet start with `runner`.
fn own_bottle(entry: &Entry, settings: &GameSettings, runner: Option<String>) -> (Bottle, bool) {
    let id = bottle::game_id(entry.game.id);
    let (mut bottle, unsaved) = match bottle::load(&id) {
        Some(bottle) => (bottle, false),
        None => (new_own_bottle(&entry.game, runner), true),
    };
    let moved = use_prefix(&mut bottle, entry, settings);
    (bottle, unsaved || moved)
}

fn new_own_bottle(game: &Game, runner: Option<String>) -> Bottle {
    Bottle {
        id: bottle::game_id(game.id),
        dir: bottle::game_dir(game.id),
        config: Config::new(&game.name, runner),
    }
}

/// Run the game's own settings in the prefix Rosemary's Steam tool made, if
/// `settings` want it and there is one, else with no prefix. Returns whether
/// anything changed.
fn use_prefix(bottle: &mut Bottle, entry: &Entry, settings: &GameSettings) -> bool {
    let prefix = entry.steam_prefix.clone().filter(|_| settings.steam_prefix);
    let unprefixed = prefix.is_none();
    let config = &mut bottle.config;
    if config.prefix == prefix && config.unprefixed == unprefixed {
        return false;
    }
    config.prefix = prefix;
    config.unprefixed = unprefixed;
    true
}

/// The bottle `entry`'s game runs in, as `settings` say, with the game as
/// one of its programs, and whether it needs saving. None if `settings`
/// name a bottle that no longer exists.
pub fn bottle_for(
    entry: &Entry,
    settings: &GameSettings,
    runner: Option<String>,
) -> Option<(Bottle, bool)> {
    let (mut bottle, changed) = match &settings.bottle {
        Some(id) => (bottle::load(id)?, false),
        None => own_bottle(entry, settings, runner),
    };
    let linked = link(&mut bottle, entry, settings);
    Some((bottle, changed || linked))
}

/// Steam's overlay library, and the processors it has code for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Overlay {
    pub path: PathBuf,
    pub archs: Vec<Arch>,
}

impl Overlay {
    /// The overlay of the Steam installation at `root`. Blocks.
    pub fn find(root: &Path) -> Option<Overlay> {
        let path = steam::overlay(root)?;
        let archs = crate::macho::architectures(&path);
        Some(Overlay { path, archs })
    }

    /// Whether Rosemary, which runs as this computer's own processor, can
    /// load it.
    pub fn is_usable(&self) -> bool {
        Arch::host().is_some_and(|host| self.archs.contains(&host))
    }
}

/// A game as the Library shows it.
#[derive(Debug, Clone)]
pub struct Entry {
    pub game: Game,
    /// The program it starts: the user's choice, or the one Butter found.
    pub program: Option<PathBuf>,
    /// The processors the program has code for.
    pub archs: Vec<Arch>,
    /// The overlay of the Steam installation the game belongs to.
    pub overlay: Option<Overlay>,
    /// The prefix Rosemary's Steam tool made for the game.
    pub steam_prefix: Option<PathBuf>,
}

impl Entry {
    /// What Butter finds for `game`. Blocks: it reads the game's folder.
    pub fn new(game: Game, settings: &GameSettings, overlay: Option<Overlay>) -> Entry {
        let program = settings.program.clone().or_else(|| game.find_program());
        let archs = program
            .as_deref()
            .map(steam::architectures)
            .unwrap_or_default();
        let steam_prefix = steam::tool_prefix(&game);
        Entry {
            game,
            program,
            archs,
            overlay,
            steam_prefix,
        }
    }

    /// The overlay Rosemary can load.
    pub fn usable_overlay(&self) -> Option<&Overlay> {
        self.overlay.as_ref().filter(|o| o.is_usable())
    }
}

/// Every installed game, with the program it starts. Blocks: it reads each
/// game's folder.
pub fn scan() -> Vec<Entry> {
    let settings = Settings::load();
    let mut overlays: BTreeMap<PathBuf, Option<Overlay>> = BTreeMap::new();
    steam::installed()
        .into_iter()
        .map(|game| {
            let overlay = overlays
                .entry(game.root.clone())
                .or_insert_with(|| Overlay::find(&game.root))
                .clone();
            let own = settings.game(game.id);
            Entry::new(game, &own, overlay)
        })
        .collect()
}

/// Make `entry`'s game one of `bottle`'s programs, started as `settings`
/// say and told its app id. Returns whether anything changed.
fn link(bottle: &mut Bottle, entry: &Entry, settings: &GameSettings) -> bool {
    let Some(program) = &entry.program else {
        return false;
    };
    let wanted = Program {
        name: entry.game.name.clone(),
        path: program.clone(),
        args: settings.args.clone(),
        backend: settings.slice,
        steam_app: Some(entry.game.id),
    };
    let programs = &mut bottle.config.programs;
    match programs
        .iter_mut()
        .find(|p| p.steam_app == Some(entry.game.id))
    {
        Some(existing)
            if existing.path == wanted.path
                && existing.args == wanted.args
                && existing.backend == wanted.backend =>
        {
            false
        }
        Some(existing) => {
            // Keep the name the user gave it on the bottle's page.
            existing.path = wanted.path;
            existing.args = wanted.args;
            existing.backend = wanted.backend;
            true
        }
        None => {
            programs.push(wanted);
            true
        }
    }
}

/// `rosemary run` for the game in `bottle`, with Steam's overlay in Rosemary
/// if `settings` ask for it.
pub fn command(bottle: &Bottle, entry: &Entry, settings: &GameSettings) -> anyhow::Result<Command> {
    let program = entry
        .program
        .as_deref()
        .context("Butter found no Mac program in this game's folder; choose one")?;
    let mut command = bottle.run_command(program, &settings.args, settings.slice)?;
    if let Some(overlay) = entry.usable_overlay().filter(|_| settings.overlay) {
        command.env(OVERLAY_VARIABLE, &overlay.path);
    }
    Ok(command)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry() -> Entry {
        Entry {
            game: Game {
                id: 105600,
                name: "Terraria".into(),
                dir: "/steam/steamapps/common/Terraria".into(),
                library: "/steam".into(),
                root: "/steam".into(),
            },
            program: Some("/g/Terraria.app".into()),
            archs: vec![Arch::X86_64, Arch::Arm64],
            overlay: None,
            steam_prefix: None,
        }
    }

    #[test]
    fn games_overlay_by_default_and_forget_default_settings() {
        let mut settings: Settings = toml::from_str("[games.7]\nslice = \"emulated\"\n").unwrap();
        assert!(settings.game(7).overlay);
        assert_eq!(settings.game(7).slice, Backend::Emulated);
        settings.set_game(7, GameSettings::default());
        assert!(settings.games.is_empty());
    }

    #[test]
    fn own_settings_have_no_prefix_without_a_steam_prefix() {
        let mut bottle = new_own_bottle(&entry().game, Some("r".into()));
        assert!(use_prefix(&mut bottle, &entry(), &GameSettings::default()));
        assert!(bottle.config.unprefixed);
        assert_eq!(bottle.id, "@game-105600");
        assert_eq!(bottle.config.runner.as_deref(), Some("r"));
    }

    #[test]
    fn own_settings_use_the_steam_prefix_unless_told_not_to() {
        let pfx = PathBuf::from("/steam/steamapps/compatdata/105600/pfx");
        let entry = Entry {
            steam_prefix: Some(pfx.clone()),
            ..entry()
        };
        let mut bottle = new_own_bottle(&entry.game, None);
        let mut settings = GameSettings::default();
        assert!(use_prefix(&mut bottle, &entry, &settings));
        assert!(!bottle.config.unprefixed);
        assert_eq!(bottle.prefix(), pfx);
        assert!(!use_prefix(&mut bottle, &entry, &settings));

        settings.steam_prefix = false;
        assert!(use_prefix(&mut bottle, &entry, &settings));
        assert!(bottle.config.unprefixed && bottle.config.prefix.is_none());
    }

    #[test]
    fn rosemary_loads_only_an_overlay_for_this_computer() {
        let overlay = |archs: Vec<Arch>| Overlay {
            path: "/o.dylib".into(),
            archs,
        };
        assert!(overlay(vec![Arch::X86_64, Arch::Arm64]).is_usable());
        let foreign = match Arch::host() {
            Some(Arch::Arm64) => Arch::X86_64,
            _ => Arch::Arm64,
        };
        assert!(!overlay(vec![foreign]).is_usable());
    }

    #[test]
    fn linking_adds_the_game_to_a_bottle_once() {
        let mut bottle = Bottle {
            id: "b".into(),
            dir: "/b".into(),
            config: Config::new("B", None),
        };
        let mut settings = GameSettings::default();
        assert!(link(&mut bottle, &entry(), &settings));
        assert!(!link(&mut bottle, &entry(), &settings));
        settings.slice = Backend::Emulated;
        settings.args = vec!["-x".into()];
        assert!(link(&mut bottle, &entry(), &settings));
        let programs = &bottle.config.programs;
        assert_eq!(programs.len(), 1);
        assert_eq!(programs[0].steam_app, Some(105600));
        assert_eq!(programs[0].backend, Backend::Emulated);
        assert_eq!(programs[0].args, ["-x"]);
    }
}
