//! Plugins: little programs that each add a card to the panel beside the clock. This page lists
//! them, turns them on and off, chooses the one whose headline shows on the chip, and adds them
//! from a folder or a git address. Adding one never runs anything of it, and it starts off.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use slipstream_config::plugins::{self, Plugin, approval, store};

use super::*;

/// The guide to writing a plugin.
const HOW_TO: &str =
    "https://github.com/peterwalker78/slipstream-desktop/blob/main/guide/plugins.md";

pub(super) fn build(store: &Store) -> gtk::Widget {
    let page = page(
        "Plugins",
        "Little apps that add a card to the panel beside the clock. Each runs in a sandbox and \
         can do only what its review here says. If one changes, it stays off until you turn it \
         on again.",
    );
    let list = gtk::Box::new(gtk::Orientation::Vertical, 18);
    page.append(&list);
    fill(&list, store);
    page.upcast()
}

/// The page's groups, built again whenever a plugin is added, removed or turned on or off.
fn fill(list: &gtk::Box, store: &Store) {
    clear(list, true);
    let settings = store.get();
    let refill = refiller(list, store, fill);

    let add = group(list, "Add a plugin");
    add_rows(&add, refill.clone());
    let link = gtk::LinkButton::with_label(HOW_TO, "How to write one");
    row(
        &add,
        "Make your own",
        Some("A plugin is a small program, with a plugin.toml saying what it needs."),
        &link,
    );

    let yours = cards(list, "Your plugins");
    // Folders that aren't plugins go here, under the plugins.
    let skipped = gtk::Box::new(gtk::Orientation::Vertical, 18);
    list.append(&skipped);

    // Plugin folders are read and fingerprinted off the GTK thread, since a big one takes a
    // while; the rows go in once that's done, unless the page has been built again meanwhile.
    let (list, store) = (list.downgrade(), store.clone());
    let approved = settings.plugins.clone();
    gtk::glib::spawn_future_local(async move {
        let looked = gtk::gio::spawn_blocking(move || look(&approved))
            .await
            .unwrap_or_default();
        let Some(list) = list.upgrade() else {
            return;
        };
        if !yours.is_ancestor(&list) {
            return;
        }
        if looked.plugins.is_empty() {
            let card = card(&yours);
            row(
                &card,
                "No plugins yet",
                Some(
                    "Add one above. It starts off, so you can read its files before turning it on.",
                ),
                &gtk::Box::new(gtk::Orientation::Horizontal, 0),
            );
        }
        for found in looked.plugins {
            plugin_card(&yours, &list, &store, found, &settings, refill.clone());
        }
        if !looked.problems.is_empty() {
            let group = group(&skipped, "Folders that aren't plugins");
            for problem in &looked.problems {
                let (path, why) = problem.split_once(": ").unwrap_or((problem, ""));
                row(
                    &group,
                    path,
                    Some(why),
                    &gtk::Box::new(gtk::Orientation::Horizontal, 0),
                );
            }
        }
    });
}

/// Every plugin, with why it's held over its keyword, or for a held one, what its update means;
/// and the folders that aren't plugins.
#[derive(Default)]
struct Looked {
    plugins: Vec<Found>,
    problems: Vec<String>,
}

/// A plugin, why it's held over its keyword if it is, and what a held plugin's update means.
type Found = (Plugin, Option<String>, Vec<String>);

/// Empties the page's list, and shows the page's own heading or hides it, as a plugin's review
/// has a heading of its own.
fn clear(list: &gtk::Box, heading: bool) {
    while let Some(child) = list.first_child() {
        list.remove(&child);
    }
    if let Some(top) = list.parent().and_then(|page| page.first_child()) {
        top.set_visible(heading);
    }
    // Each starts at its top.
    if let Some(scrolled) = list
        .ancestor(gtk::ScrolledWindow::static_type())
        .and_downcast::<gtk::ScrolledWindow>()
    {
        scrolled.vadjustment().set_value(0.0);
    }
}

