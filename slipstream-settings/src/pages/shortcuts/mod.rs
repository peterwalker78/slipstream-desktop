//! Shortcuts: whose habits the desktop's keys follow, and any key changed from them.

mod changing;
mod key_list;
mod own;

use slipstream_config::KeyStyle;

use super::*;

pub(super) fn build(store: &Store) -> gtk::Widget {
    let page = page(
        "Shortcuts",
        "The shortcuts your hands already know. Pick a style, then click any key to change it or \
         turn it off.",
    );
    // The changes are built first, so a change of style can show its own.
    let keys = changing::Section::new(store);
    // Built here so a change of style can flag any that clash; placed after the keys.
    let own_group = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let own_card = group(&own_group, "Your own shortcuts");
    own::fill_own(&own_card, store);
    let refill_own = refiller(&own_card, store, own::fill_own);
    let plugin_group = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let plugin_keys = group(&plugin_group, "Plugins' actions");
    own::fill_plugin_keys(&plugin_keys, store);
    let refill_plugins = refiller(&plugin_keys, store, own::fill_plugin_keys);

    // A change of style or of a key can leave your own keys on Slipstream's, or free them.
    let refill = move || {
        refill_own();
        refill_plugins();
    };
    keys.on_change(refill.clone());
    let styles = styles(store, &keys, refill);
    let heading = gtk::Box::new(gtk::Orientation::Vertical, 7);
    heading.append(&label("STYLE", "group-title"));
    heading.append(&styles);
    page.append(&heading);
    page.append(keys.widget());
    page.append(&own_group);
    page.append(&plugin_group);
    own::fill_app_shortcuts(&group(&page, "Apps' own shortcuts"), store);
    page.upcast()
}

/// The three styles side by side, as one choice: each with what it's like, and how many keys
/// you changed in it.
fn styles(
    store: &Store,
    keys: &Rc<changing::Section>,
    also: impl Fn() + Clone + 'static,
) -> gtk::Widget {
    let card = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .homogeneous(true)
        .css_classes(["card", "styles"])
        .build();
    // The summaries fill their cards to the same height, without the card growing to fill a
    // short page.
    card.set_vexpand(false);
    let chosen = store.get().keys.style;
    let mut first: Option<gtk::ToggleButton> = None;
    let notes: Rc<RefCell<Vec<(KeyStyle, gtk::Box, gtk::Label)>>> = Rc::default();
    for style in KeyStyle::ALL {
        let pick = gtk::ToggleButton::builder()
            .active(style == chosen)
            .css_classes(["style-pick"])
            .build();
        if let Some(first) = &first {
            pick.set_group(Some(first));
        }
        let inside = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        let title = label(style.label(), "style-title");
        title.set_hexpand(true);
        top.append(&title);
        // How many keys were changed goes on a line of its own, so a narrow window has room.
        let note = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        note.append(&marker());
        let counted = label("", "style-note");
        note.append(&counted);
        let dot = gtk::Box::builder()
            .css_classes(["dot"])
            .valign(gtk::Align::Center)
            .build();
        dot.append(&gtk::Box::builder().css_classes(["dot-ink"]).build());
        top.append(&dot);
        inside.append(&top);
        inside.append(&note);
        let summary = label(style.summary(), "row-sub");
        summary.set_vexpand(true);
        summary.set_valign(gtk::Align::Start);
        inside.append(&summary);
        pick.set_child(Some(&inside));
        pick.update_property(&[gtk::accessible::Property::Label(style.label())]);
        notes.borrow_mut().push((style, note, counted));
        let (store, keys, also, notes) = (store.clone(), keys.clone(), also.clone(), notes.clone());
        pick.connect_toggled(move |pick| {
            if pick.is_active() {
                store.change(move |settings| settings.keys.style = style);
                keys.show_style(style);
                count_changes(&store, &notes.borrow());
                also();
            }
        });
        card.append(&pick);
        first.get_or_insert(pick);
    }
    count_changes(store, &notes.borrow());
    // Changing a key changes the count beside its style.
    keys.on_change({
        let (store, notes) = (store.clone(), notes.clone());
        move || count_changes(&store, &notes.borrow())
    });
    card.upcast()
}

