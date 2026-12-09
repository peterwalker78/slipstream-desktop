//! What the Settings app needs to show Slipstream's own keys and change them, so that it needs
//! no keyboard tables of its own.
//!
//! `slipstream --key-rows STYLE` prints, a line each, separated by tabs:
//!
//! - `group TITLE`: a group of the list, as the shortcut sheet has them.
//! - `row DOES`: a row of the group, what it does as the sheet says it.
//! - `key ID WAS NOW LABEL WAS-LABEL FLAGS`: one of the row's keys. `ID` is what it does, or its
//!   set's name; `WAS` and `NOW` are its keys as the style has them and as they are now, written
//!   as the XDG shortcuts specification writes them (for a set, the keys held with it alone), and
//!   `NOW` is empty when it's turned off. The labels are the keycaps, now and as the style has
//!   them. `FLAGS` is `-`, or a comma-separated list of `set`, `locked` and `changed`.
//! - `fixed CAP`: a key of the row that never changes, such as a tapped Super or a swipe.
//! - `bind HELD KEY SHORT MOVED ID`: a key in force, for the keyboard map: the keys held with
//!   it, the key's name, a word or two for what it does, `1` when it was moved, and the `ID` of
//!   its row's key.
//! - `kept HELD KEY`: a key on the map kept for typing aids, screen readers and games.
//!
//! `slipstream --check-change STYLE ID WAS NOW` judges moving one key, or a set, to `NOW`:
//!
//! - `ok NOW LABEL WARNING`, with a warning when apps use the keys too.
//! - `clash NOW LABEL OTHER-DOES OTHER-ID OTHER-WAS`: another key is already there, and can be
//!   swapped or turned off.
//! - `refused SENTENCE`, saying why.

use smithay::input::keyboard::{Keysym, xkb};

use slipstream_config::{KeyStyle, Keys, shortcuts::Granted};

use crate::changed_keys::{self, alias, is_locked};
use crate::keys::{self, Action, Binding, Mods};
use crate::sheet;
use crate::shortcuts::trigger::{self, Refusal, Trigger};

/// The keys on the Settings app's keyboard map, by name.
const MAP_KEYS: &[&str] = &[
    "Escape",
    "Insert",
    "Caps_Lock",
    "F1",
    "F2",
    "F3",
    "F4",
    "F5",
    "F6",
    "F7",
    "F8",
    "F9",
    "F10",
    "F11",
    "F12",
    "Print",
    "Delete",
    "grave",
    "1",
    "2",
    "3",
    "4",
    "5",
    "6",
    "7",
    "8",
    "9",
    "0",
    "minus",
    "equal",
    "BackSpace",
    "Home",
    "Tab",
    "q",
    "w",
    "e",
    "r",
    "t",
    "y",
    "u",
    "i",
    "o",
    "p",
    "bracketleft",
    "bracketright",
    "backslash",
    "Prior",
    "a",
    "s",
    "d",
    "f",
    "g",
    "h",
    "j",
    "k",
    "l",
    "semicolon",
    "apostrophe",
    "Return",
    "Next",
    "z",
    "x",
    "c",
    "v",
    "b",
    "n",
    "m",
    "comma",
    "period",
    "slash",
    "End",
    "space",
    "Left",
    "Down",
    "Up",
    "Right",
];

/// Every combination of held keys that has Ctrl, Alt or Super in it.
fn held_combinations() -> Vec<Mods> {
    (0..16u8)
        .map(|bits| Mods {
            logo: bits & 1 != 0,
            ctrl: bits & 2 != 0,
            alt: bits & 4 != 0,
            shift: bits & 8 != 0,
        })
        .filter(|mods| mods.logo || mods.ctrl || mods.alt)
        .collect()
}

/// A key as a keycap: `Super+⏎`, `Alt+F4`.
fn cap(mods: Mods, key: Keysym) -> String {
    sheet::keycaps(&[(mods, key)]).join("  ")
}

/// `bindings` without the keys a layout reports in place of another of them.
fn without_aliases(bindings: &[(Mods, Keysym)]) -> Vec<(Mods, Keysym)> {
    bindings
        .iter()
        .filter(|(mods, key)| {
            !bindings
                .iter()
                .any(|(held, other)| held == mods && alias(*other) == Some(*key))
        })
        .copied()
        .collect()
}