/// Looks at every plugin folder, as `approved` says each was turned on.
fn look(approved: &plugins::Plugins) -> Looked {
    let (found, problems) = plugins::find();
    // A keyword answers for one plugin, the first turned on that runs, as Slipstream decides it.
    let mut running = Vec::new();
    let mut taken = BTreeMap::new();
    for id in &approved.on {
        let Some(plugin) = found.iter().find(|plugin| plugin.id == *id) else {
            continue;
        };
        if !approved.runs(plugin, approval::load(id).as_ref()) {
            continue;
        }
        match plugin.manifest.keyword_taken(running.iter().copied()) {
            Some(why) => {
                taken.insert(id.clone(), why);
            }
            None => running.push(&plugin.manifest),
        }
    }
    let plugins = found
        .into_iter()
        .map(|plugin| {
            let held = approved.is_on(&plugin.id)
                && !approved.runs(&plugin, approval::load(&plugin.id).as_ref());
            let explained = if held && plugin.too_big.is_none() {
                // Compared with what it asked for when it was turned on, if that was kept for the
                // approval the settings hold.
                let change = approval::load(&plugin.id)
                    .filter(|kept| approved.fingerprints.get(&plugin.id) == Some(&kept.fingerprint))
                    .map(|kept| approval::compare(&kept, &approval::Approval::installed(&plugin)));
                approval::explain(change.as_ref(), &approval::source(&plugin))
            } else {
                Vec::new()
            };
            let taken = taken.remove(&plugin.id);
            (plugin, taken, explained)
        })
        .collect();
    Looked { plugins, problems }
}

/// Adding a plugin: from a git address, or a folder.
fn add_rows(card: &gtk::Box, refill: impl Fn() + Clone + 'static) {
    let address = gtk::Entry::builder()
        .placeholder_text("https://github.com/someone/weather-plugin")
        .width_chars(16)
        .hexpand(true)
        .build();
    let clone = gtk::Button::with_label("Add");
    let controls = gtk::Box::builder().spacing(8).build();
    controls.append(&address);
    controls.append(&clone);
    let said = row(
        card,
        "From a git address",
        Some("Copied as it is now. Nothing in it runs until you turn it on."),
        &controls,
    )
    .expect("the row has a line of explanation");
    {
        let (field, said, refill) = (address.clone(), said.clone(), refill.clone());
        let add = move |button: &gtk::Button| {
            let url = field.text().trim().to_string();
            button.set_sensitive(false);
            said.set_label("Copying…");
            let (button, said, address, refill) =
                (button.clone(), said.clone(), field.clone(), refill.clone());
            gtk::glib::spawn_future_local(async move {
                let added = gtk::gio::spawn_blocking(move || add_from_git(&url))
                    .await
                    .unwrap_or_else(|_| Err("It couldn't be copied.".into()));
                button.set_sensitive(true);
                match added {
                    Ok(name) => {
                        address.set_text("");
                        said.set_label(&format!("Added {name}. Turn it on below."));
                        refill();
                    }
                    Err(why) => said.set_label(&why),
                }
            });
        };
        clone.connect_clicked(add.clone());
        let button = clone.clone();
        address.connect_activate(move |_| add(&button));
    }

    let choose = gtk::Button::with_label("Choose a folder…");
    let said = row(
        card,
        "From a folder",
        Some("A folder holding a plugin.toml. It's copied, so the original can go."),
        &choose,
    )
    .expect("the row has a line of explanation");
    choose.connect_clicked(move |button| {
        let window = button.root().and_downcast::<gtk::Window>();
        let (said, refill) = (said.clone(), refill.clone());
        gtk::glib::spawn_future_local(async move {
            let dialog = gtk::FileDialog::builder()
                .title("Choose a plugin's folder")
                .modal(true)
                .build();
            let Ok(folder) = dialog.select_folder_future(window.as_ref()).await else {
                return;
            };
            let Some(path) = folder.path() else {
                said.set_label("That folder isn't on this computer.");
                return;
            };
            let added = gtk::gio::spawn_blocking(move || add_from_folder(&path))
                .await
                .unwrap_or_else(|_| Err("It couldn't be copied.".into()));
            match added {
                Ok(name) => {
                    said.set_label(&format!("Added {name}. Turn it on below."));
                    refill();
                }
                Err(why) => said.set_label(&why),
            }
        });
    });
}