/// "2 keys changed" beside each style that has any. Its line is kept while empty, so the first
/// change doesn't push the page down.
fn count_changes(store: &Store, notes: &[(KeyStyle, gtk::Box, gtk::Label)]) {
    let keys = store.get().keys;
    for (style, note, counted) in notes {
        let count = keys.changes_in(*style).count();
        note.set_opacity(if count > 0 { 1.0 } else { 0.0 });
        counted.set_text(&match count {
            0 => String::new(),
            1 => "1 key changed".to_string(),
            count => format!("{count} keys changed"),
        });
    }
}

/// The mark of a key you changed, beside words: a keycap with its corner folded over.
fn marker() -> gtk::Box {
    gtk::Box::builder()
        .css_classes(["fold"])
        .valign(gtk::Align::Center)
        .accessible_role(gtk::AccessibleRole::Presentation)
        .build()
}

/// The keys pressed, as the shortcuts specification writes them, or none for a modifier alone.
fn pressed(
    controller: &gtk::EventControllerKey,
    key: gtk::gdk::Key,
    keycode: u32,
    state: gtk::gdk::ModifierType,
) -> Option<String> {
    // The key's own symbol, as it reads without Shift: Shift+1 is 1 held with Shift. On a number
    // row that types digits only with Shift (French, Czech), the key is its digit, as Slipstream
    // reads it, so the keys recorded here are the keys that work.
    let translate = |held| {
        controller.widget().and_then(|widget| {
            widget
                .display()
                .translate_key(keycode, held, controller.group() as i32)
                .map(|(sym, ..)| sym)
        })
    };
    let plain = translate(gtk::gdk::ModifierType::empty()).unwrap_or(key);
    let is_digit = |sym: gtk::gdk::Key| sym.to_unicode().is_some_and(|c| c.is_ascii_digit());
    let plain = match translate(gtk::gdk::ModifierType::SHIFT_MASK) {
        Some(shifted) if is_digit(shifted) && !is_digit(plain) => shifted,
        _ => plain,
    };
    let name = plain.name().filter(|name| !is_modifier(name))?;
    let mut spec = String::new();
    for (mask, part) in [
        (gtk::gdk::ModifierType::SUPER_MASK, "LOGO+"),
        (gtk::gdk::ModifierType::CONTROL_MASK, "CTRL+"),
        (gtk::gdk::ModifierType::ALT_MASK, "ALT+"),
        (gtk::gdk::ModifierType::SHIFT_MASK, "SHIFT+"),
    ] {
        if state.contains(mask) {
            spec.push_str(part);
        }
    }
    spec.push_str(&name);
    Some(spec)
}

/// Whether Esc was pressed on its own, which stops listening for keys.
fn is_plain(key: gtk::gdk::Key, wanted: gtk::gdk::Key, state: gtk::gdk::ModifierType) -> bool {
    let held = gtk::gdk::ModifierType::CONTROL_MASK
        | gtk::gdk::ModifierType::ALT_MASK
        | gtk::gdk::ModifierType::SUPER_MASK
        | gtk::gdk::ModifierType::SHIFT_MASK;
    key == wanted && !state.intersects(held)
}

/// Whether a key's symbol name is a modifier's, which only ever goes with another key.
fn is_modifier(name: &str) -> bool {
    [
        "Shift",
        "Control",
        "Alt",
        "Super",
        "Meta",
        "Hyper",
        "ISO_Level",
        "Num_Lock",
    ]
    .iter()
    .any(|prefix| name.starts_with(prefix))
}

/// The window `widget` is in, to hold every key while keys are being pressed for a shortcut.
/// While keys are pressed for a shortcut, or to find one, the window takes every key:
/// Slipstream's own, and the window's own Ctrl+W and Ctrl+Q, which would close it.
fn hold_keys(widget: &impl IsA<gtk::Widget>, on: bool) {
    if let Some(toplevel) = toplevel(widget) {
        match on {
            true => toplevel.inhibit_system_shortcuts(None::<&gtk::gdk::Event>),
            false => toplevel.restore_system_shortcuts(),
        }
    }
    if let Some(window) = widget.root() {
        window.action_set_enabled("window.close", !on);
    }
}

fn toplevel(widget: &impl IsA<gtk::Widget>) -> Option<gtk::gdk::Toplevel> {
    widget
        .root()
        .and_then(|root| root.surface())
        .and_then(|surface| surface.downcast::<gtk::gdk::Toplevel>().ok())
}

/// `does` as a sentence's start: its first letter a capital.
fn sentence(does: &str) -> String {
    let mut chars = does.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}