/// The sets' keys held with them, each with any Shift it adds left out: Alt for Alt+Tab and
/// Alt+Shift+Tab.
fn bases(bindings: &[(Mods, Keysym)]) -> Vec<Mods> {
    let mut bases: Vec<Mods> = Vec::new();
    for (mods, _) in bindings {
        let unshifted = Mods {
            shift: false,
            ..*mods
        };
        let base = match mods.shift && bindings.iter().any(|(held, _)| *held == unshifted) {
            true => unshifted,
            false => *mods,
        };
        if !bases.contains(&base) {
            bases.push(base);
        }
    }
    bases
}

/// Whether `mods` is `base`, or `base` with Shift added.
fn in_base(mods: Mods, base: Mods) -> bool {
    mods == base
        || (!base.shift
            && mods
                == Mods {
                    shift: true,
                    ..base
                })
}

/// `slipstream --key-rows`.
pub fn rows(keys: &Keys, style: KeyStyle) -> String {
    let defaults = keys::checked(keys::defaults(style), style);
    let in_force = changed_keys::in_style(keys, style);
    let tap = keys::taps_super(style);
    let mut text = String::new();
    let mut line = |fields: &[&str]| {
        text.push_str(&fields.join("\t"));
        text.push('\n');
    };
    for section in sheet::sections(&defaults, tap) {
        if section.rows.is_empty() {
            continue;
        }
        line(&["group", section.group.title()]);
        for row in &section.rows {
            line(&["row", &row.does]);
            if row.bindings.is_empty() {
                for key in &row.keys {
                    line(&["fixed", key]);
                }
                continue;
            }
            if tap && row.keys.first().is_some_and(|key| key == "Super") {
                line(&["fixed", "Super"]);
            }
            let action = |(mods, key): (Mods, Keysym)| keys::action_for(&defaults, mods, key);
            let set = action(row.bindings[0]).and_then(Action::set);
            let all_in_set = set.is_some()
                && row
                    .bindings
                    .iter()
                    .all(|binding| action(*binding).and_then(Action::set) == set);
            match (set, all_in_set) {
                (Some(set), true) => {
                    for base in bases(&row.bindings) {
                        let was = trigger::held_spec(base);
                        let change = keys
                            .changes_in(style)
                            .find(|change| change.action == set && change.was == was);
                        let now = change.map_or(was.clone(), |change| change.keys.clone());
                        let was_caps: Vec<(Mods, Keysym)> = row
                            .bindings
                            .iter()
                            .filter(|(mods, _)| in_base(*mods, base))
                            .copied()
                            .collect();
                        let label = trigger::parse_held(&now)
                            .map(|held| {
                                let now_caps: Vec<(Mods, Keysym)> = in_force
                                    .bindings
                                    .iter()
                                    .filter(|b| {
                                        b.action.set() == Some(set) && in_base(b.mods, held)
                                    })
                                    .map(|b| (b.mods, b.key))
                                    .collect();
                                sheet::keycaps(&without_aliases(&now_caps)).join("  ")
                            })
                            .unwrap_or_default();
                        let was_label = sheet::keycaps(&without_aliases(&was_caps)).join("  ");
                        let flags = if change.is_some() {
                            "set,changed"
                        } else {
                            "set"
                        };
                        line(&["key", set, &was, &now, &label, &was_label, flags]);
                    }
                }
                _ => {
                    for (mods, key) in without_aliases(&row.bindings) {
                        let Some(does) = action((mods, key)) else {
                            continue;
                        };
                        let id = does.id();
                        let was = Trigger::from_press(mods, key).spec();
                        let change = keys
                            .changes_in(style)
                            .find(|change| change.action == id && change.was == was);
                        let now = change.map_or(was.clone(), |change| change.keys.clone());
                        let label = Trigger::parse(&now)
                            .map(|t| cap(t.mods, t.key))
                            .unwrap_or_default();
                        let locked = is_locked(&Binding {
                            mods,
                            key,
                            action: does,
                        });
                        let flags = match (locked, change.is_some()) {
                            (true, _) => "locked",
                            (false, true) => "changed",
                            (false, false) => "-",
                        };
                        line(&["key", &id, &was, &now, &label, &cap(mods, key), flags]);
                    }
                }
            }
        }
    }
    for binding in &in_force.bindings {
        let moved = in_force.moved.contains(&(binding.mods, binding.key));
        line(&[
            "bind",
            &trigger::held_spec(binding.mods),
            &xkb::keysym_get_name(binding.key),
            binding.action.short(),
            if moved { "1" } else { "0" },
            &binding
                .action
                .set()
                .map_or_else(|| binding.action.id(), str::to_string),
        ]);
    }
    for held in held_combinations() {
        for name in MAP_KEYS {
            let key = xkb::keysym_from_name(name, xkb::KEYSYM_NO_FLAGS);
            if keys::is_reserved_in(style, held, key) {
                line(&["kept", &trigger::held_spec(held), name]);
            }
        }
    }
    text
}

