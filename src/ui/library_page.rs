//! The Library tab: the games Steam has installed, in a grid of their cover
//! art as Steam's own library shows them.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gtk::{gdk, glib};

use crate::library::{self, Entry};
use crate::macho;
use crate::steam::{self, Art, Game};
use crate::ui::window::Window;

/// A cover's size in the grid, Steam's 2:3 portrait.
const CARD_WIDTH: i32 = 150;
const CARD_HEIGHT: i32 = 225;
/// Art is decoded at this many times its size on screen, for HiDPI screens.
const ART_SCALE: i32 = 2;
const GRID_SPACING: u32 = 18;
const GRID_MARGIN: i32 = 24;
const MAX_COLUMNS: u32 = 64;

/// Load `kind` of art for `game` as a texture at most `width` by `height`:
/// Steam's own copy, else one from Steam's servers. Blocks.
pub fn load_art(game: &Game, kind: Art, width: i32, height: i32) -> Option<gdk::Texture> {
    let path = steam::local_art(game, kind).or_else(|| steam::download_art(game, kind))?;
    let pixbuf = gtk::gdk_pixbuf::Pixbuf::from_file_at_scale(&path, width, height, true).ok()?;
    #[allow(deprecated)]
    Some(gdk::Texture::for_pixbuf(&pixbuf))
}

#[derive(Clone)]
pub struct LibraryPage(Rc<Inner>);

struct Inner {
    window: Window,
    root: gtk::Stack,
    empty: adw::StatusPage,
    grid: gtk::FlowBox,
    search: gtk::SearchEntry,
    refresh: gtk::Button,
    /// The games shown, in the grid's order.
    entries: RefCell<Vec<Entry>>,
    /// Counts scans, so a slow one never replaces a newer one's results.
    generation: Cell<u64>,
}

impl LibraryPage {
    pub fn new(window: &Window) -> LibraryPage {
        let search = gtk::SearchEntry::builder()
            .placeholder_text("Search games")
            .hexpand(true)
            .build();
        let refresh = crate::ui::icon_button("view-refresh-symbolic", "Look for Games Again");
        let bar = gtk::Box::builder()
            .spacing(6)
            .margin_top(12)
            .margin_start(GRID_MARGIN)
            .margin_end(GRID_MARGIN)
            .build();
        bar.append(&search);
        bar.append(&refresh);

        let grid = gtk::FlowBox::builder()
            .homogeneous(true)
            .selection_mode(gtk::SelectionMode::None)
            .activate_on_single_click(true)
            .column_spacing(GRID_SPACING)
            .row_spacing(GRID_SPACING)
            .max_children_per_line(MAX_COLUMNS)
            .valign(gtk::Align::Start)
            .margin_top(GRID_MARGIN)
            .margin_bottom(GRID_MARGIN)
            .margin_start(GRID_MARGIN)
            .margin_end(GRID_MARGIN)
            .build();
        let scrolled = gtk::ScrolledWindow::builder()
            .child(&grid)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .build();
        let games = gtk::Box::new(gtk::Orientation::Vertical, 0);
        games.append(&bar);
        games.append(&scrolled);

        let empty = adw::StatusPage::builder()
            .icon_name("applications-games-symbolic")
            .vexpand(true)
            .build();
        let loading = gtk::Spinner::builder()
            .spinning(true)
            .width_request(32)
            .height_request(32)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .build();

        let root = gtk::Stack::new();
        root.add_named(&loading, Some("loading"));
        root.add_named(&empty, Some("empty"));
        root.add_named(&games, Some("games"));

        let this = LibraryPage(Rc::new(Inner {
            window: window.clone(),
            root,
            empty,
            grid,
            search,
            refresh,
            entries: RefCell::default(),
            generation: Cell::new(0),
        }));

        let weak = this.weak();
        this.0.grid.connect_child_activated(move |_, child| {
            let Some(inner) = weak.upgrade() else { return };
            let entry = usize::try_from(child.index())
                .ok()
                .and_then(|i| inner.entries.borrow().get(i).cloned());
            if let Some(entry) = entry {
                inner.window.show_game(entry);
            }
        });
        let weak = this.weak();
        this.0.grid.set_filter_func(move |child| {
            let Some(inner) = weak.upgrade() else {
                return true;
            };
            let query = inner.search.text().to_lowercase();
            let entries = inner.entries.borrow();
            let index = usize::try_from(child.index()).ok();
            index
                .and_then(|i| entries.get(i))
                .is_none_or(|e| e.game.name.to_lowercase().contains(query.trim()))
        });
        let weak = this.weak();
        this.0.search.connect_search_changed(move |_| {
            if let Some(inner) = weak.upgrade() {
                inner.grid.invalidate_filter();
            }
        });
        let weak = this.weak();
        this.0.refresh.connect_clicked(move |_| {
            if let Some(inner) = weak.upgrade() {
                LibraryPage(inner).refresh();
            }
        });
        this
    }

    fn weak(&self) -> Weak<Inner> {
        Rc::downgrade(&self.0)
    }

    pub fn widget(&self) -> &gtk::Stack {
        &self.0.root
    }

