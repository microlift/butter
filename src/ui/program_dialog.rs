//! Adding or editing a bottle's program.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use crate::bottle::{self, Backend, Program};
use crate::ui::{self, window::Window};

/// Choose an `.app` bundle (a folder) or a Mach-O executable (a file).
pub async fn choose_target(window: &Window, bundle: bool) -> Option<PathBuf> {
    let dialog = gtk::FileDialog::builder().modal(true).build();
    let parent = window.widget();
    let file = if bundle {
        dialog.set_title("Choose an Application Bundle");
        dialog.select_folder_future(Some(&parent)).await
    } else {
        dialog.set_title("Choose a Mac Executable");
        dialog.open_future(Some(&parent)).await
    };
    file.ok().and_then(|f| f.path())
}

/// Show the program editor. `on_save` receives the result.
pub fn present(window: &Window, existing: Option<Program>, on_save: impl Fn(Program) + 'static) {
    let editing = existing.is_some();
    let path = Rc::new(RefCell::new(existing.as_ref().map(|p| p.path.clone())));

    let name = adw::EntryRow::builder().title("Name").build();
    let location = adw::ActionRow::builder()
        .title("Location")
        .subtitle("None chosen")
        .subtitle_selectable(true)
        .build();
    let choose_app = ui::icon_button("folder-open-symbolic", "Choose App Bundle…");
    let choose_exe = ui::icon_button("application-x-executable-symbolic", "Choose Executable…");
    location.add_suffix(&choose_app);
    location.add_suffix(&choose_exe);
    let args = adw::EntryRow::builder().title("Arguments").build();
    let labels: Vec<&str> = Backend::ALL.iter().map(|b| b.label()).collect();
    let backend = ui::combo_row(
        "Backend",
        Some("Automatic uses the bottle's setting"),
        &labels,
        0,
    );
    let steam_app = adw::EntryRow::builder()
        .title("Steam App ID")
        .input_purpose(gtk::InputPurpose::Digits)
        .build();

    if let Some(program) = &existing {
        name.set_text(&program.name);
        location.set_subtitle(&glib::markup_escape_text(
            &program.path.display().to_string(),
        ));
        args.set_text(&join_args(&program.args));
        backend.set_selected(program.backend.index());
        if let Some(id) = program.steam_app {
            steam_app.set_text(&id.to_string());
        }
    }

    let group = adw::PreferencesGroup::builder()
        .description("An .app bundle, or a Mach-O executable")
        .build();
    group.add(&name);
    group.add(&location);
    group.add(&args);
    group.add(&backend);
    let steam = adw::PreferencesGroup::builder()
        .title("Steam")
        .description(
            "The program is told this app id as Steam would tell it, for games that use Steamworks",
        )
        .build();
    steam.add(&steam_app);
    let page = adw::PreferencesPage::new();
    page.add(&group);
    page.add(&steam);

    let cancel = gtk::Button::with_mnemonic("_Cancel");
    let save = gtk::Button::with_mnemonic(if editing { "_Save" } else { "_Add" });
    save.add_css_class("suggested-action");
    let header = adw::HeaderBar::builder()
        .show_start_title_buttons(false)
        .show_end_title_buttons(false)
        .build();
    header.pack_start(&cancel);
    header.pack_end(&save);
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&page));
    let dialog = adw::Dialog::builder()
        .title(if editing {
            "Edit Program"
        } else {
            "Add Program"
        })
        .content_width(480)
        .content_height(540)
        .child(&toolbar)
        .build();

    let validate = {
        let save = save.clone();
        let name = name.clone();
        let path = path.clone();
        let args = args.clone();
        let steam_app = steam_app.clone();
        move || {
            let args_ok = parse_args(&args.text()).is_some();
            let app_ok = parse_app_id(&steam_app.text()).is_some();
            for (row, ok) in [(&args, args_ok), (&steam_app, app_ok)] {
                if ok {
                    row.remove_css_class("error");
                } else {
                    row.add_css_class("error");
                }
            }
            save.set_sensitive(
                path.borrow().is_some() && !name.text().trim().is_empty() && args_ok && app_ok,
            );
        }
    };
    validate();
    name.connect_changed({
        let validate = validate.clone();
        move |_| validate()
    });
    args.connect_changed({
        let validate = validate.clone();
        move |_| validate()
    });
    steam_app.connect_changed({
        let validate = validate.clone();
        move |_| validate()
    });

    for (button, bundle) in [(choose_app, true), (choose_exe, false)] {
        let window = window.clone();
        let path = path.clone();
        let name = name.clone();
        let location = location.clone();
        let validate = validate.clone();
        button.connect_clicked(move |_| {
            let window = window.clone();
            let path = path.clone();
            let name = name.clone();
            let location = location.clone();
            let validate = validate.clone();
            glib::spawn_future_local(async move {
                if let Some(chosen) = choose_target(&window, bundle).await {
                    if name.text().trim().is_empty() {
                        name.set_text(&if crate::apps::is_bundle(&chosen) {
                            crate::apps::read(&chosen).name
                        } else {
                            bottle::program_name(&chosen)
                        });
                    }
                    location.set_subtitle(&glib::markup_escape_text(&chosen.display().to_string()));
                    *path.borrow_mut() = Some(chosen);
                    validate();
                }
            });
        });
    }

    cancel.connect_clicked({
        let dialog = dialog.clone();
        move |_| {
            dialog.close();
        }
    });
    save.connect_clicked({
        let dialog = dialog.clone();
        move |_| {
            let Some(path) = path.borrow().clone() else {
                return;
            };
            on_save(Program {
                name: name.text().trim().to_string(),
                path,
                args: parse_args(&args.text()).unwrap_or_default(),
                backend: Backend::from_index(backend.selected()),
                steam_app: parse_app_id(&steam_app.text()).flatten(),
            });
            dialog.close();
        }
    });
    dialog.present(Some(&window.widget()));
}

/// A line of arguments split as a shell would; None if it is not valid.
pub fn parse_args(text: &str) -> Option<Vec<String>> {
    if text.trim().is_empty() {
        return Some(Vec::new());
    }
    let args = glib::shell_parse_argv(text).ok()?;
    Some(
        args.into_iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect(),
    )
}

/// A Steam app id the user typed: Some(None) when left empty.
fn parse_app_id(text: &str) -> Option<Option<u32>> {
    let text = text.trim();
    match text.is_empty() {
        true => Some(None),
        false => text.parse().ok().filter(|id| *id > 0).map(Some),
    }
}

/// Arguments as one line the user can edit, quoted where needed.
pub fn join_args(args: &[String]) -> String {
    let plain = |a: &str| {
        !a.is_empty()
            && a.chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_=.,/:@+%".contains(c))
    };
    args.iter()
        .map(|a| match plain(a) {
            true => a.clone(),
            false => glib::shell_quote(a).to_string_lossy().into_owned(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}
