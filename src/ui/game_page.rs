//! One game in the Library: its art, where and how Rosemary runs it.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gtk::glib;

use crate::bottle::{self, Backend, Bottle};
use crate::library::{self, Entry, GameSettings};
use crate::macho::{self, Arch};
use crate::runner;
use crate::steam::Art;
use crate::ui::library_page::load_art;
use crate::ui::{self, new_bottle, program_dialog, window::Window};

/// The hero banner's height, and the size its art is decoded at.
const HERO_HEIGHT: i32 = 240;
const HERO_ART: (i32, i32) = (1920, 620);
/// The largest the logo is drawn over the hero.
const LOGO_ART: (i32, i32) = (320, 120);
/// Art is decoded at this many times its size on screen, for HiDPI screens.
const ART_SCALE: i32 = 2;
const CONTENT_WIDTH: i32 = 720;
const SPACING: i32 = 24;

/// Where the Runs In row runs the game.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Choice {
    /// Its own settings, with no prefix.
    NoPrefix,
    /// Its own settings, in the prefix Rosemary's Steam tool made.
    SteamPrefix,
    /// One of the user's bottles, by id.
    Bottle(String),
}

#[derive(Clone)]
pub struct GamePage(Rc<Inner>);

struct Inner {
    page: adw::NavigationPage,
    window: Window,
    entry: RefCell<Entry>,
    /// What each choice of the Runs In row stands for.
    choices: RefCell<Vec<Choice>>,
    /// Set while Butter changes the rows, so they are not saved back.
    syncing: Cell<bool>,
    subtitle: gtk::Label,
    play: gtk::Button,
    runs_in: adw::ComboRow,
    rosemary: adw::ActionRow,
    program: adw::ActionRow,
    reset_program: gtk::Button,
    args: adw::EntryRow,
    slice: adw::ComboRow,
    overlay: adw::SwitchRow,
}

impl GamePage {
    pub fn new(window: &Window, entry: Entry) -> GamePage {
        let game = entry.game.clone();
        let hero = gtk::Picture::builder()
            .content_fit(gtk::ContentFit::Cover)
            .can_shrink(true)
            .height_request(HERO_HEIGHT)
            .build();
        let logo = gtk::Picture::builder()
            .content_fit(gtk::ContentFit::Contain)
            .halign(gtk::Align::Start)
            .valign(gtk::Align::End)
            .width_request(LOGO_ART.0)
            .height_request(LOGO_ART.1)
            .margin_start(SPACING)
            .margin_bottom(SPACING)
            .can_shrink(true)
            .build();
        let banner = gtk::Overlay::builder().child(&hero).visible(false).build();
        banner.add_overlay(&logo);

        let title = gtk::Label::builder()
            .label(&game.name)
            .wrap(true)
            .xalign(0.0)
            .build();
        title.add_css_class("title-1");
        let subtitle = gtk::Label::builder().xalign(0.0).wrap(true).build();
        subtitle.add_css_class("dim-label");
        let names = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .hexpand(true)
            .build();
        names.append(&title);
        names.append(&subtitle);
        let play = gtk::Button::builder()
            .label("_Play")
            .use_underline(true)
            .valign(gtk::Align::Center)
            .build();
        play.add_css_class("pill");
        play.add_css_class("suggested-action");
        let heading = gtk::Box::builder().spacing(12).build();
        heading.append(&names);
        heading.append(&play);

        let runs_in = adw::ComboRow::builder()
            .title("Runs In")
            .subtitle("With settings of its own, or in one of your bottles")
            .build();
        let rosemary = adw::ActionRow::builder()
            .title("Rosemary Settings")
            .activatable(true)
            .build();
        rosemary.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        let new_bottle_row = adw::ActionRow::builder()
            .title("New Bottle for This Game…")
            .activatable(true)
            .build();
        new_bottle_row.add_prefix(&gtk::Image::from_icon_name("list-add-symbolic"));
        let run_group = adw::PreferencesGroup::builder().title("Running").build();
        run_group.add(&runs_in);
        run_group.add(&rosemary);
        run_group.add(&new_bottle_row);

        let program = adw::ActionRow::builder()
            .title("Program")
            .subtitle_selectable(true)
            .build();
        let reset_program =
            ui::icon_button("edit-clear-all-symbolic", "Use the Program Butter Found");
        let choose_app = ui::icon_button("folder-open-symbolic", "Choose App Bundle…");
        let choose_exe = ui::icon_button("application-x-executable-symbolic", "Choose Executable…");
        program.add_suffix(&reset_program);
        program.add_suffix(&choose_app);
        program.add_suffix(&choose_exe);
        let args = adw::EntryRow::builder()
            .title("Arguments")
            .show_apply_button(true)
            .build();
        let labels: Vec<String> = Backend::ALL
            .iter()
            .map(|b| library::slice_label(*b))
            .collect();
        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
        let slice = ui::combo_row(
            "Preferred Slice",
            Some("Which code of a universal program Rosemary runs"),
            &labels,
            0,
        );
        let overlay = adw::SwitchRow::builder().title("Steam Overlay").build();
        let launch_group = adw::PreferencesGroup::builder().title("Starting").build();
        launch_group.add(&program);
        launch_group.add(&args);
        launch_group.add(&slice);
        launch_group.add(&overlay);

        let folder = adw::ActionRow::builder()
            .title("Install Folder")
            .subtitle(glib::markup_escape_text(&game.dir.display().to_string()))
            .activatable(true)
            .build();
        folder.add_suffix(&gtk::Image::from_icon_name("folder-open-symbolic"));
        let app_id = adw::ActionRow::builder()
            .title("Steam App ID")
            .subtitle(game.id.to_string())
            .subtitle_selectable(true)
            .build();
        let game_group = adw::PreferencesGroup::builder().title("Game").build();
        game_group.add(&folder);
        game_group.add(&app_id);

        let body = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(SPACING)
            .margin_top(SPACING)
            .margin_bottom(SPACING)
            .margin_start(12)
            .margin_end(12)
            .build();
        body.append(&heading);
        body.append(&run_group);
        body.append(&launch_group);
        body.append(&game_group);
        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        content.append(&banner);
        content.append(
            &adw::Clamp::builder()
                .maximum_size(CONTENT_WIDTH)
                .child(&body)
                .build(),
        );

        let processes = ui::icon_button("utilities-terminal-symbolic", "Process Manager");
        let header = adw::HeaderBar::new();
        header.pack_end(&processes);
        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&header);
        toolbar.set_content(Some(
            &gtk::ScrolledWindow::builder()
                .child(&content)
                .hscrollbar_policy(gtk::PolicyType::Never)
                .build(),
        ));
        let page = adw::NavigationPage::builder()
            .title(&game.name)
            .tag(format!("game:{}", game.id))
            .child(&toolbar)
            .build();

