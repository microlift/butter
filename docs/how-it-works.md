# How Butter works

## How programs are run

Butter never starts `rosemary run` directly. It starts a small keeper first,
a copy of Butter itself run as `butter --supervise`, and the keeper starts
the program:

- The keeper is a child subreaper. Everything the program starts stays
  below it in the process tree, even daemons that detach, such as
  Rosemary's process server. To list a bottle's processes, or to kill them
  all, Butter walks down from its keepers. It never guesses by process name,
  and it signals through a pidfd, so a recycled pid is never hit by mistake.
- The program gets a pseudo-terminal of its own. To the program, its output
  goes to an ordinary terminal, with colours and line editing. The keeper
  copies that output to Butter, which shows it in the Process Manager with
  VTE, and to a log in `logs/`. What you type in the Process Manager is sent
  back to the program. `logs/last-run.log` points at the newest log.
- Programs outlive Butter. If you quit Butter, they keep running and their
  output still goes to the log. Each keeper leaves a record in the bottle's
  `run/` directory, so the next Butter finds them again and follows their
  logs.

In the Process Manager, the stop button asks the focused process to quit
(SIGTERM). Its icon then shows a warning, and pressing it again kills the
process at once (SIGKILL). Other signals are in the menu beside it.

The power button in the header stops the whole bottle:

- **Stop** runs `rosemary server --stop`, which asks the bottle's Rosemary
  server to shut down cleanly.
- **Force Stop** sends SIGKILL to every process Butter started in the bottle,
  and to everything those processes started.

## How applications are found

A bottle's page lists the `.app` bundles in its `/Applications`, in the
folders inside it (such as `/Applications/Utilities`), and in each user's
`~/Applications`. Butter watches those folders, so an app an installer puts
there appears on its own. Programs added by hand are listed with them; adding
or customizing an installed app keeps its own arguments and backend.

For each bundle, Butter reads `Contents/Info.plist`, in XML or binary form:

- The name is `CFBundleDisplayName`, then `CFBundleName`, then the folder's.
- The icon is the `.icns` file `CFBundleIconFile` (or `CFBundleIconName`)
  names in `Contents/Resources`. Butter takes its largest image up to
  512 pixels, PNG or the older run-length encoded kind, and caches it as a
  PNG.
- The links it opens are the schemes in `CFBundleURLTypes`.
- The files it opens are its `CFBundleDocumentTypes`. Their MIME types come
  from `CFBundleTypeMIMETypes`, from the types the app declares itself
  (`UTExportedTypeDeclarations` and `UTImportedTypeDeclarations`), from
  Apple's common types, and from `CFBundleTypeExtensions` through the shared
  MIME database. Abstract types, such as `public.data`, are left out, and so
  are types the app only knows of (role `None`).

## How shortcuts work

**Create Shortcut** asks the desktop, through the
[Dynamic Launcher portal](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.DynamicLauncher.html),
to add the application to its applications menu. The desktop shows a dialog
where you confirm it, and can rename it. The desktop entry:

- runs `butter --run <bottle> [--backend B] [--arg A]... <app> %U`;
- lists the app's types and `x-scheme-handler/<scheme>` for its schemes in
  `MimeType=`, so the desktop offers it for those files and links;
- gets a category from `LSApplicationCategoryType`, such as Game.

`butter --run` starts the app the way its Run button does, so it shows up in
the Process Manager. If Butter is open, the open Butter starts it. If not,
Butter starts it without opening a window, and quits once it ends. A window
only opens if something went wrong.

The links and files the desktop passes are given to the app as URLs, which
Rosemary hands to `-[NSApplicationDelegate application:openURLs:]`. Links
are passed unchanged, and the first is also given to Rosemary as
`-protocolString`, `-protocolUrl` and `-protocolUri`, which it puts in
`NSArgumentDomain` as macOS does for launch arguments; `Info.plist` does not
say which one an application reads. A file inside the bottle becomes a `file:` URL of its
path there, and any other file one under `/Volumes/Host`, where the bottle
sees the host's files.

Shortcuts are removed from an application's menu, and all of a bottle's are
removed when it is deleted. Outside the Flatpak, if the portal is missing,
Butter writes the desktop entry into `~/.local/share/applications` itself.

## How the Library finds and runs Steam games

The Library tab lists the games the Steam client on this computer has
installed. Butter only reads Steam's files:

- Steam is looked for in `~/Library/Application Support/Steam` on macOS, and
  in `~/.steam/steam`, `~/.local/share/Steam` and Steam's Flatpak elsewhere.
  Its library folders are the ones `steamapps/libraryfolders.vdf` lists.
- A game is listed if a library folder has an `appmanifest_<id>.acf` for it
  that says it is fully installed. Steam's own tools, such as the Steamworks
  redistributables, are left out.