/// A titled column of cards in `list`, one per plugin, so what belongs to each stays together.
fn cards(list: &gtk::Box, title: &str) -> gtk::Box {
    let group = gtk::Box::new(gtk::Orientation::Vertical, 7);
    group.append(&label(&title.to_uppercase(), "group-title"));
    let cards = gtk::Box::new(gtk::Orientation::Vertical, 12);
    group.append(&cards);
    list.append(&group);
    cards
}

/// A card of its own in `cards`, its rows divided as a group's are.
fn card(cards: &gtk::Box) -> gtk::Box {
    let card = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .overflow(gtk::Overflow::Hidden)
        .css_classes(["card"])
        .build();
    cards.append(&card);
    card
}

/// What a plugin can do, each with a picture and how much thought it deserves, most thought
/// first: the commands it adds run as you whenever they're run, so they count too.
fn abilities(plugin: &Plugin, on: bool) -> Vec<plugins::Ability> {
    let mut abilities = plugin.manifest.abilities();
    // A folder it changes that isn't there yet is made as it is switched on.
    if !on && !plugins::missing_write_folders(&plugin.manifest).is_empty() {
        for ability in &mut abilities {
            if ability.what == plugins::What::Changes {
                ability
                    .says
                    .push_str(" (a new folder, made when you turn it on)");
            }
        }
    }
    let commands: Vec<String> = store::commands(&plugin.id, &plugin.dir)
        .into_keys()
        .collect();
    if !commands.is_empty() {
        let one = commands.len() == 1;
        abilities.push(plugins::Ability {
            what: plugins::What::Everything,
            says: format!(
                "Adds {} {}, which {} outside the sandbox whenever you or your tools run {}.",
                if one { "the command" } else { "the commands" },
                plugins::listed(&commands),
                if one { "runs" } else { "run" },
                if one { "it" } else { "them" },
            ),
            care: plugins::Care::Full,
        });
    }
    abilities.sort_by_key(|ability| std::cmp::Reverse(ability.care));
    abilities
}

/// The most thought anything it can do deserves.
fn care_of(abilities: &[plugins::Ability]) -> plugins::Care {
    abilities
        .iter()
        .map(|ability| ability.care)
        .max()
        .unwrap_or(plugins::Care::Safe)
}

/// What it can do in one line: the thing that deserves the most thought, and how many more.
fn summary(abilities: &[plugins::Ability]) -> String {
    let Some(first) = abilities.first() else {
        return String::new();
    };
    let first = if first.what == plugins::What::Everything && abilities.len() == 1 {
        "Runs outside the sandbox, so it can do anything you can"
    } else {
        first.says.trim_end_matches('.')
    };
    match abilities.len() {
        1 => format!("{first}."),
        2 => format!("{first}, and one more thing."),
        n => format!("{first}, and {} more things.", n - 1),
    }
}

/// Why its switch is off or can't stay on, if it is: held over its keyword, updated, too big to
/// check, or no sandbox to run it in.
fn notices(plugin: &Plugin, taken: Option<&str>, held: bool) -> Vec<String> {
    let mut said = Vec::new();
    if let Some(why) = taken {
        said.push(format!("{why}."));
    } else if held {
        said.push("Updated, so it's off until you turn it on again.".to_string());
    }
    if let Some(why) = &plugin.too_big {
        said.push(format!(
            "Too big to check: {why}. It can't be turned on until it holds less."
        ));
    }
    if !plugin.manifest.unconfined()
        && let Err(why) = slipstream_config::plugins::sandbox::bwrap()
    {
        said.push(format!("{why}."));
    }
    said
}

