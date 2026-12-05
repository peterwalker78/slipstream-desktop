//! The pages of Settings, holding only the settings Slipstream follows, and the widgets they are
//! built from.

mod about;
mod appearance;
mod input;
mod notifications;
mod plugins;
mod power;
mod privacy;
mod row_box;
mod screens;
mod session;
mod shortcuts;
mod sound;
mod wallpaper;
mod weight;
mod workspaces;

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use gtk::prelude::*;
use gtk4 as gtk;
use slipstream_config::Settings;

use crate::Store;

pub struct Page {
    pub id: &'static str,
    pub title: &'static str,
    /// Its icon, one of the app's own.
    pub icon: &'static str,
    pub build: fn(&Store) -> gtk::Widget,
}

pub const PAGES: [Page; 12] = [
    Page {
        id: "appearance",
        title: "Appearance",
        icon: "slipstream-applications-graphics-symbolic",
        build: appearance::build,
    },
    Page {
        id: "wallpaper",
        title: "Wallpaper",
        icon: "slipstream-preferences-desktop-wallpaper-symbolic",
        build: wallpaper::build,
    },
    Page {
        id: "screens",
        title: "Screens",
        icon: "slipstream-preferences-desktop-display-symbolic",
        build: screens::build,
    },
    Page {
        id: "sound",
        title: "Sound",
        icon: "slipstream-audio-volume-high-symbolic",
        build: sound::build,
    },
    Page {
        id: "power",
        title: "Power & lock",
        icon: "slipstream-battery-full-charging-symbolic",
        build: power::build,
    },
    Page {
        id: "notifications",
        title: "Notifications",
        icon: "slipstream-preferences-system-notifications-symbolic",
        build: notifications::build,
    },
    Page {
        id: "plugins",
        title: "Plugins",
        icon: "slipstream-application-x-addon-symbolic",
        build: plugins::build,
    },
    Page {
        id: "input",
        title: "Mouse & keyboard",
        icon: "slipstream-input-mouse-symbolic",
        build: input::build,
    },
    Page {
        id: "shortcuts",
        title: "Shortcuts",
        icon: "slipstream-preferences-desktop-keyboard-shortcuts-symbolic",
        build: shortcuts::build,
    },
    Page {
        id: "workspaces",
        title: "Workspaces",
        icon: "slipstream-view-app-grid-symbolic",
        build: workspaces::build,
    },
    Page {
        id: "session",
        title: "Session",
        icon: "slipstream-system-log-out-symbolic",
        build: session::build,
    },
    Page {
        id: "about",
        title: "About",
        icon: "slipstream-help-about-symbolic",
        build: about::build,
    },
];

pub fn ids() -> Vec<&'static str> {
    PAGES.iter().map(|page| page.id).collect()
}

/// A page with its heading.
fn page(title: &str, sub: &str) -> gtk::Box {
    let page = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(18)
        .css_classes(["main"])
        .build();
    let heading = gtk::Box::new(gtk::Orientation::Vertical, 3);
    heading.append(&label(title, "page-title"));
    heading.append(&label(sub, "page-sub"));
    page.append(&heading);
    page
}

/// Rebuilds `card` with `fill` once the handler that asked has returned. It holds the card weakly,
/// so the handlers on the card's own rows that call it don't keep the card alive.
fn refiller(
    card: &gtk::Box,
    store: &Store,
    fill: fn(&gtk::Box, &Store),
) -> impl Fn() + Clone + use<> {
    let (card, store) = (card.downgrade(), store.clone());
    move || {
        let (card, store) = (card.clone(), store.clone());
        gtk::glib::idle_add_local_once(move || {
            if let Some(card) = card.upgrade() {
                fill(&card, &store);
            }
        });
    }
}

/// A titled card on `page`, for rows.
fn group(page: &gtk::Box, title: &str) -> gtk::Box {
    let group = gtk::Box::new(gtk::Orientation::Vertical, 7);
    // GTK's CSS has no text-transform, so the title is uppercased here.
    group.append(&label(&title.to_uppercase(), "group-title"));
    let card = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .overflow(gtk::Overflow::Hidden)
        .css_classes(["card"])
        .build();
    group.append(&card);
    page.append(&group);
    card
}

/// A row in `card`: its title and a line of explanation on the left, `control` on the right, or
/// below them when the window is too narrow for both.
/// Screen readers get the title as the control's name and the explanation as its description.
/// Returns the explanation's label, to change later.
fn row(
    card: &gtk::Box,
    title: &str,
    sub: Option<&str>,
    control: &impl IsA<gtk::Widget>,
) -> Option<gtk::Label> {
    let (row, sub) = row_box(title, sub, control);
    card.append(&row);
    sub
}

