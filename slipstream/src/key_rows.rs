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
//! - `fixed CAP`: a key of the row that never changes, such as a swipe.
//!
//! A tapped Super is a `key` with the ID `super-tap`, `WAS` `tap` and `NOW` `tap`, or empty when
//! it's turned off: it can only go off and back on.
//! - `bind HELD KEY ID`: a key in force, to find by pressing it: the keys held with it, the
//!   key's name, and the `ID` of its row's key.
//!
//! `slipstream --check-change STYLE ID WAS NOW` judges moving one key, or a set, to `NOW`:
//!
//! - `ok NOW LABEL WARNING`, with a warning when apps use the keys too.
//! - `clash NOW LABEL OTHER-DOES OTHER-ID OTHER-WAS`: another key is already there, and can be
//!   swapped or turned off.
//! - `refused SENTENCE`, saying why.

use smithay::input::keyboard::{Keysym, xkb};

use slipstream_config::{
    FUNCTION_KEYS, KeyStyle, Keys, NUMBER_KEYS, SUPER_TAP, TAP, WORKSPACE_KEYS, shortcuts::Granted,
};

use crate::changed_keys::{self, alias, is_locked};
use crate::keys::{self, Action, Binding, Mods};
use crate::sheet;
use crate::shortcuts::trigger::{self, Refusal, Trigger};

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
                let off = keys.super_tap_off(style);
                let (now, label, flags) = match off {
                    true => ("", "", "changed"),
                    false => (TAP, "Super", "-"),
                };
                line(&["key", SUPER_TAP, TAP, now, label, "a tap of Super", flags]);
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
                        // On F1–F9, the workspace keys count as changed, and Put back puts
                        // them on the number keys again.
                        let on_function_keys =
                            keys.workspaces_on_function_keys(style) && is_workspace_set(set);
                        let flags = if change.is_some() || on_function_keys {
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
        line(&[
            "bind",
            &trigger::held_spec(binding.mods),
            &xkb::keysym_get_name(binding.key),
            &binding
                .action
                .set()
                .map_or_else(|| binding.action.id(), str::to_string),
        ]);
    }
    text
}

/// A change refused, in a sentence.
fn refused(sentence: &str) -> String {
    format!("refused\t{sentence}\n")
}