- The program a game starts is the `.app` bundle in its folder, or else a
  Mac executable, looked for two folders deep. If there are several, the one
  named most like the game wins. You can choose another on the game's page.
- The tags on each cover, such as "Intel, ARM64", are the processors the
  program has code for, read from its Mach-O header with Rosemary's `machish`.
  A bundle whose executable is a launcher script counts the Mac executables
  beside it.
- Covers are the art Steam shows: what you set with "Set Custom Artwork", or
  Steam's own cached copy in `appcache/librarycache`. Art Steam hasn't
  cached is downloaded from Steam's servers once.

Every game runs under Rosemary, under a keeper like any other program. By
default it runs with settings of its own, kept with the game, that are a
bottle: **Rosemary Settings** on the game's page has every option a bottle
has: the runner, backend, Rosemary's emulation tuning, graphics and
environment variables. Those settings run the game in one of two places:

- **Rosemary's Steam Prefix**, on Linux, if the game has been played through
  Rosemary's Steam compatibility tool. The tool keeps a prefix for each game
  in `steamapps/compatdata/<app id>/pfx`, so the game has the same saves and
  settings in Butter as in Steam. Proton keeps its Wine prefix in that same
  folder, so it only counts as Rosemary's once Rosemary has finished making a
  prefix there (it has `.rosemary/state.yaml`). Butter must be able to write
  to it, which the Flatpak's read-only Steam Integration does not allow.
  This is the default whenever there is one.
- **No Prefix** otherwise. Rosemary runs it with `ROSEMARY_PREFIX=off`, so it
  sees this computer's files as when Steam starts it on a Mac.

A game can run in one of your bottles instead: choose one in **Runs In**, or
make one with **New Bottle for This Game**, and its settings are the
bottle's.

Either way the game becomes one of the bottle's programs, tied to its Steam
app id. A program tied to a Steam app id, which you can also set on any
program you add to a bottle, is told the id (`SteamAppId`, `SteamGameId` and
`SteamOverlayGameId`) through `ROSEMARY_ENVIRON`, and Rosemary's Steam bridge
is told it too.

**Preferred Slice** chooses which part of a universal program Rosemary runs:
Automatic runs this computer's own if there is one, and the others pass
Rosemary `--native` or `--emulated`, to run the ARM64 or the Intel code.

If **Steam Overlay** is on, Steam's `gameoverlayrenderer.dylib` is put in
`DYLD_INSERT_LIBRARIES` for Rosemary itself, not for the game. The overlay
is a universal library and Rosemary is this computer's own kind of process,
so on an ARM64 Mac it loads the overlay's ARM64 code, which draws over the
game whichever slice of it Rosemary runs. The keeper passes `DYLD_` variables
to Rosemary alone, so they never load into the keeper.

## How an official build is installed

Each Rosemary release attaches a Steam compatibility tool,
`rosemary-steam-tool-<version>-<arch>.tar.zst` (Butter falls back to the
larger `.tar.gz` when a release has no `.tar.zst`). It contains the same
self-contained bundle as the release's AppImage: Rosemary, the SDL 3, OpenAL
and other libraries it needs (often newer than the host's), and a glibc for
hosts whose own is too old. It runs outside Steam too. The only thing it
takes from the host is the OpenGL or Vulkan driver, and the Flatpak gets that
from its runtime.

1. Butter downloads the archive for this computer's architecture.
2. It checks the archive's SHA-256 against the digest GitHub reports, or
   against the release's `SHA256SUMS`. Nothing is installed if they differ.
3. It unpacks the tool into `runners/rosemary-<tag>-official/Rosemary/`.
4. It writes `bin/rosemary`, a launcher that does what the tool's
   `rosemary-steam` script does: it undoes the Steam runtime's environment
   (if Butter was started from Steam), then runs the bundle's
   `bin/rosemary`. That launcher picks the host's or the bundled glibc and
   puts the bundled libraries first. Butter runs it like any other runner and
   sets the prefix itself.

## How a runner is built from source

1. Butter downloads the tag's source archive from GitHub.
2. It reads the Rust version the release needs, from `rust-version` in its
   `Cargo.toml` or from its README. It then picks a toolchain that is new
   enough. If Butter's own toolchain is too old, Butter updates it.
3. It runs `cargo build --locked --bin rosemary` with the `release` profile, or
   with Rosemary's `fullnative` profile if you choose **Optimized for this
   CPU** in Preferences. All builds share one target directory, so a later
   release compiles only what changed.
4. It installs the binary as `runners/rosemary-<tag>/bin/rosemary`.

Release information comes from the GitHub API. The list is cached for 15
minutes. If GitHub can't be reached, Butter shows the list it fetched last.