/// Whether it is on in the settings but held off, as it has changed since it was turned on.
fn held(plugin: &Plugin, taken: Option<&str>, settings: &Settings) -> bool {
    settings.plugins.is_on(&plugin.id)
        && (taken.is_some()
            || !settings
                .plugins
                .runs(plugin, approval::load(&plugin.id).as_ref()))
}

/// Turns it on as it was shown: its fingerprint and what it asks for are kept, to compare an
/// update with. If the folder has changed since, the compositor holds it.
fn turn_on(store: &Store, plugin: &Plugin) {
    if plugin.too_big.is_some() {
        return;
    }
    // Without its folder it runs all the same, and the folder can be made by hand.
    let _ = plugins::make_write_folders(&plugin.manifest);
    let _ = approval::save(plugin);
    let fingerprint = Some(plugin.fingerprint.clone());
    store.change(|settings| settings.plugins.set_on(&plugin.id, fingerprint));
}

/// A plugin's card: its name, how safe it is and its switch, then one plain line saying what it
/// can do, or why it's off, with a button to its review. Turning on anything that deserves a
/// thought, or an update, goes through the review first.
fn plugin_card(
    cards: &gtk::Box,
    list: &gtk::Box,
    store: &Store,
    found: Found,
    settings: &Settings,
    refill: impl Fn() + Clone + 'static,
) {
    let found = std::rc::Rc::new(found);
    let (plugin, taken, _) = &*found;
    let card = card(cards);
    let on = settings.plugins.is_on(&plugin.id);
    let held = held(plugin, taken.as_deref(), settings);
    let abilities = abilities(plugin, on);
    let care = care_of(&abilities);

    // Centred, as every control in the row is: a switch left to fill the row's height is drawn
    // stretched.
    let switch = gtk::Switch::builder()
        .active(on && !held)
        .sensitive(on || plugin.too_big.is_none())
        .valign(gtk::Align::Center)
        .build();
    {
        let (store, list, found, refill) = (
            store.clone(),
            list.downgrade(),
            found.clone(),
            refill.clone(),
        );
        switch.connect_state_set(move |_, turned_on| {
            let plugin = &found.0;
            if turned_on && (care != plugins::Care::Safe || held) {
                // Read before it runs: the review has the Turn on button.
                let (store, list, found) = (store.clone(), list.clone(), found.clone());
                gtk::glib::idle_add_local_once(move || {
                    if let Some(list) = list.upgrade() {
                        review(&list, &store, &found, true);
                    }
                });
                return gtk::glib::Propagation::Stop;
            }
            if turned_on {
                turn_on(&store, plugin);
            } else {
                approval::forget(&plugin.id);
                store.change(|settings| settings.plugins.set_on(&plugin.id, None));
            }
            refill();
            gtk::glib::Propagation::Proceed
        });
    }
    let controls = gtk::Box::builder().spacing(14).build();
    if on && !held {
        controls.append(&glance_choice(store, &plugin.id, settings, refill.clone()));
    }
    controls.append(&switch);
    let description = plugin.manifest.description.trim();
    let sub = row(&card, &plugin.manifest.name, Some(description), &controls)
        .expect("the row has a line of explanation");
    // A plugin with nothing to say about itself has only its name.
    sub.set_visible(!description.is_empty());
    if let Some(text) = sub.parent().and_downcast::<gtk::Box>() {
        named_with_verdict(&text, care);
    }

    // One line: why it's off if something stops it, otherwise what it can do.
    let said = notices(plugin, taken.as_deref(), held);
    let line = if said.is_empty() {
        summary(&abilities)
    } else {
        said.join(" ")
    };
    let open = gtk::Button::with_label(if held {
        "Review the change"
    } else if on {
        "Details"
    } else {
        "Review"
    });
    open.set_valign(gtk::Align::Center);
    {
        let (store, list) = (store.clone(), list.downgrade());
        open.connect_clicked(move |_| {
            if let Some(list) = list.upgrade() {
                review(&list, &store, &found, false);
            }
        });
    }
    let foot = gtk::Box::builder().spacing(12).css_classes(["row"]).build();
    let says = label(&line, "row-sub");
    says.set_hexpand(true);
    says.set_valign(gtk::Align::Center);
    foot.append(&says);
    foot.append(&open);
    card.append(&foot);
}