fn row_box(
    title: &str,
    sub: Option<&str>,
    control: &impl IsA<gtk::Widget>,
) -> (gtk::Widget, Option<gtk::Label>) {
    let control: &gtk::Widget = control.upcast_ref();
    let text = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .hexpand(true)
        .valign(gtk::Align::Center)
        .build();
    let title = label(title, "row-title");
    text.append(&title);
    control.update_relation(&[gtk::accessible::Relation::LabelledBy(&[title
        .upcast_ref::<gtk::Accessible>(
    )])]);
    let sub = sub.map(|sub| {
        let sub = label(sub, "row-sub");
        sub.set_wrap(true);
        text.append(&sub);
        control.update_relation(&[gtk::accessible::Relation::DescribedBy(&[sub
            .upcast_ref::<gtk::Accessible>(
        )])]);
        sub
    });
    control.set_valign(gtk::Align::Center);
    (row_box::RowBox::new(&text, control).upcast(), sub)
}

fn label(text: &str, class: &str) -> gtk::Label {
    // Every label wraps, so the window's minimum width is its widest word and control rather than
    // its longest sentence: in a tile narrower than that it would have to be drawn scaled down.
    gtk::Label::builder()
        .label(text)
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .css_classes([class])
        .build()
}

/// The usual times, plus the one in the file if it's something else (a hand edit), shortest
/// first and Never last.
fn choices(usual: &[u64], current: u64) -> Vec<u64> {
    let mut choices = usual.to_vec();
    if !choices.contains(&current) {
        choices.push(current);
    }
    choices.sort_by_key(|&time| if time == 0 { u64::MAX } else { time });
    choices
}

fn describe(secs: u64) -> String {
    let count = |n: u64, unit: &str| {
        if n == 1 {
            format!("1 {unit}")
        } else {
            format!("{n} {unit}s")
        }
    };
    match secs {
        0 => "Never".to_string(),
        secs if secs % 3600 == 0 => count(secs / 3600, "hour"),
        secs if secs % 60 == 0 => count(secs / 60, "minute"),
        secs => count(secs, "second"),
    }
}

#[cfg(test)]
mod tests {
    use super::wallpaper::{CHANGE_CHOICES, FADE_CHOICES};
    use super::*;

    #[test]
    fn waits_read_naturally() {
        assert_eq!(describe(0), "Never");
        assert_eq!(describe(30), "30 seconds");
        assert_eq!(describe(60), "1 minute");
        assert_eq!(describe(120), "2 minutes");
        assert_eq!(describe(90), "90 seconds");
        assert_eq!(describe(3600), "1 hour");
    }

    #[test]
    fn a_hand_edited_wait_joins_the_choices_in_order() {
        assert_eq!(choices(&FADE_CHOICES, 120), FADE_CHOICES);
        assert_eq!(
            choices(&FADE_CHOICES, 90),
            [30, 60, 90, 120, 300, 600, 1800, 0]
        );
        assert_eq!(
            choices(&FADE_CHOICES, 7200).last(),
            Some(&0),
            "Never stays last"
        );
        assert_eq!(choices(&CHANGE_CHOICES, 10), CHANGE_CHOICES);
    }

    #[test]
    fn every_page_can_be_found_from_the_app_explorer() {
        let found: Vec<(&str, &str)> = slipstream_config::SETTINGS_PAGES
            .iter()
            .map(|page| (page.id, page.title))
            .collect();
        let shown: Vec<(&str, &str)> = PAGES.iter().map(|page| (page.id, page.title)).collect();
        assert_eq!(found, shown);
    }

    /// Every icon the app names is one it carries, so no icon theme leaves a gap: each symbolic
    /// icon named anywhere in its source must be one of its own, in `icons/`.
    #[test]
    fn every_icon_settings_shows_comes_with_it() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut folders = vec![root.join("src")];
        let mut named = Vec::new();
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    folders.push(path);
                } else if path.extension().is_some_and(|ext| ext == "rs") {
                    let text = std::fs::read_to_string(&path).unwrap();
                    for (end, _) in text.match_indices("-symbolic\"") {
                        let start = text[..end].rfind('"').unwrap() + 1;
                        let stem = &text[start..end];
                        // An icon's name is lowercase words joined by hyphens; anything else
                        // is this test's own text.
                        if stem
                            .chars()
                            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
                        {
                            named.push(format!("{stem}-symbolic"));
                        }
                    }
                }
            }
        }
        assert!(named.len() > 20, "found only {named:?}");
        for name in named {
            assert!(
                name.starts_with("slipstream-"),
                "{name} is the theme's, not ours"
            );
            assert!(
                root.join("icons").join(format!("{name}.svg")).is_file(),
                "{name} isn't in icons/"
            );
        }
    }
}