    /// Look for Steam's games again, and their art, in the background.
    pub fn refresh(&self) {
        let generation = self.0.generation.get() + 1;
        self.0.generation.set(generation);
        self.0.refresh.set_sensitive(false);
        if self.0.entries.borrow().is_empty() {
            self.0.root.set_visible_child_name("loading");
        }
        let this = self.clone();
        glib::spawn_future_local(async move {
            let (found_steam, entries) =
                crate::process::background(|| (!steam::roots().is_empty(), library::scan())).await;
            if this.0.generation.get() == generation {
                this.0.refresh.set_sensitive(true);
                this.show(found_steam, entries, generation);
            }
        });
    }

    fn show(&self, found_steam: bool, entries: Vec<Entry>, generation: u64) {
        let unchanged = {
            let shown = self.0.entries.borrow();
            shown.len() == entries.len()
                && shown
                    .iter()
                    .zip(&entries)
                    .all(|(a, b)| a.game == b.game && a.archs == b.archs)
        };
        if unchanged && !entries.is_empty() {
            *self.0.entries.borrow_mut() = entries;
            return;
        }
        self.0.empty.set_title(if found_steam {
            "No Games Installed"
        } else {
            "Steam Is Not Installed"
        });
        self.0.empty.set_description(Some(if found_steam {
            "Games you install with Steam appear here"
        } else {
            "Install Steam and some games with it, and they appear here to play"
        }));
        self.0
            .root
            .set_visible_child_name(if entries.is_empty() { "empty" } else { "games" });

        self.0.grid.remove_all();
        let mut pictures = Vec::new();
        for entry in &entries {
            let (child, picture) = card(entry);
            self.0.grid.append(&child);
            pictures.push(picture);
        }
        let games: Vec<Game> = entries.iter().map(|e| e.game.clone()).collect();
        *self.0.entries.borrow_mut() = entries;
        self.load_covers(games, pictures, generation);
    }

    /// Fill in each card's art as it is loaded, one at a time.
    fn load_covers(&self, games: Vec<Game>, pictures: Vec<gtk::Stack>, generation: u64) {
        let (sender, receiver) = async_channel::unbounded();
        std::thread::spawn(move || {
            for (index, game) in games.iter().enumerate() {
                let cover = load_art(
                    game,
                    Art::Capsule,
                    CARD_WIDTH * ART_SCALE,
                    CARD_HEIGHT * ART_SCALE,
                );
                if sender.send_blocking((index, cover)).is_err() {
                    break;
                }
            }
        });
        let weak = self.weak();
        glib::spawn_future_local(async move {
            while let Ok((index, cover)) = receiver.recv().await {
                let Some(inner) = weak.upgrade() else { break };
                if inner.generation.get() != generation {
                    break;
                }
                if let (Some(stack), Some(cover)) = (pictures.get(index), cover)
                    && let Some(picture) = stack.child_by_name("art").and_downcast::<gtk::Picture>()
                {
                    picture.set_paintable(Some(&cover));
                    stack.set_visible_child_name("art");
                }
            }
        });
    }
}

/// A game's card: its cover, or its name until the cover is loaded, with
/// the processors it runs on. Returns the card and the stack the cover
/// goes in.
fn card(entry: &Entry) -> (gtk::FlowBoxChild, gtk::Stack) {
    let title = gtk::Label::builder()
        .label(&entry.game.name)
        .wrap(true)
        .justify(gtk::Justification::Center)
        .margin_start(12)
        .margin_end(12)
        .build();
    title.add_css_class("title-4");
    let picture = gtk::Picture::builder()
        .content_fit(gtk::ContentFit::Cover)
        .can_shrink(true)
        .build();
    let stack = gtk::Stack::builder()
        .width_request(CARD_WIDTH)
        .height_request(CARD_HEIGHT)
        .transition_type(gtk::StackTransitionType::Crossfade)
        .build();
    stack.add_named(&title, Some("title"));
    stack.add_named(&picture, Some("art"));

    let tag = gtk::Label::builder()
        .label(if entry.program.is_none() {
            "No Mac program".to_string()
        } else {
            macho::describe(&entry.archs)
        })
        .build();
    tag.add_css_class("caption");
    let badge = gtk::Box::builder()
        .halign(gtk::Align::Start)
        .valign(gtk::Align::End)
        .margin_start(6)
        .margin_bottom(6)
        .visible(!tag.label().is_empty())
        .build();
    badge.add_css_class("toolbar");
    badge.add_css_class("osd");
    badge.append(&tag);

    // A picture asks for its art's own size, which is decoded larger.
    let clamp = adw::Clamp::builder()
        .maximum_size(CARD_WIDTH)
        .tightening_threshold(CARD_WIDTH)
        .child(&stack)
        .build();
    let overlay = gtk::Overlay::builder()
        .child(&clamp)
        .overflow(gtk::Overflow::Hidden)
        .build();
    overlay.add_overlay(&badge);
    overlay.add_css_class("card");
    let child = gtk::FlowBoxChild::builder()
        .child(&overlay)
        .tooltip_text(&entry.game.name)
        .halign(gtk::Align::Center)
        .build();
    child.update_property(&[gtk::accessible::Property::Label(&entry.game.name)]);
    (child, stack)
}