/// Puts the verdict pill beside the name at the top of `text`, a row's title and explanation.
fn named_with_verdict(text: &gtk::Box, care: plugins::Care) {
    if let Some(title) = text.first_child() {
        let named = gtk::Box::builder().spacing(10).build();
        text.remove(&title);
        named.append(&title);
        let verdict = verdict_label(care);
        verdict.set_valign(gtk::Align::Center);
        named.append(&verdict);
        text.prepend(&named);
    }
}

/// What each verdict means, said at the top of a plugin's review.
fn verdict_means(care: plugins::Care) -> &'static str {
    match care {
        plugins::Care::Safe => "Nothing it sees can leave this computer.",
        plugins::Care::Thought => {
            "It can see something private, or reach beyond itself. Think about who made it."
        }
        plugins::Care::Full => {
            "It runs outside the sandbox, as a program you install yourself does."
        }
    }
}

/// A plugin's review, in place of the list: everything it can do, each with its picture, where
/// it shows, what it runs, and removing it. When it's off or held, Turn on is at the foot;
/// `asked` says the switch brought it here.
fn review(list: &gtk::Box, store: &Store, found: &Found, asked: bool) {
    let (plugin, taken, explained) = found;
    clear(list, false);
    let settings = store.get();
    let refill = refiller(list, store, fill);
    let on = settings.plugins.is_on(&plugin.id);
    let held = held(plugin, taken.as_deref(), &settings);
    let abilities = abilities(plugin, on);
    let care = care_of(&abilities);

    let back = gtk::Button::with_label("Back to Plugins");
    back.set_halign(gtk::Align::Start);
    {
        let refill = refill.clone();
        back.connect_clicked(move |_| refill());
    }
    list.append(&back);

    let heading = gtk::Box::new(gtk::Orientation::Vertical, 3);
    heading.append(&label(&plugin.manifest.name, "page-title"));
    named_with_verdict(&heading, care);
    let description = plugin.manifest.description.trim();
    if !description.is_empty() {
        heading.append(&label(description, "page-sub"));
    }
    list.append(&heading);

    let means = group(list, care.verdict());
    let line = gtk::Box::builder().css_classes(["row"]).build();
    let says = label(verdict_means(care), "row-sub");
    says.set_hexpand(true);
    line.append(&says);
    means.append(&line);
    for said in notices(plugin, taken.as_deref(), held) {
        let details: &[String] = if said.starts_with("Updated") {
            explained
        } else {
            &[]
        };
        notice(&means, &said, details);
    }

    let can = group(list, "What it can do");
    for ability in &abilities {
        let line = gtk::Box::builder()
            .spacing(10)
            .css_classes(["row", "abilities", "line"])
            .build();
        let icon = gtk::Image::from_icon_name(match ability.what {
            plugins::What::Nothing => "slipstream-security-high-symbolic",
            plugins::What::Files => "slipstream-folder-symbolic",
            plugins::What::Notifications => "slipstream-mail-unread-symbolic",
            plugins::What::Online => "slipstream-network-transmit-receive-symbolic",
            plugins::What::Windows => "slipstream-window-new-symbolic",
            plugins::What::Notify => "slipstream-preferences-system-notifications-symbolic",
            plugins::What::Changes => "slipstream-document-edit-symbolic",
            plugins::What::Hardware => "slipstream-computer-symbolic",
            plugins::What::Media => "slipstream-multimedia-player-symbolic",
            plugins::What::Sound => "slipstream-audio-volume-high-symbolic",
            plugins::What::Links => "slipstream-web-browser-symbolic",
            plugins::What::OpenWindows => "slipstream-focus-windows-symbolic",
            plugins::What::Clipboard => "slipstream-edit-paste-symbolic",
            plugins::What::BackgroundApps => "slipstream-view-app-grid-symbolic",
            plugins::What::Everything => "slipstream-dialog-warning-symbolic",
        });
        icon.add_css_class(care_class(ability.care));
        icon.set_valign(gtk::Align::Start);
        line.append(&icon);
        let text = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(3)
            .hexpand(true)
            .build();
        text.append(&label(&ability.says, "row-sub"));
        // Outside the sandbox, what that means, plainly, under the line that says so.
        if ability.what == plugins::What::Everything {
            let points = gtk::Box::builder()
                .orientation(gtk::Orientation::Vertical)
                .spacing(3)
                .css_classes(["means"])
                .build();
            for power in plugins::OUTSIDE_THE_SANDBOX {
                let point = gtk::Box::builder().spacing(6).build();
                let bullet = label("•", "row-sub");
                bullet.set_valign(gtk::Align::Start);
                point.append(&bullet);
                let says = label(power, "row-sub");
                says.set_hexpand(true);
                point.append(&says);
                points.append(&point);
            }
            points.append(&label(plugins::NOT_AS_ROOT, "row-sub"));
            text.append(&points);
        }
        line.append(&text);
        can.append(&line);
    }

    // Where it shows up besides its card: a tile, a keyword in the explorer, keys of yours.
    let adds = plugin.manifest.adds();
    if !adds.is_empty() {
        let shows = group(list, "Where it shows");
        for says in adds {
            let line = gtk::Box::builder()
                .spacing(10)
                .css_classes(["row", "abilities", "line"])
                .build();
            let icon = gtk::Image::from_icon_name("slipstream-view-grid-symbolic");
            icon.set_valign(gtk::Align::Start);
            line.append(&icon);
            let says = label(&says, "row-sub");
            says.set_hexpand(true);
            line.append(&says);
            shows.append(&line);
        }
    }

    // What it runs, where it's installed, and removing it.
    let about = group(list, "About it");
    let installed = if plugin.bundled {
        "Comes with Slipstream".to_string()
    } else if plugin.own {
        "In your plugins folder".to_string()
    } else {
        format!("Installed for everyone in {}", plugin.dir.display())
    };
    let runs = format!("Runs {}", plugin.manifest.exec.join(" "));
    if plugin.own {
        let remove = remove_button();
        let (store, id, dir) = (store.clone(), plugin.id.clone(), plugin.dir.clone());
        let refill = refill.clone();
        remove.connect_clicked(move |button| {
            if confirmed(button) {
                store.change(|settings| settings.plugins.set_on(&id, None));
                approval::forget(&id);
                let removed = std::fs::remove_dir_all(&dir).and_then(|()| store::remove(&id));
                if let Err(err) = removed {
                    button.set_tooltip_text(Some(&format!("Couldn't remove it: {err}")));
                }
                refill();
            }
        });
        row(&about, &installed, Some(&runs), &remove);
    } else {
        row(
            &about,
            &installed,
            Some(&runs),
            &gtk::Box::new(gtk::Orientation::Horizontal, 0),
        );
    }

    // Turning it on, for one that's off or held. One that's on turns off on its card.
    if !on || held {
        let foot = gtk::Box::builder().spacing(10).build();
        let later = gtk::Button::with_label(if asked { "Not now" } else { "Back" });
        {
            let refill = refill.clone();
            later.connect_clicked(move |_| refill());
        }
        let turn = gtk::Button::with_label(match care {
            plugins::Care::Full => "Turn on with full access",
            _ => "Turn on",
        });
        turn.add_css_class("suggested-action");
        turn.set_sensitive(plugin.too_big.is_none());
        {
            let (store, plugin) = (store.clone(), plugin.clone());
            turn.connect_clicked(move |_| {
                turn_on(&store, &plugin);
                refill();
            });
        }
        let says = label("You can turn it off again any time.", "row-sub");
        says.set_hexpand(true);
        says.set_valign(gtk::Align::Center);
        foot.append(&says);
        foot.append(&later);
        foot.append(&turn);
        list.append(&foot);
        if asked {
            turn.grab_focus();
        }
    }
}

