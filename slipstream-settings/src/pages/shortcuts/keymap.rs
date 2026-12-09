//! A 75% keyboard, drawn as buttons on a grid of quarter keys, for seeing which keys are taken
//! while some are held, and picking one.

use super::*;

/// One key of the map.
pub struct MapKey {
    /// The key's name as the shortcuts specification writes it, or for a held key the name it
    /// has there (`LOGO`, `CTRL`, `ALT`, `SHIFT`).
    pub name: &'static str,
    pub legend: &'static str,
    /// Its width, in quarters of a key.
    pub quarters: i32,
    pub kind: Kind,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Key,
    /// A key held with others: pressing it on the map holds it or lets it go.
    Held,
    /// Fn, which never reaches the desktop.
    Inert,
}

const fn key(name: &'static str, legend: &'static str) -> MapKey {
    MapKey {
        name,
        legend,
        quarters: 4,
        kind: Kind::Key,
    }
}

const fn wide(name: &'static str, legend: &'static str, quarters: i32) -> MapKey {
    MapKey {
        name,
        legend,
        quarters,
        kind: Kind::Key,
    }
}

const fn held(name: &'static str, legend: &'static str, quarters: i32) -> MapKey {
    MapKey {
        name,
        legend,
        quarters,
        kind: Kind::Held,
    }
}

/// Every row adds up to 64 quarters.
pub const ROWS: [&[MapKey]; 6] = [
    &[
        key("Escape", "Esc"),
        key("F1", "F1"),
        key("F2", "F2"),
        key("F3", "F3"),
        key("F4", "F4"),
        key("F5", "F5"),
        key("F6", "F6"),
        key("F7", "F7"),
        key("F8", "F8"),
        key("F9", "F9"),
        key("F10", "F10"),
        key("F11", "F11"),
        key("F12", "F12"),
        key("Print", "Prt"),
        key("Insert", "Ins"),
        key("Delete", "Del"),
    ],
    &[
        key("grave", "`"),
        key("1", "1"),
        key("2", "2"),
        key("3", "3"),
        key("4", "4"),
        key("5", "5"),
        key("6", "6"),
        key("7", "7"),
        key("8", "8"),
        key("9", "9"),
        key("0", "0"),
        key("minus", "-"),
        key("equal", "="),
        wide("BackSpace", "Bksp", 8),
        key("Home", "Home"),
    ],
    &[
        wide("Tab", "Tab", 6),
        key("q", "Q"),
        key("w", "W"),
        key("e", "E"),
        key("r", "R"),
        key("t", "T"),
        key("y", "Y"),
        key("u", "U"),
        key("i", "I"),
        key("o", "O"),
        key("p", "P"),
        key("bracketleft", "["),
        key("bracketright", "]"),
        wide("backslash", "\\", 6),
        key("Prior", "PgUp"),
    ],
    &[
        wide("Caps_Lock", "Caps", 7),
        key("a", "A"),
        key("s", "S"),
        key("d", "D"),
        key("f", "F"),
        key("g", "G"),
        key("h", "H"),
        key("j", "J"),
        key("k", "K"),
        key("l", "L"),
        key("semicolon", ";"),
        key("apostrophe", "'"),
        wide("Return", "Enter", 9),
        key("Next", "PgDn"),
    ],
    &[
        held("SHIFT", "Shift", 9),
        key("z", "Z"),
        key("x", "X"),
        key("c", "C"),
        key("v", "V"),
        key("b", "B"),
        key("n", "N"),
        key("m", "M"),
        key("comma", ","),
        key("period", "."),
        key("slash", "/"),
        held("SHIFT", "Shift", 7),
        key("Up", "↑"),
        key("End", "End"),
    ],
    &[
        held("CTRL", "Ctrl", 5),
        held("LOGO", "Super", 5),
        held("ALT", "Alt", 5),
        wide("space", "Space", 25),
        held("ALT", "Alt", 4),
        MapKey {
            name: "Fn",
            legend: "Fn",
            quarters: 4,
            kind: Kind::Inert,
        },
        held("CTRL", "Ctrl", 4),
        key("Left", "←"),
        key("Down", "↓"),
        key("Right", "→"),
    ],
];

/// How a key looks on the map just now.
#[derive(Default)]
pub struct Look {
    /// Its CSS classes beside `key`: `on`, `moved`, `kept`, `glow`, `ring`, `hit`, `held`.
    pub classes: Vec<&'static str>,
    /// A word or two for what it does.
    pub short: String,
    pub locked: bool,
    /// What a screen reader says of it.
    pub says: String,
}