        let this = GamePage(Rc::new(Inner {
            page,
            window: window.clone(),
            entry: RefCell::new(entry),
            choices: RefCell::default(),
            syncing: Cell::new(false),
            subtitle,
            play,
            runs_in,
            rosemary,
            program,
            reset_program,
            args,
            slice,
            overlay,
        }));
        this.load_banner(&banner, &hero, &logo);
        this.connect(
            &new_bottle_row,
            &processes,
            &folder,
            &choose_app,
            &choose_exe,
        );
        this.0
            .args
            .set_text(&program_dialog::join_args(&this.settings().args));
        this.refresh_choices();
        this.refresh();
        this
    }

    pub fn widget(&self) -> &adw::NavigationPage {
        &self.0.page
    }

    fn weak(&self) -> Weak<Inner> {
        Rc::downgrade(&self.0)
    }

    fn window(&self) -> &Window {
        &self.0.window
    }

    fn entry(&self) -> Entry {
        self.0.entry.borrow().clone()
    }

    fn settings(&self) -> GameSettings {
        library::Settings::load().game(self.entry().game.id)
    }

    /// Change the game's settings and save them; the saved settings, or
    /// None if they could not be saved.
    fn edit(&self, change: impl FnOnce(&mut GameSettings)) -> Option<GameSettings> {
        match library::update_game(self.entry().game.id, change) {
            Ok(settings) => Some(settings),
            Err(e) => {
                self.window()
                    .error(format!("Could not save the game's settings: {e}"));
                None
            }
        }
    }

    /// The bottle the game runs in, with the game as one of its programs,
    /// saved; None if the chosen bottle no longer exists.
    fn bottle(&self) -> Option<Bottle> {
        let settings = self.settings();
        let runner = self
            .window()
            .settings()
            .default_runner
            .or_else(|| runner::installed().first().map(|r| r.id.clone()));
        let (bottle, changed) = library::bottle_for(&self.entry(), &settings, runner)?;
        if changed && let Err(e) = bottle.save() {
            self.window().error(format!(
                "Could not save the settings of {}: {e}",
                bottle.config.name
            ));
        }
        Some(bottle)
    }

    fn missing_bottle(&self) {
        self.window()
            .error("The bottle this game runs in no longer exists; choose another");
    }

    fn load_banner(&self, banner: &gtk::Overlay, hero: &gtk::Picture, logo: &gtk::Picture) {
        let game = self.entry().game;
        let (banner, hero, logo) = (banner.clone(), hero.clone(), logo.clone());
        glib::spawn_future_local(async move {
            let (hero_art, logo_art) = crate::process::background(move || {
                (
                    load_art(&game, Art::Hero, HERO_ART.0, HERO_ART.1),
                    load_art(
                        &game,
                        Art::Logo,
                        LOGO_ART.0 * ART_SCALE,
                        LOGO_ART.1 * ART_SCALE,
                    ),
                )
            })
            .await;
            if let Some(art) = hero_art {
                hero.set_paintable(Some(&art));
                logo.set_paintable(logo_art.as_ref());
                banner.set_visible(true);
            }
        });
    }

    fn connect(
        &self,
        new_bottle_row: &adw::ActionRow,
        processes: &gtk::Button,
        folder: &adw::ActionRow,
        choose_app: &gtk::Button,
        choose_exe: &gtk::Button,
    ) {
        let weak = self.weak();
        self.0.play.connect_clicked(move |_| {
            if let Some(inner) = weak.upgrade() {
                GamePage(inner).play();
            }
        });

        let weak = self.weak();
        self.0.runs_in.connect_selected_notify(move |row| {
            let Some(inner) = weak.upgrade() else { return };
            if inner.syncing.get() {
                return;
            }
            let chosen = inner.choices.borrow().get(row.selected() as usize).cloned();
            let this = GamePage(inner);
            if let Some(choice) = chosen
                && this.edit(|s| choose(s, choice)).is_some()
            {
                this.refresh();
            }
        });

        let weak = self.weak();
        self.0.rosemary.connect_activated(move |_| {
            let Some(inner) = weak.upgrade() else { return };
            let this = GamePage(inner);
            match this.bottle() {
                Some(bottle) => this.window().show_bottle(bottle),
                None => this.missing_bottle(),
            }
        });

        let weak = self.weak();
        new_bottle_row.connect_activated(move |_| {
            let Some(inner) = weak.upgrade() else { return };
            let name = inner.entry.borrow().game.name.clone();
            let weak = Rc::downgrade(&inner);
            new_bottle::present_with(&inner.window, &name, move |bottle| {
                let Some(inner) = weak.upgrade() else { return };
                let this = GamePage(inner);
                if this.edit(|s| s.bottle = Some(bottle.id.clone())).is_some() {
                    this.refresh_choices();
                    this.refresh();
                }
            });
        });

        let weak = self.weak();
        processes.connect_clicked(move |_| {
            let Some(inner) = weak.upgrade() else { return };
            let this = GamePage(inner);
            match this.bottle() {
                Some(bottle) => this.window().show_processes(&bottle, None),
                None => this.missing_bottle(),
            }
        });

        let weak = self.weak();
        folder.connect_activated(move |_| {
            if let Some(inner) = weak.upgrade() {
                let dir = inner.entry.borrow().game.dir.clone();
                ui::open_folder(&inner.window.widget(), &dir);
            }
        });

        for (button, bundle) in [(choose_app, true), (choose_exe, false)] {
            let weak = self.weak();
            button.connect_clicked(move |_| {
                let Some(inner) = weak.upgrade() else { return };
                let this = GamePage(inner);
                glib::spawn_future_local(async move {
                    if let Some(chosen) = program_dialog::choose_target(this.window(), bundle).await
                    {
                        this.set_program(Some(chosen));
                    }
                });
            });
        }
        let weak = self.weak();
        self.0.reset_program.connect_clicked(move |_| {
            if let Some(inner) = weak.upgrade() {
                GamePage(inner).set_program(None);
            }
        });

        let weak = self.weak();
        self.0.args.connect_apply(move |row| {
            let Some(inner) = weak.upgrade() else { return };
            match program_dialog::parse_args(&row.text()) {
                Some(args) => {
                    row.remove_css_class("error");
                    GamePage(inner).edit(|s| s.args = args);
                }
                None => row.add_css_class("error"),
            }
        });

        let weak = self.weak();
        self.0.slice.connect_selected_notify(move |row| {
            let Some(inner) = weak.upgrade() else { return };
            if !inner.syncing.get() {
                GamePage(inner).edit(|s| s.slice = Backend::from_index(row.selected()));
            }
        });

        let weak = self.weak();
        self.0.overlay.connect_active_notify(move |row| {
            let Some(inner) = weak.upgrade() else { return };
            if !inner.syncing.get() {
                GamePage(inner).edit(|s| s.overlay = row.is_active());
            }
        });
    }

    /// List the bottles in the Runs In row again.
    fn refresh_choices(&self) {
        let has_steam_prefix = self.entry().steam_prefix.is_some();
        let mut choices = vec![Choice::NoPrefix];
        let mut labels: Vec<String> = vec!["No Prefix".into()];
        if has_steam_prefix {
            choices.push(Choice::SteamPrefix);
            labels.push("Rosemary's Steam Prefix".into());
        }
        for bottle in bottle::list() {
            choices.push(Choice::Bottle(bottle.id));
            labels.push(bottle.config.name);
        }
        let current = chosen(&self.settings(), has_steam_prefix);
        // A bottle deleted since it was chosen stays listed, so it is clear
        // why the game cannot start.
        if let Choice::Bottle(id) = &current
            && !choices.contains(&current)
        {
            labels.push(format!("{id} (Missing)"));
            choices.push(current.clone());
        }
        let selected = choices.iter().position(|c| *c == current).unwrap_or(0);
        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
        self.0.syncing.set(true);
        self.0
            .runs_in
            .set_model(Some(&gtk::StringList::new(&labels)));
        self.0.runs_in.set_selected(selected as u32);
        self.0.syncing.set(false);
        *self.0.choices.borrow_mut() = choices;
    }

    /// Show the game's settings and what Butter found in its rows.
    fn refresh(&self) {
        let entry = self.entry();
        let settings = self.settings();
        self.0.syncing.set(true);

        let mut details = vec![if entry.program.is_none() {
            "No Mac program found".to_string()
        } else if entry.archs.is_empty() {
            "Unknown architecture".to_string()
        } else {
            macho::describe(&entry.archs)
        }];
        if !entry.archs.is_empty() && !entry.archs.iter().any(|a| *a != Arch::I386) {
            details.push("Rosemary can't run 32-bit programs".into());
        }
        self.0.subtitle.set_label(&details.join(" · "));
        self.0.play.set_sensitive(entry.program.is_some());

        self.0.rosemary.set_subtitle(&match &settings.bottle {
            None => "Emulation, graphics and variables for this game".to_string(),
            Some(id) => format!(
                "Shared with everything in {}",
                bottle::load(id).map_or_else(|| id.clone(), |b| b.config.name)
            ),
        });
        self.0.program.set_subtitle(&glib::markup_escape_text(
            &entry
                .program
                .as_deref()
                .map(|p| shown_path(p, &entry.game.dir))
                .unwrap_or_else(|| "None found; choose one".into()),
        ));
        self.0.reset_program.set_visible(settings.program.is_some());
        self.0.slice.set_selected(settings.slice.index());

        self.0.overlay.set_active(settings.overlay);
        self.0
            .overlay
            .set_sensitive(entry.usable_overlay().is_some());
        self.0.overlay.set_subtitle(&overlay_description(&entry));
        self.0.syncing.set(false);
    }

    /// Start the game with another program, or with the one Butter finds.
    fn set_program(&self, program: Option<PathBuf>) {
        let Some(settings) = self.edit(|s| s.program = program) else {
            return;
        };
        let (game, overlay) = {
            let entry = self.0.entry.borrow();
            (entry.game.clone(), entry.overlay.clone())
        };
        let this = self.clone();
        glib::spawn_future_local(async move {
            let entry =
                crate::process::background(move || Entry::new(game, &settings, overlay)).await;
            *this.0.entry.borrow_mut() = entry;
            this.refresh();
        });
    }

    fn play(&self) {
        let Some(bottle) = self.bottle() else {
            self.missing_bottle();
            return;
        };
        let entry = self.entry();
        let command = library::command(&bottle, &entry, &self.settings());
        self.window().run(&bottle, command, &entry.game.name);
    }
}