/// A line in a plugin's review, with the picture of what wants attention, saying why its switch
/// is off; `details` go under it.
fn notice(card: &gtk::Box, says: &str, details: &[String]) {
    let notice = gtk::Box::builder()
        .spacing(8)
        .css_classes(["row", "notice"])
        .build();
    let icon = gtk::Image::from_icon_name("slipstream-dialog-warning-symbolic");
    icon.add_css_class("needed");
    icon.set_valign(gtk::Align::Start);
    notice.append(&icon);
    let text = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(3)
        .hexpand(true)
        .build();
    text.append(&label(says, "row-sub"));
    if !details.is_empty() {
        text.append(&label(&details.join("\n"), "row-sub"));
    }
    notice.append(&text);
    card.append(&notice);
}

/// The verdict a plugin comes to, as a pill on one line.
fn verdict_label(care: plugins::Care) -> gtk::Label {
    let verdict = label(care.verdict(), "verdict");
    verdict.set_wrap(false);
    verdict.set_halign(gtk::Align::Start);
    verdict.add_css_class(care_class(care));
    verdict
}

/// The style for how much thought something deserves: as quiet as the rest, the colour of what
/// wants attention, or the critical orange.
fn care_class(care: plugins::Care) -> &'static str {
    match care {
        plugins::Care::Safe => "safe",
        plugins::Care::Thought => "needed",
        plugins::Care::Full => "hot",
    }
}