/// A change refused, in a sentence.
fn refused(sentence: &str) -> String {
    format!("refused\t{sentence}\n")
}

/// Why `t` can't be one of Slipstream's keys for anything: kept for typing aids, screen readers
/// and games, typing, one of the two keys that always get the person out, or a shortcut of their
/// own or an app's. `name` gives an app's name from its desktop file ID.
fn taken_elsewhere(
    t: Trigger,
    style: KeyStyle,
    keys: &Keys,
    locked: &[(Mods, Keysym)],
    granted: &Granted,
    name: &dyn Fn(&str) -> String,
) -> Option<String> {
    let label = t.label();
    if locked.contains(&(t.mods, t.key)) {
        return Some(format!(
            "{label} always gets you out, so it can't do anything else."
        ));
    }
    if let Err(refusal) = t.check_with(style, &[]) {
        return Some(refusal.say(&label));
    }
    if let Some(app) = keys
        .apps
        .iter()
        .find(|app| Trigger::parse(&app.keys) == Some(t))
    {
        return Some(Refusal::Opens(name(&app.app)).say(&label));
    }
    if keys
        .plugins
        .iter()
        .any(|plugin| Trigger::parse(&plugin.keys) == Some(t))
    {
        return Some(format!("{label} is one of your shortcuts for a plugin."));
    }
    granted
        .held_by_another(&t.spec(), "")
        .map(|app| Refusal::Taken(app.to_string()).say(&label))
}

/// A warning for keys apps use for themselves: any without Super.
fn warning(mods: Mods, label: &str) -> String {
    match mods.logo {
        true => String::new(),
        false => format!("Apps use {label} too. Once it's Slipstream's, it won't reach them."),
    }
}

/// `slipstream --check-change`. `name` gives an app's name from its desktop file ID.
pub fn check(
    keys: &Keys,
    style: KeyStyle,
    (id, was, now): (&str, &str, &str),
    granted: &Granted,
    name: &dyn Fn(&str) -> String,
) -> String {
    let defaults = keys::checked(keys::defaults(style), style);
    let locked: Vec<(Mods, Keysym)> = defaults
        .iter()
        .filter(|b| is_locked(b))
        .map(|b| (b.mods, b.key))
        .collect();
    // The keys in force with this one put back, so its own place counts as free.
    let mut others = keys.clone();
    others.put_back(style, id, was);
    let in_force = changed_keys::in_style(&others, style).bindings;
    if let Some(held) = trigger::parse_held(was) {
        return check_set(
            keys,
            style,
            (id, held, now),
            &defaults,
            &in_force,
            &locked,
            granted,
            name,
        );
    }
    let Some(was_t) = Trigger::parse(was) else {
        return refused("Those keys can't be read.");
    };
    let Some(this) = defaults
        .iter()
        .find(|b| b.action.id() == id && b.mods == was_t.mods && b.key == was_t.key)
    else {
        return refused("That isn't one of this style's keys.");
    };
    if is_locked(this) {
        return refused(&format!(
            "{} always gets you out, so it stays as it is.",
            cap(this.mods, this.key)
        ));
    }
    if now.is_empty() {
        return "ok\t\t\t\n".to_string();
    }
    let Some(t) = Trigger::parse(now) else {
        return refused("Those keys can't be read.");
    };
    let label = cap(t.mods, t.key);
    if let Some(why) = taken_elsewhere(t, style, keys, &locked, granted, name) {
        return refused(&why);
    }
    if let Some(other) = keys::action_for(&in_force, t.mods, t.key)
        && other != this.action
    {
        if other.set().is_some() {
            return refused(&format!(
                "{label} already belongs to {}. Change that first, or pick other keys.",
                sheet_name(other)
            ));
        }
        let other_id = other.id();
        let other_was = keys
            .changes_in(style)
            .find(|change| change.action == other_id && Trigger::parse(&change.keys) == Some(t))
            .map_or_else(|| t.spec(), |change| change.was.clone());
        return format!(
            "clash\t{}\t{label}\t{}\t{other_id}\t{other_was}\n",
            t.spec(),
            sheet_name(other)
        );
    }
    let warn = match t == was_t {
        true => String::new(),
        false => warning(t.mods, &label),
    };
    format!("ok\t{}\t{label}\t{warn}\n", t.spec())
}