/// Fills `grid` with the keyboard, each key looking as `look` says, and `press` called with the
/// key pressed.
pub fn fill(
    grid: &gtk::Grid,
    mut look: impl FnMut(&'static MapKey) -> Look,
    press: impl Fn(&'static MapKey) + Clone + 'static,
) {
    while let Some(child) = grid.first_child() {
        grid.remove(&child);
    }
    for (line, keys) in ROWS.iter().enumerate() {
        let mut column = 0;
        for map_key in keys.iter() {
            let look = look(map_key);
            let button = gtk::Button::builder()
                .css_classes(["key"])
                .focus_on_click(false)
                .build();
            for class in &look.classes {
                button.add_css_class(class);
            }
            let inside = gtk::Box::new(gtk::Orientation::Vertical, 0);
            let legend = gtk::Label::builder()
                .label(map_key.legend)
                .xalign(0.0)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .css_classes(["legend"])
                .build();
            inside.append(&legend);
            let short = gtk::Label::builder()
                .label(&look.short)
                .xalign(0.0)
                .yalign(1.0)
                .vexpand(true)
                .wrap(true)
                .wrap_mode(gtk::pango::WrapMode::WordChar)
                .lines(2)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .width_chars(1)
                .css_classes(["short"])
                .build();
            inside.append(&short);
            // The lock sits in the key's corner, over its legend if the key is narrow, so it
            // never makes the keyboard wider.
            let face = gtk::Overlay::builder().child(&inside).build();
            if look.locked {
                let lock = gtk::Image::builder()
                    .icon_name("slipstream-changes-prevent-symbolic")
                    .halign(gtk::Align::End)
                    .valign(gtk::Align::Start)
                    .css_classes(["lock"])
                    .build();
                face.add_overlay(&lock);
            }
            button.set_child(Some(&face));
            button.update_property(&[gtk::accessible::Property::Label(&look.says)]);
            if !look.says.is_empty() {
                button.set_tooltip_text(Some(&look.says));
            }
            if map_key.kind == Kind::Inert {
                button.set_sensitive(false);
            }
            let press = press.clone();
            button.connect_clicked(move |_| press(map_key));
            grid.attach(&button, column, line as i32, map_key.quarters, 1);
            column += map_key.quarters;
        }
    }
}

/// The key named `name` as its keycap reads: `F`, `⏎`, `PgUp`.
pub fn legend(name: &str) -> String {
    let on_map = ROWS
        .iter()
        .flat_map(|keys| keys.iter())
        .find(|map_key| map_key.name == name && map_key.kind == Kind::Key);
    match (name, on_map) {
        ("Return", _) => "⏎".to_string(),
        ("Print", _) => "Print".to_string(),
        (_, Some(map_key)) => map_key.legend.to_string(),
        _ => name.to_string(),
    }
}

/// `spec`, as the shortcuts specification writes it, as a keycap: `LOGO+SHIFT+s` as
/// `Super+Shift+S`.
pub fn cap(spec: &str) -> String {
    let (held, name) = spec.rsplit_once('+').unwrap_or(("", spec));
    let held = super::key_list::held_label(held);
    match held.is_empty() {
        true => legend(name),
        false => format!("{held}+{}", legend(name)),
    }
}

/// `spec` with the held key `name` held as well, or let go if it was.
pub fn toggle_held(spec: &str, name: &str) -> String {
    let mut held: Vec<&str> = spec.split('+').filter(|part| !part.is_empty()).collect();
    match held.iter().position(|part| *part == name) {
        Some(at) => {
            held.remove(at);
        }
        None => held.push(name),
    }
    ["LOGO", "CTRL", "ALT", "SHIFT"]
        .into_iter()
        .filter(|part| held.contains(part))
        .collect::<Vec<_>>()
        .join("+")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_row_of_the_keyboard_is_as_wide_as_the_rest() {
        for keys in ROWS {
            assert_eq!(keys.iter().map(|key| key.quarters).sum::<i32>(), 64);
        }
    }

    #[test]
    fn keys_read_as_their_keycaps() {
        assert_eq!(cap("LOGO+SHIFT+s"), "Super+Shift+S");
        assert_eq!(cap("CTRL+ALT+Delete"), "Ctrl+Alt+Del");
        assert_eq!(cap("LOGO+Return"), "Super+⏎");
        assert_eq!(cap("Print"), "Print");
    }

    #[test]
    fn a_held_key_on_the_map_is_held_and_let_go() {
        assert_eq!(toggle_held("LOGO", "SHIFT"), "LOGO+SHIFT");
        assert_eq!(toggle_held("ALT+SHIFT", "LOGO"), "LOGO+ALT+SHIFT");
        assert_eq!(toggle_held("LOGO", "LOGO"), "");
    }
}