/// The box that puts plugin `id`'s headline on the chip, or takes it off. Only one plugin's can
/// be there, so the page is built again after a change, untick the one that was.
fn glance_choice(
    store: &Store,
    id: &str,
    settings: &Settings,
    refill: impl Fn() + 'static,
) -> gtk::CheckButton {
    let shown = settings.plugins.glance() == Some(id);
    let choice = gtk::CheckButton::builder()
        .label("Show beside the clock")
        .active(shown)
        .valign(gtk::Align::Center)
        .build();
    let (store, id) = (store.clone(), id.to_string());
    choice.connect_toggled(move |choice| {
        let on = choice.is_active();
        store.change(|settings| {
            if on {
                settings.plugins.glance = Some(id.clone());
            } else if settings.plugins.glance() == Some(id.as_str()) {
                settings.plugins.glance = None;
            }
        });
        refill();
    });
    choice
}

/// A Remove button, centred in its row.
fn remove_button() -> gtk::Button {
    gtk::Button::builder()
        .label("Remove")
        .valign(gtk::Align::Center)
        .build()
}

/// Whether a Remove button's press is the second within a few seconds: the first only asks.
fn confirmed(button: &gtk::Button) -> bool {
    if button.label().as_deref() == Some("Remove for good?") {
        return true;
    }
    button.set_label("Remove for good?");
    let button = button.downgrade();
    gtk::glib::timeout_add_local_once(Duration::from_secs(4), move || {
        if let Some(button) = button.upgrade() {
            button.set_label("Remove");
        }
    });
    false
}

/// Copies the plugin in `source` into the person's plugins folder. Returns its name.
fn add_from_folder(source: &Path) -> Result<String, String> {
    let plugin = plugins::read(source).map_err(|why| format!("That isn't a plugin: {why}."))?;
    let target = plugins::own_dir().join(&plugin.id);
    if target.exists() {
        return Err(format!(
            "There's a plugin called {} already. Remove it first to add this one.",
            plugin.id
        ));
    }
    copy_folder(source, &target).map_err(|err| format!("It couldn't be copied: {err}."))?;
    Ok(plugin.manifest.name)
}