/// What the Runs In row shows for `settings`.
fn chosen(settings: &GameSettings, has_steam_prefix: bool) -> Choice {
    match &settings.bottle {
        Some(id) => Choice::Bottle(id.clone()),
        None if settings.steam_prefix && has_steam_prefix => Choice::SteamPrefix,
        None => Choice::NoPrefix,
    }
}

/// Make `settings` run the game where `choice` says.
fn choose(settings: &mut GameSettings, choice: Choice) {
    match choice {
        Choice::NoPrefix | Choice::SteamPrefix => {
            settings.bottle = None;
            settings.steam_prefix = choice == Choice::SteamPrefix;
        }
        Choice::Bottle(id) => settings.bottle = Some(id),
    }
}

/// `path`, from `dir` if it is inside it.
fn shown_path(path: &Path, dir: &Path) -> String {
    path.strip_prefix(dir).unwrap_or(path).display().to_string()
}

/// What the Steam Overlay row says it does.
fn overlay_description(entry: &Entry) -> String {
    let Some(overlay) = &entry.overlay else {
        return "Steam's overlay was not found".into();
    };
    let host = Arch::host().map_or("this computer's", Arch::label);
    match overlay.is_usable() {
        true => format!("Loads Steam's {host} overlay into Rosemary, which draws it over the game"),
        false => format!("Steam's overlay has no {host} code for Rosemary to load"),
    }
}