/// Why `t` can't be one of Slipstream's keys for anything: a console or emergency key, typing,
/// one of the two keys that always get the person out, or a shortcut of their own or an app's.
/// `name` gives an app's name from its desktop file ID.
fn taken_elsewhere(
    t: Trigger,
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
    if let Some(why) = keys::never_shortcut(t.mods, t.key, &label) {
        return Some(why);
    }
    // Keys kept for typing aids and the like are the person's to take, with a warning.
    if t.types() {
        return Some(Refusal::Types.say(&label));
    }
    if let Some(app) = keys
        .apps
        .iter()
        .find(|app| Trigger::parse(&app.keys) == Some(t))
    {
        return Some(match app.runs() {
            Some(command) => Refusal::Runs(command.to_string()).say(&label),
            None => Refusal::Opens(name(&app.app)).say(&label),
        });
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

/// A warning for keys something else uses: those kept for typing aids, screen readers and games,
/// and any without Super, which apps use for themselves.
fn warning(style: KeyStyle, mods: Mods, key: Keysym, label: &str) -> String {
    if keys::is_reserved_in(style, mods, key) {
        return format!(
            "Typing aids, screen readers, games and apps may use {label}. Once it's \
             Slipstream's, it won't reach them."
        );
    }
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
    let defaults = keys::checked(changed_keys::base(keys, style), style);
    let locked: Vec<(Mods, Keysym)> = defaults
        .iter()
        .filter(|b| is_locked(b))
        .map(|b| (b.mods, b.key))
        .collect();
    if id == WORKSPACE_KEYS {
        return check_workspace_keys(keys, style, now == FUNCTION_KEYS, &locked, granted, name);
    }
    if id == SUPER_TAP {
        return match (keys::taps_super(style), now) {
            (false, _) => refused("This style doesn't tap Super."),
            (true, "") => "ok\t\t\t\n".to_string(),
            (true, TAP) => "ok\ttap\tSuper\t\n".to_string(),
            (true, _) => refused("Tapping Super can only be turned off, or back on."),
        };
    }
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
    // The keys it came with are always its own to go back to, Print alone included.
    if t != was_t
        && let Some(why) = taken_elsewhere(t, keys, &locked, granted, name)
    {
        return refused(&why);
    }
    // Another of the same action's keys already there, moved or as it came.
    let own_other_there = keys.changes_in(style).any(|change| {
        change.action == id && change.was != was && Trigger::parse(&change.keys) == Some(t)
    }) || (t != was_t
        && keys::action_for(&in_force, t.mods, t.key) == Some(this.action));
    if own_other_there {
        return refused(&format!("{label} is already one of its keys."));
    }
    let holder = keys::action_for(&in_force, t.mods, t.key);
    if let Some(other) = holder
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
        false => warning(style, t.mods, t.key, &label),
    };
    format!("ok\t{}\t{label}\t{warn}\n", t.spec())
}

/// Whether `set` is going to a workspace or sending a window there, whose keys can be F1–F9.
fn is_workspace_set(set: &str) -> bool {
    [Action::Workspace(1), Action::MoveToWorkspace(1)]
        .iter()
        .any(|action| action.set() == Some(set))
}

/// Moving the workspace keys to F1–F9, or back to the number keys, with whatever keys are held
/// with them now: refused if any would land on keys no shortcut may take, or that something else
/// has.
fn check_workspace_keys(
    keys: &Keys,
    style: KeyStyle,
    function_keys: bool,
    locked: &[(Mods, Keysym)],
    granted: &Granted,
    name: &dyn Fn(&str) -> String,
) -> String {
    let now = match function_keys {
        true => FUNCTION_KEYS,
        false => NUMBER_KEYS,
    };
    let mut after = keys.clone();
    after.change_key(style, WORKSPACE_KEYS, NUMBER_KEYS, now);
    let is_workspace_key =
        |b: &Binding| matches!(b.action, Action::Workspace(_) | Action::MoveToWorkspace(_));
    // Their keys with the held keys as changed, before anything is dropped for being kept, as
    // `changed_keys` moves a set.
    let mut wanted: Vec<Binding> = changed_keys::base(&after, style)
        .into_iter()
        .filter(|b| is_workspace_key(b))
        .collect();
    for change in after.changes_in(style) {
        let Some(held) = trigger::parse_held(&change.was) else {
            continue;
        };
        let now = trigger::parse_held(&change.keys);
        wanted.retain_mut(|b| {
            if b.action.set() != Some(change.action.as_str()) || !in_base(b.mods, held) {
                return true;
            }
            let Some(now) = now else {
                return false;
            };
            b.mods = match b.mods == held {
                true => now,
                false => Mods { shift: true, ..now },
            };
            true
        });
    }
    // The keys as they are, since moving keys onto others pushes those out.
    let in_force = changed_keys::in_style(keys, style).bindings;
    for b in &wanted {
        let t = Trigger::from_press(b.mods, b.key);
        if let Some(why) = taken_elsewhere(t, keys, locked, granted, name) {
            return refused(&why);
        }
        if let Some(other) = in_force
            .iter()
            .find(|other| other.mods == b.mods && other.key == b.key && !is_workspace_key(other))
        {
            return refused(&format!(
                "{} already belongs to {}. Change that first, or hold other keys with these.",
                t.label(),
                sheet_name(other.action)
            ));
        }
    }
    // Moving onto keys apps may use is allowed, with the warning any other change gives.
    let warn = wanted
        .iter()
        .map(|b| {
            warning(
                style,
                b.mods,
                b.key,
                &Trigger::from_press(b.mods, b.key).label(),
            )
        })
        .find(|warn| !warn.is_empty())
        .unwrap_or_default();
    format!("ok\t{now}\t\t{warn}\n")
}

/// The other changes of `style` to put back with one: any left on keys it goes back to, which
/// would leave two actions on the same keys, and any on keys those go back to, in turn. Each is
/// `(action, was)`, as `slipstream --put-back` lists them.
pub fn put_back_together(
    keys: &Keys,
    style: KeyStyle,
    id: &str,
    was: &str,
) -> Vec<(String, String)> {
    let defaults = changed_keys::base(keys, style);
    let mut keys = keys.clone();
    let mut also: Vec<(String, String)> = Vec::new();
    let mut queue = vec![(id.to_string(), was.to_string())];
    if is_workspace_set(id) && keys.workspaces_on_function_keys(style) {
        also.push((WORKSPACE_KEYS.to_string(), NUMBER_KEYS.to_string()));
        keys.put_back(style, WORKSPACE_KEYS, NUMBER_KEYS);
    }
    while let Some((id, was)) = queue.pop() {
        if !keys
            .changes_in(style)
            .any(|change| change.action == id && change.was == was)
        {
            continue;
        }
        keys.put_back(style, &id, &was);
        // The keys it has again, as the style has them.
        let back: Vec<&Binding> = match trigger::parse_held(&was) {
            Some(held) => defaults
                .iter()
                .filter(|b| b.action.set() == Some(id.as_str()) && in_base(b.mods, held))
                .collect(),
            None => {
                let Some(t) = Trigger::parse(&was) else {
                    continue;
                };
                defaults
                    .iter()
                    .filter(|b| b.action.id() == id && b.mods == t.mods && b.key == t.key)
                    .collect()
            }
        };
        // Another of its own keys moved onto the keys it goes back to goes back too.
        for change in keys.changes_in(style) {
            let on_mine = change.action == id
                && change.was != was
                && Trigger::parse(&change.keys).is_some_and(|t| {
                    back.iter()
                        .any(|mine| mine.mods == t.mods && mine.key == t.key)
                });
            let found = (change.action.clone(), change.was.clone());
            if on_mine && !also.contains(&found) {
                also.push(found.clone());
                queue.push(found);
            }
        }
        let in_force = changed_keys::in_style(&keys, style).bindings;
        for mine in back {
            let on_them = in_force.iter().filter(|b| {
                b.action != mine.action
                    && b.mods == mine.mods
                    && (b.key == mine.key || alias(mine.key) == Some(b.key))
            });
            for other in on_them {
                let moved_there = keys
                    .changes_in(style)
                    .find(|change| match other.action.set() {
                        Some(set) => change.action == set,
                        None => {
                            change.action == other.action.id()
                                && Trigger::parse(&change.keys)
                                    .is_some_and(|t| t.mods == other.mods && t.key == other.key)
                        }
                    });
                if let Some(change) = moved_there {
                    let found = (change.action.clone(), change.was.clone());
                    if !also.contains(&found) {
                        also.push(found.clone());
                        queue.push(found);
                    }
                }
            }
        }
    }
    also
}

/// What an action does, as a sentence starts: "Fill the space, and back". Where two actions
/// share a row, each says which of them it is.
fn sheet_name(action: Action) -> String {
    let does = match action {
        Action::Rotate { clockwise: true } => "turn the layout a quarter clockwise",
        Action::Rotate { clockwise: false } => "turn the layout a quarter anticlockwise",
        Action::Edit(keys::Edit::Copy) => "copy in any app",
        Action::Edit(keys::Edit::Paste) => "paste in any app",
        Action::Edit(keys::Edit::Cut) => "cut in any app",
        _ => action.describe(),
    };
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
        if let Some(why) = taken_elsewhere(t, keys, locked, granted, name) {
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
    // Shift already turns some sets round, so it can't be held for all of them.
    if moved
        .iter()
        .enumerate()
        .any(|(at, one)| moved[..at].contains(one))
    {
        return refused("Shift already goes the other way here, so hold keys without it.");
    }
    let label = sheet::keycaps(&without_aliases(&moved)).join("  ");
    let warn = match now_held == held {
        true => String::new(),
        false => {
            let kept = moved
                .iter()
                .find(|(mods, key)| keys::is_reserved_in(style, *mods, *key));
            match kept {
                Some((mods, key)) => warning(style, *mods, *key, &label),
                None => warning(style, now_held, Keysym::NoSymbol, &label),
            }
        }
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
    fn the_super_tap_can_be_turned_off_and_back_on() {
        let w = KeyStyle::Windows;
        assert_eq!(judge(&Keys::default(), (SUPER_TAP, TAP, "")), "ok\t\t\t\n");
        assert!(judge(&Keys::default(), (SUPER_TAP, TAP, "LOGO+t")).starts_with("refused\t"));
        let mut keys = Keys::default();
        keys.change_key(w, SUPER_TAP, TAP, "");
        assert!(!keys::taps_super_in(&keys, w));
        assert!(rows(&keys, w).contains("key\tsuper-tap\ttap\t\t\ta tap of Super\tchanged\n"));
        // Super+S still opens the explorer, and nothing else moves.
        let found = changed_keys::in_style(&keys, w);
        assert_eq!(
            keys::action_for(
                &found.bindings,
                Mods {
                    logo: true,
                    ..Mods::default()
                },
                Keysym::s
            ),
            Some(Action::Explorer)
        );
        assert!(found.moved.is_empty());
        // Back on: the change is put back, not left as a second one.
        assert_eq!(judge(&keys, (SUPER_TAP, TAP, TAP)), "ok\ttap\tSuper\t\n");
        keys.put_back(w, SUPER_TAP, TAP);
        assert!(keys::taps_super_in(&keys, w));
        // The Mac and Omarchy styles never tap it.
        let mac = check(
            &Keys::default(),
            KeyStyle::Mac,
            (SUPER_TAP, TAP, ""),
            &Granted::new(),
            &no_name,
        );
        assert!(mac.starts_with("refused\t"), "{mac}");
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
        assert!(rows.contains("key\tsuper-tap\ttap\ttap\tSuper\ta tap of Super\t-\n"));
        assert!(rows.contains("fixed\t3 fingers ← →\n"));
        assert!(rows.contains("bind\tALT\tF4\tclose\n"));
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
        assert!(rows.contains("bind\tLOGO\tc\tclose\n"));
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

    fn together(keys: &Keys, id: &str, was: &str) -> Vec<String> {
        put_back_together(keys, KeyStyle::Windows, id, was)
            .into_iter()
            .map(|(action, _)| action)
            .collect()
    }

    #[test]
    fn putting_back_a_swapped_key_puts_back_the_other_too() {
        let w = KeyStyle::Windows;
        let mut keys = Keys::default();
        keys.change_key(w, "close", "ALT+F4", "LOGO+i");
        keys.change_key(w, "settings", "LOGO+i", "ALT+F4");
        keys.change_key(w, "fill", "LOGO+f", "CTRL+ALT+f");
        assert_eq!(together(&keys, "close", "ALT+F4"), ["settings"]);
        assert_eq!(together(&keys, "settings", "LOGO+i"), ["close"]);
        // A key that took another's, put back, leaves the other where it is: it has a key of its
        // own to put back.
        let mut keys = Keys::default();
        keys.change_key(w, "close", "ALT+F4", "LOGO+i");
        keys.change_key(w, "settings", "LOGO+i", "");
        assert!(together(&keys, "close", "ALT+F4").is_empty());
        // The one left without a key takes its keys back from the taker.
        assert_eq!(together(&keys, "settings", "LOGO+i"), ["close"]);
    }

    #[test]
    fn putting_back_a_key_leaves_changes_that_never_clashed_with_it() {
        let w = KeyStyle::Windows;
        // Search moved onto the Alt+F4 that Close had left.
        let mut keys = Keys::default();
        keys.change_key(w, "close", "ALT+F4", "CTRL+w");
        keys.change_key(w, "explorer", "LOGO+s", "ALT+F4");
        assert!(together(&keys, "explorer", "LOGO+s").is_empty());
        // Two sets on the same held keys, with different keys under them.
        let mut keys = Keys::default();
        keys.change_key(w, "move-window", "LOGO+ALT", "LOGO+ALT+SHIFT");
        keys.change_key(w, "workspace", "LOGO", "LOGO+ALT");
        assert!(together(&keys, "workspace", "LOGO").is_empty());
        // Two sets on the same keys do go back together.
        let mut keys = Keys::default();
        keys.change_key(w, "move-window", "LOGO+ALT", "LOGO+CTRL+ALT");
        keys.change_key(w, "focus", "LOGO", "LOGO+ALT");
        assert_eq!(together(&keys, "move-window", "LOGO+ALT"), ["focus"]);
    }

    #[test]
    fn a_key_cant_move_onto_its_own_other_key_or_turn_a_set_onto_itself() {
        let said = judge(&Keys::default(), ("switch-window", "ALT", "LOGO+SHIFT"));
        assert!(said.starts_with("refused\t"), "{said}");
        let rows = rows(&Keys::default(), KeyStyle::Windows);
        let two: Vec<&str> = rows
            .lines()
            .filter(|line| line.starts_with("key\tscreenshot\t"))
            .collect();
        if let [first, second, ..] = two[..] {
            let spec = |line: &str| line.split('\t').nth(2).unwrap_or_default().to_string();
            let said = judge(
                &Keys::default(),
                ("screenshot", &spec(first), &spec(second)),
            );
            assert!(said.contains("already one of its keys"), "{said}");
        }
    }

    #[test]
    fn a_key_with_no_held_keys_can_always_go_back_to_them() {
        let mut keys = Keys::default();
        keys.change_key(KeyStyle::Windows, "screenshot", "Print", "");
        let said = judge(&keys, ("screenshot", "Print", "Print"));
        assert!(said.starts_with("ok\t"), "{said}");
    }

    #[test]
    fn a_key_cant_go_back_onto_its_own_other_key() {
        let w = KeyStyle::Windows;
        let mut keys = Keys::default();
        keys.change_key(w, "screenshot", "LOGO+Print", "LOGO+SHIFT+Print");
        keys.change_key(w, "screenshot", "Print", "LOGO+Print");
        let said = judge(&keys, ("screenshot", "LOGO+Print", "LOGO+Print"));
        assert!(said.contains("already one of its keys"), "{said}");
        // Putting it back takes the other key off its place.
        assert_eq!(together(&keys, "screenshot", "LOGO+Print"), ["screenshot"]);
    }

    #[test]
    fn a_clash_in_a_row_of_two_actions_says_which_one() {
        let said = judge(
            &Keys::default(),
            ("turn-clockwise", "LOGO+r", "LOGO+SHIFT+r"),
        );
        assert!(
            said.contains("\tTurn the layout a quarter anticlockwise\t"),
            "{said}"
        );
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
    fn a_change_that_takes_a_console_emergency_or_typing_key_is_refused() {
        for keys in ["CTRL+ALT+F2", "ALT+Print", "LOGO+Caps_Lock", "w", "SHIFT+w"] {
            let said = judge(&Keys::default(), ("close", "ALT+F4", keys));
            assert!(said.starts_with("refused\t"), "{keys}: {said}");
        }
        let said = judge(&Keys::default(), ("close", "ALT+F4", "CTRL+ALT+F2"));
        assert!(said.contains("switches to a text console"), "{said}");
        // Nor the two ways out.
        for keys in ["CTRL+ALT+Delete", "LOGO+Escape"] {
            let said = judge(&Keys::default(), ("close", "ALT+F4", keys));
            assert!(said.contains("always gets you out"), "{said}");
        }
        let said = judge(&Keys::default(), ("way-out", "CTRL+ALT+Delete", "LOGO+End"));
        assert!(said.starts_with("refused\t"), "{said}");
    }

    #[test]
    fn keys_kept_for_typing_aids_and_games_are_yours_with_a_warning() {
        for (keys, label) in [
            ("LOGO+space", "Super+Space"),
            ("CTRL+space", "Ctrl+Space"),
            ("CTRL+SHIFT+w", "Ctrl+Shift+W"),
        ] {
            let said = judge(&Keys::default(), ("float", "LOGO+SHIFT+v", keys));
            assert!(
                said.starts_with(&format!(
                    "ok\t{keys}\t{label}\tTyping aids, screen readers, games and apps may use"
                )),
                "{said}"
            );
        }
    }

    #[test]
    fn the_workspace_keys_go_to_the_f_keys_unless_something_has_them() {
        let to_f = (WORKSPACE_KEYS, NUMBER_KEYS, FUNCTION_KEYS);
        assert_eq!(judge(&Keys::default(), to_f), "ok\tfunction-keys\t\t\n");
        let w = KeyStyle::Windows;
        // Alt+F4 closes the window.
        let mut keys = Keys::default();
        keys.change_key(w, "workspace", "LOGO", "ALT");
        let said = judge(&keys, to_f);
        assert!(said.contains("Alt+F4 already belongs to"), "{said}");
        // Ctrl+Alt+F-keys switch consoles.
        let mut keys = Keys::default();
        keys.change_key(w, "send-to-workspace", "LOGO+SHIFT", "CTRL+ALT");
        let said = judge(&keys, to_f);
        assert!(said.contains("switches to a text console"), "{said}");
        // Keys apps use are allowed, with the same warning as any other change.
        let mut keys = Keys::default();
        keys.change_key(w, "send-to-workspace", "LOGO+SHIFT", "ALT+SHIFT");
        let said = judge(&keys, to_f);
        assert!(said.starts_with("ok\t"), "{said}");
        assert!(said.contains("won't reach them"), "{said}");
        // Back to the number keys is always fine.
        let mut keys = Keys::default();
        keys.change_key(w, WORKSPACE_KEYS, NUMBER_KEYS, FUNCTION_KEYS);
        let said = judge(&keys, (WORKSPACE_KEYS, NUMBER_KEYS, NUMBER_KEYS));
        assert!(said.starts_with("ok\t"), "{said}");
    }

    #[test]
    fn workspaces_on_the_f_keys_show_as_a_changed_run_and_go_back_together() {
        let mut keys = Keys::default();
        keys.change_key(
            KeyStyle::Windows,
            WORKSPACE_KEYS,
            NUMBER_KEYS,
            FUNCTION_KEYS,
        );
        let rows = rows(&keys, KeyStyle::Windows);
        assert!(
            rows.contains("key\tworkspace\tLOGO\tLOGO\tSuper+F1–F9\tSuper+1–9\tset,changed\n"),
            "{rows}"
        );
        assert_eq!(
            put_back_together(&keys, KeyStyle::Windows, "send-to-workspace", "LOGO+SHIFT"),
            [(WORKSPACE_KEYS.to_string(), NUMBER_KEYS.to_string())]
        );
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