/// Clones `url` (an https address, nothing else) into a staging folder, checks it's a plugin, and
/// moves it into the person's plugins folder without git's own files. Returns its name.
fn add_from_git(url: &str) -> Result<String, String> {
    let id = id_from_url(url).ok_or(
        "That isn't an https:// address of a git repository. Other kinds aren't taken, since \
         git can run commands for some of them.",
    )?;
    let target = plugins::own_dir().join(&id);
    if target.exists() {
        return Err(format!(
            "There's a plugin called {id} already. Remove it first to add this one."
        ));
    }
    let staging = slipstream_config::xdg_home("XDG_CACHE_HOME", ".cache")
        .join("slipstream")
        .join("plugin-staging")
        .join(&id);
    let _ = std::fs::remove_dir_all(&staging);
    let mut git = std::process::Command::new("git");
    git.args([
        "-c",
        "protocol.allow=never",
        "-c",
        "protocol.https.allow=always",
    ])
    .args([
        "clone",
        "--depth",
        "1",
        "--no-recurse-submodules",
        "--",
        url,
    ])
    .arg(&staging)
    .env("GIT_TERMINAL_PROMPT", "0");
    match slipstream_config::command::run(git, Duration::from_secs(120)) {
        slipstream_config::command::Run::Printed(_) => {}
        slipstream_config::command::Run::CouldntStart(_) => {
            return Err("Adding from a git address needs git, which isn't installed.".into());
        }
        failed => {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(git_failed(&failed));
        }
    }
    let _ = std::fs::remove_dir_all(staging.join(".git"));
    let added = add_from_folder(&staging);
    let _ = std::fs::remove_dir_all(&staging);
    added
}

/// Why git couldn't copy a plugin, in git's own last words where it gave some.
fn git_failed(run: &slipstream_config::command::Run) -> String {
    use slipstream_config::command::Run;
    match run {
        Run::Failed { error, .. } if !error.is_empty() => {
            let error = error.strip_prefix("fatal: ").unwrap_or(error);
            format!("git couldn't copy it: {error}")
        }
        Run::TimedOut => "git took more than two minutes, so it was stopped.".into(),
        _ => "git couldn't copy it.".into(),
    }
}

/// A plugin's id from its repository's address: the last part of the path, without `.git`.
fn id_from_url(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://")?;
    let name = rest
        .trim_end_matches('/')
        .rsplit('/')
        .next()?
        .trim_end_matches(".git");
    (rest.contains('/') && plugins::valid_id(name)).then(|| name.to_string())
}

/// Copies the folder `from` to `to`, files and folders; anything else, such as a link, isn't
/// copied (a plugin can't hold one, and `plugins::read` has already said so).
fn copy_folder(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let target: PathBuf = to.join(entry.file_name());
        if kind.is_dir() {
            copy_folder(&entry.path(), &target)?;
        } else if kind.is_file() {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn git_s_failure_reads_as_its_last_line() {
        use slipstream_config::command::Run;
        let failed = Run::Failed {
            code: Some(128),
            error: "fatal: repository 'https://example.org/a/timer/' not found".into(),
        };
        assert_eq!(
            git_failed(&failed),
            "git couldn't copy it: repository 'https://example.org/a/timer/' not found"
        );
    }

    #[test]
    fn only_an_https_address_names_a_plugin() {
        assert_eq!(
            id_from_url("https://github.com/someone/weather-plugin.git").as_deref(),
            Some("weather-plugin")
        );
        assert_eq!(
            id_from_url("https://example.org/plugins/timer/").as_deref(),
            Some("timer")
        );
        for refused in [
            "http://example.org/a/timer",
            "ext::sh -c touch% /tmp/x",
            "file:///home/someone/timer",
            "git@github.com:someone/timer.git",
            "https://example.org",
        ] {
            assert_eq!(id_from_url(refused), None, "{refused}");
        }
    }
}