/// What an action does, as a sentence starts: "Fill the space, and back".
fn sheet_name(action: Action) -> String {
    let does = action.describe();
    let mut chars = does.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().collect::<String>() + chars.as_str())
        .unwrap_or_default()
}

/// The same for a set, whose held keys change all at once.
#[allow(clippy::too_many_arguments)]
fn check_set(
    keys: &Keys,
    style: KeyStyle,
    (id, held, now): (&str, Mods, &str),
    defaults: &[Binding],
    in_force: &[Binding],
    locked: &[(Mods, Keysym)],
    granted: &Granted,
    name: &dyn Fn(&str) -> String,
) -> String {
    let members: Vec<&Binding> = defaults
        .iter()
        .filter(|b| b.action.set() == Some(id) && in_base(b.mods, held))
        .collect();
    if members.is_empty() {
        return refused("That isn't one of this style's keys.");
    }
    if now.is_empty() {
        return "ok\t\t\t\n".to_string();
    }
    let Some(now_held) = trigger::parse_held(now).filter(|m| m.logo || m.ctrl || m.alt) else {
        return refused("Hold Ctrl, Alt or Super with these keys.");
    };
    let moved: Vec<(Mods, Keysym)> = members
        .iter()
        .map(|b| {
            let mods = match b.mods == held {
                true => now_held,
                false => Mods {
                    shift: true,
                    ..now_held
                },
            };
            (mods, b.key)
        })
        .collect();
    for (mods, key) in &moved {
        let t = Trigger::from_press(*mods, *key);
        if let Some(why) = taken_elsewhere(t, style, keys, locked, granted, name) {
            return refused(&why);
        }
        if let Some(other) = keys::action_for(in_force, *mods, *key)
            && other.set() != Some(id)
        {
            return refused(&format!(
                "{} already belongs to {}. Change that first, or hold other keys.",
                t.label(),
                sheet_name(other)
            ));
        }
    }
    let label = sheet::keycaps(&without_aliases(&moved)).join("  ");
    let warn = match now_held == held {
        true => String::new(),
        false => warning(now_held, &label),
    };
    format!("ok\t{}\t{label}\t{warn}\n", trigger::held_spec(now_held))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_name(id: &str) -> String {
        id.to_string()
    }

    fn judge(keys: &Keys, change: (&str, &str, &str)) -> String {
        check(keys, KeyStyle::Windows, change, &Granted::new(), &no_name)
    }

    #[test]
    fn every_row_of_the_sheet_is_listed_with_its_keys() {
        let rows = rows(&Keys::default(), KeyStyle::Windows);
        assert!(
            rows.contains("key\tclose\tALT+F4\tALT+F4\tAlt+F4\tAlt+F4\t-\n"),
            "{rows}"
        );
        assert!(rows.contains("key\tfocus\tLOGO\tLOGO\tSuper+← → ↑ ↓\tSuper+← → ↑ ↓\tset\n"));
        assert!(rows.contains("key\tway-out\tCTRL+ALT+Delete\tCTRL+ALT+Delete\t"));
        assert!(rows.contains("\tlocked\n"));
        assert!(rows.contains("fixed\tSuper\n"));
        assert!(rows.contains("fixed\t3 fingers ← →\n"));
        assert!(rows.contains("bind\tALT\tF4\tclose\t0\tclose\n"));
        assert!(rows.contains("kept\tCTRL\tspace\n"));
    }

    #[test]
    fn every_changed_key_shows_wherever_keys_are_listed() {
        let mut keys = Keys::default();
        keys.change_key(KeyStyle::Windows, "close", "ALT+F4", "LOGO+c");
        keys.change_key(KeyStyle::Windows, "focus", "LOGO", "ALT+LOGO");
        let rows = rows(&keys, KeyStyle::Windows);
        assert!(
            rows.contains("key\tclose\tALT+F4\tLOGO+c\tSuper+C\tAlt+F4\tchanged\n"),
            "{rows}"
        );
        assert!(rows.contains("key\tfocus\tLOGO\tALT+LOGO\tSuper+Alt+← → ↑ ↓\t"));
        assert!(rows.contains("bind\tLOGO\tc\tclose\t1\tclose\n"));
        assert!(!rows.contains("bind\tALT\tF4\t"));
        // The shortcut sheet follows too.
        let bindings = changed_keys::in_force(&keys).bindings;
        let sections = sheet::sections(&bindings, true);
        let close = sections
            .iter()
            .flat_map(|section| &section.rows)
            .find(|row| row.does == "close window")
            .expect("a row for closing the window");
        assert_eq!(close.keys, ["Super+C"]);
    }

    #[test]
    fn a_change_onto_another_key_offers_a_swap() {
        let said = judge(&Keys::default(), ("close", "ALT+F4", "LOGO+f"));
        assert_eq!(
            said,
            "clash\tLOGO+f\tSuper+F\tFill the space, and back\tfill\tLOGO+f\n"
        );
    }

    #[test]
    fn a_change_that_takes_a_reserved_or_typing_key_is_refused() {
        for keys in ["CTRL+SHIFT+w", "CTRL+space", "w", "SHIFT+w"] {
            let said = judge(&Keys::default(), ("close", "ALT+F4", keys));
            assert!(said.starts_with("refused\t"), "{keys}: {said}");
        }
        // Nor the two ways out.
        for keys in ["CTRL+ALT+Delete", "LOGO+Escape"] {
            let said = judge(&Keys::default(), ("close", "ALT+F4", keys));
            assert!(said.contains("always gets you out"), "{said}");
        }
        let said = judge(&Keys::default(), ("way-out", "CTRL+ALT+Delete", "LOGO+End"));
        assert!(said.starts_with("refused\t"), "{said}");
    }

    #[test]
    fn a_change_onto_your_own_shortcut_is_refused() {
        let mut keys = Keys::default();
        keys.add_app_key("LOGO+g", "org.example.Files");
        let said = judge(&keys, ("close", "ALT+F4", "LOGO+g"));
        assert_eq!(said, "refused\tSuper+G already opens org.example.Files.\n");
    }

    #[test]
    fn keys_apps_use_are_allowed_with_a_warning() {
        let said = judge(&Keys::default(), ("close", "ALT+F4", "CTRL+w"));
        assert!(
            said.starts_with("ok\tCTRL+w\tCtrl+W\tApps use Ctrl+W too."),
            "{said}"
        );
        let said = judge(&Keys::default(), ("close", "ALT+F4", "LOGO+c"));
        assert_eq!(said, "ok\tLOGO+c\tSuper+C\t\n");
    }

    #[test]
    fn a_set_moves_whole_or_not_at_all() {
        let said = judge(&Keys::default(), ("focus", "LOGO", "ALT+LOGO"));
        // Super+Alt and the arrows already move the window.
        assert!(said.starts_with("refused\t"), "{said}");
        let said = judge(&Keys::default(), ("focus", "LOGO", "CTRL+ALT+LOGO"));
        assert!(said.starts_with("ok\tLOGO+CTRL+ALT\t"), "{said}");
        let said = judge(&Keys::default(), ("switch-window", "ALT", "LOGO"));
        // Super+Tab is bullet time.
        assert!(said.starts_with("refused\t"), "{said}");
    }

    #[test]
    fn a_key_moved_back_to_its_own_place_is_fine() {
        let mut keys = Keys::default();
        keys.change_key(KeyStyle::Windows, "close", "ALT+F4", "LOGO+c");
        let said = judge(&keys, ("close", "ALT+F4", "ALT+F4"));
        assert_eq!(said, "ok\tALT+F4\tAlt+F4\t\n");
    }
}
