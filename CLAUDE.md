# CLAUDE.md

This file provides guidance to AI agents when working with code in this repository.

## What this is

Butter manages [Rosemary](https://github.com/microlift/rosemary) runners and prefixes, the way Bottles manages Wine. It
is a GTK 4 and libadwaita application written in Rust. Its main concepts are:

* **Runners** — builds of Rosemary: official releases, builds compiled from source, or a `rosemary` binary the user
  supplies.
* **Bottles** — Rosemary prefixes, each with its own Darwin filesystem, runner, settings and environment variables.
* **Applications** and **shortcuts** — `.app` bundles found in a bottle (or added by hand), and desktop entries that
  launch them and register their URL schemes and document types.
* **Plugins** — Python actions that Butter shows and runs (see below).

## Build, test, and run

Run the commands below with `nix develop --command ...` on NixOS hosts.

```sh
cargo run                                                    # run Butter
cargo build --release --locked                               # what `make` does
cargo test                                                   # Rust tests
cargo test -- --ignored build_real_release --nocapture       # build a real Rosemary release (slow, network)
cargo test -- --ignored install_real_binary --nocapture      # install a real official build (network)
cargo fmt --check
cargo clippy --all-targets -- -D warnings
python3 -m unittest discover -s sdk/python/tests             # Python plugin SDK
python3 -m unittest discover -s plugins/roblox/tests         # Roblox plugin
nix flake check                                              # package, clippy and fmt checks
```

`make check` also validates the desktop file and AppStream metainfo. The environment variables that make the ignored
tests skip downloads (`BUTTER_TEST_ARCHIVE`, `BUTTER_TEST_TOOL_ARCHIVE`, etc.) are documented in
`docs/development.md`. The Flatpak manifest lives in `build-aux/io.github.microlift.butter.yml`; build instructions are
in `README.md` and `docs/building.md`.

Rust 2024 edition, requires Rust 1.88+.

## Documentation

User-facing behavior is documented in `docs/` — check there before reasoning about existing behavior, and update it
when you change something it describes:

* `docs/how-it-works.md` — the supervisor, process management, application discovery, shortcuts, and how runners are
  installed or built.
* `docs/data-layout.md` — where runners, bottles, logs and settings live on disk.
* `docs/flatpak.md` — sandbox permissions and onboarding.
* `docs/building.md`, `docs/development.md` — building, Nix, and tests.

## Source layout

Everything is one crate in `src/`.

* **`main.rs`** — the entry point. It dispatches `butter --supervise` to the supervisor before starting GTK.
* **`supervisor.rs`** — the keeper process (`butter --supervise`) that starts every program: a child subreaper that
  gives the program a pseudo-terminal, copies its output to Butter and to a log, and leaves a record in the bottle's
  `run/` directory so a later Butter can reattach. **Butter never starts `rosemary run` directly.** `procs.rs` walks
  the process tree below the keepers and signals through pidfds — never find or kill processes by name or bare pid.
* **`runner.rs`, `toolchain.rs`, `github.rs`** — listing, installing and building Rosemary runners from GitHub
  releases.
* **`bottle.rs`, `apps.rs`, `shortcuts.rs`, `icons.rs`** — bottles, application discovery from `Info.plist`, desktop
  shortcuts and `.icns` conversion.
* **`steam/`, `library.rs`, `macho.rs`** — the Library: Steam's installed games read from its manifests, their art,
  Mach-O architectures (through Rosemary's `machish`), and running them under Rosemary with their own prefix-less settings or in a bottle.
* **`plugins.rs`** — the plugin host. A plugin is a folder with a `plugin.toml` manifest and a Python entry point
  using the `butter` module in `sdk/python/`; each action runs in its own `python3` process talking JSON lines over
  stdio. `plugins/` holds the built-in plugins (currently Roblox). Changes to the protocol must keep `plugins.rs`,
  the Python SDK and its tests in step.
* **`ui/`** — the interface. Widgets are built in code (no `.ui`/Blueprint files); each page owns its widgets and
  rebuilds its lists from disk when told something changed.
* **`data/`** — the desktop file, metainfo, app icons and the bundled Adwaita icons compiled into the GResource by
  `build.rs`. A new icon used by the UI must be added to `data/icons/bundled/` and `data/butter.gresource.xml`.

## Coding conventions

* `rustfmt` defaults: 4-space indent, `snake_case` for modules/functions/variables, `PascalCase` for types,
  `SCREAMING_SNAKE_CASE` for constants.
* Never block the GTK main thread on I/O, network or child processes. Do the work on a thread or in a child process
  and send results back (e.g. over `async-channel`).
* Follow the GNOME HIG and use libadwaita widgets and styles rather than hand-rolled equivalents.
* User-visible text — UI strings, settings subtitles, docs — is plain, short English that says what something does
  for the user. Match the tone of existing strings and `docs/`.
* Comments should be short, ASCII-only, and explain *why* a constraint exists — not narrate what the code does.
* Simplicity, correctness, and self-explanatory code are prioritized over everything else. Do not write
  program-specific hacks in Butter itself; behavior specific to one application belongs in a plugin.
* Do not write entire paragraphs worth of comments — if code needs heavy commenting, consider if the approach could be
  more self-explanatory. Module-level `//!` docs explaining a subsystem's design are welcome.
* Do not use "magic numbers". Assign constants or enums where appropriate.
* Butter treats Rosemary as an external program: it talks to it through its command line and environment variables.
  When adding a setting for a Rosemary option, check Rosemary's `docs/usage.md` for its exact name and meaning rather
  than guessing.

## Testing conventions

* Unit tests live beside the code (`#[cfg(test)]`); integration tests live in `tests/`. Python tests live in a
  `tests/` directory beside the code they test and use `unittest` with Butter and network services faked.
* Name tests for observable behavior, e.g. `escapes_markup_and_drops_html`.
* Tests that need the network or build real runners are `#[ignore]`d; a green `cargo test` does not cover them.
* Do not make giant "mega tests". Keep tests focused on the behavior they check.

## Commits and PRs

Commit messages are short imperative sentences describing the user-visible change, e.g. `Add a Getting Started tour
for new users`, `Resume Rosemary builds interrupted by Butter quitting`. Keep commits narrowly focused. PRs should
explain the behavior change and how it was verified; link relevant issues. For UI changes, include screenshots.

Keep PRs small enough for a human to reasonably review. Before a big rework or a change touching a large part of
existing code is finalized into a PR, tell your user early (once, briefly, without blocking the work) that it is worth
a short note to the maintainers about *what* they plan to change and *why*, since someone else may already be working
on it. This is a courtesy, not an approval gate; experimenting locally never needs permission.

ALWAYS ensure that you abide by the Rosemary AI policy, which also covers Butter:
<https://github.com/microlift/rosemary/blob/main/AI_TOOL_POLICY.md>.

NEVER list any agent, model, or tool (AI-powered or otherwise) in a "co-authored-by" annotation in a commit message.
Only human contributors can be authors and accept the associated accountability.
