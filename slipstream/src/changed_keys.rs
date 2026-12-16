//! Slipstream's own keys as the person has them: the style's keys, with the keys they moved or
//! turned off (the settings file's `[[keys.change]]`).
//!
//! Every place that answers or shows a key reads the result, so a changed key works and is named
//! everywhere at once. Two keys never change: the way out on Ctrl+Alt+Del and the key that takes
//! the keyboard back from an app, which are how a person gets out when everything else has gone
//! wrong. Nothing can be moved onto them either.

use smithay::input::keyboard::Keysym;

use slipstream_config::{KeyChange, KeyStyle, Keys, SUPER_TAP, WORKSPACE_KEYS};

use crate::keys::{self, Action, Binding, Mods};
use crate::shortcuts::trigger::{self, Trigger};

/// The keys in force: the bindings to answer, and which of them a change put there.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct InForce {
    pub bindings: Vec<Binding>,
    /// The keys a change moved, for the marker wherever keys are listed.
    pub moved: Vec<(Mods, Keysym)>,
}

/// The keys of the style in force in `keys`, with its changes.
pub fn in_force(keys: &Keys) -> InForce {
    in_style(keys, keys.style)
}

/// The keys of `style` before any key is moved: as the style has them, with the workspace keys on
/// F1–F9 where the person put them there.
pub fn base(keys: &Keys, style: KeyStyle) -> Vec<Binding> {
    let mut bindings = keys::defaults(style);
    if keys.workspaces_on_function_keys(style) {
        for b in &mut bindings {
            if let Action::Workspace(n) | Action::MoveToWorkspace(n) = b.action
                && keys::DIGITS.contains(&b.key)
            {
                b.key = keys::F_KEYS[usize::from(n) - 1];
            }
        }
    }
    bindings
}

/// The keys of `style`, with the changes `keys` holds for it. Reserved keys are dropped last: a
/// key the person moved there keeps one kept only by custom (Super+Space for an input method),
/// since they chose it, but nothing keeps one no shortcut may take.
pub fn in_style(keys: &Keys, style: KeyStyle) -> InForce {
    let changes: Vec<&KeyChange> = keys.changes_in(style).collect();
    let mut found = apply(base(keys, style), style, &changes);
    let moved = found.moved.clone();
    found.bindings.retain(|b| {
        let kept = match moved.contains(&(b.mods, b.key)) {
            true => keys::never_shortcut(b.mods, b.key, "").is_none(),
            false => !keys::is_reserved_in(style, b.mods, b.key),
        };
        if !kept {
            tracing::warn!(?b, "ignoring binding: kept for something else");
        }
        kept
    });
    found
        .moved
        .retain(|(mods, key)| keys::never_shortcut(*mods, *key, "").is_none());
    found
}

/// Whether `binding` is one of the two keys that never change.
pub fn is_locked(binding: &Binding) -> bool {
    let way_out = binding.action == Action::WayOut
        && binding.key == Keysym::Delete
        && binding.mods
            == (Mods {
                ctrl: true,
                alt: true,
                ..Mods::default()
            });
    way_out || binding.action == Action::TakeBack
}

/// The key a layout may report in place of `key` with Shift held, bound beside it.
pub fn alias(key: Keysym) -> Option<Keysym> {
    let alias = match key {
        Keysym::Tab => Keysym::ISO_Left_Tab,
        Keysym::bracketleft => Keysym::braceleft,
        Keysym::bracketright => Keysym::braceright,
        Keysym::minus => Keysym::underscore,
        Keysym::equal => Keysym::plus,
        _ => return None,
    };
    Some(alias)
}

/// Whether `bound` is `key`, or the key a layout reports in its place.
fn same_key(bound: Keysym, key: Keysym) -> bool {
    bound == key || alias(key) == Some(bound) || alias(bound) == Some(key)
}

/// `bindings` with `changes` made, in order. A moved key takes its old one's place in the list,
/// so the shortcut sheet keeps its rows where they were. Where a hand-written file leaves two
/// actions on the same keys, the moved one is answered.
fn apply(mut bindings: Vec<Binding>, style: KeyStyle, changes: &[&KeyChange]) -> InForce {
    let locked: Vec<(Mods, Keysym)> = bindings
        .iter()
        .filter(|b| is_locked(b))
        .map(|b| (b.mods, b.key))
        .collect();
    let mut moved: Vec<Binding> = Vec::new();
    for change in changes {
        // The workspace keys' row is in `base` already, and the Super tap isn't a binding.
        if change.action == WORKSPACE_KEYS || change.action == SUPER_TAP {
            continue;
        }
        let found = match trigger::parse_held(&change.was) {
            Some(held) => change_set(&mut bindings, change, held, &locked),
            None => change_key(&mut bindings, change, &locked),
        };
        match found {
            Some((at, now)) => {
                moved.extend(&now);
                let at = at.min(bindings.len());
                bindings.splice(at..at, now);
            }
            None => tracing::warn!(
                ?style,
                action = change.action,
                was = change.was,
                "ignoring a changed key: the style has no such key, or it never changes"
            ),
        }
    }
    let marked: Vec<(Mods, Keysym)> = moved.iter().map(|b| (b.mods, b.key)).collect();
    bindings.retain(|b| !marked.contains(&(b.mods, b.key)) || moved.contains(b));
    InForce {
        bindings,
        moved: marked,
    }
}

/// A default key that has since moved, read as the key now in its place, so a change made
/// before the move still finds its key. The key list was Super+/ in the Windows and Mac styles;
/// `/` takes Shift on many layouts, and Super+Shift with a digit is already a workspace key.
fn retired(action: &str, was: Trigger) -> Trigger {
    let logo = Mods {
        logo: true,
        ..Mods::default()
    };
    if action == "every-key" && was.mods == logo && was.key == Keysym::slash {
        return Trigger {
            key: Keysym::k,
            ..was
        };
    }
    was
}

/// One key moved or turned off: takes it out of `bindings` and gives where it was and what goes
/// in its place. `None` when the style has no such key, or it never changes.
fn change_key(
    bindings: &mut Vec<Binding>,
    change: &KeyChange,
    locked: &[(Mods, Keysym)],
) -> Option<(usize, Vec<Binding>)> {
    let was = retired(&change.action, Trigger::parse(&change.was)?);
    let hit = |b: &Binding| {
        b.action.set().is_none()
            && b.action.id() == change.action
            && b.mods == was.mods
            && same_key(b.key, was.key)
    };
    let found = bindings.iter().find(|b| hit(b)).copied()?;
    if is_locked(&found) {
        return None;
    }
    let at = bindings.iter().position(hit).unwrap_or(bindings.len());
    bindings.retain(|b| !hit(b));
    if change.keys.is_empty() {
        return Some((at, Vec::new()));
    }
    let Some(now) = Trigger::parse(&change.keys) else {
        tracing::warn!(
            keys = change.keys,
            "a changed key that can't be read is off"
        );
        return Some((at, Vec::new()));
    };
    if locked.contains(&(now.mods, now.key)) {
        return Some((at, Vec::new()));
    }
    let mut now_bound = vec![Binding {
        mods: now.mods,
        key: now.key,
        action: found.action,
    }];
    if let Some(alias) = alias(now.key) {
        now_bound.push(Binding {
            key: alias,
            ..now_bound[0]
        });
    }
    Some((at, now_bound))
}

/// A set's held keys changed or turned off. Its keys with Shift added (Alt+Shift+Tab beside
/// Alt+Tab) keep the Shift.
fn change_set(
    bindings: &mut Vec<Binding>,
    change: &KeyChange,
    held: Mods,
    locked: &[(Mods, Keysym)],
) -> Option<(usize, Vec<Binding>)> {
    let shifted = Mods {
        shift: true,
        ..held
    };
    let hit = |b: &Binding| {
        b.action.set() == Some(change.action.as_str()) && (b.mods == held || b.mods == shifted)
    };
    let found: Vec<Binding> = bindings.iter().filter(|b| hit(b)).copied().collect();
    if found.is_empty() {
        return None;
    }
    let at = bindings.iter().position(hit).unwrap_or(bindings.len());
    bindings.retain(|b| !hit(b));
    if change.keys.is_empty() {
        return Some((at, Vec::new()));
    }
    let Some(now) = trigger::parse_held(&change.keys) else {
        tracing::warn!(
            keys = change.keys,
            "a changed set that can't be read is off"
        );
        return Some((at, Vec::new()));
    };
    let now_bound = found
        .into_iter()
        .map(|b| Binding {
            mods: if b.mods == held {
                now
            } else {
                Mods { shift: true, ..now }
            },
            ..b
        })
        .filter(|b| !locked.contains(&(b.mods, b.key)))
        .collect();
    Some((at, now_bound))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::Direction;

    fn keys_with(changes: &[(&str, &str, &str)]) -> Keys {
        let mut keys = Keys::default();
        for (action, was, now) in changes {
            keys.change_key(KeyStyle::Windows, action, was, now);
        }
        keys
    }

    fn does(found: &InForce, spec: &str) -> Option<Action> {
        let t = Trigger::parse(spec).unwrap();
        keys::action_for(&found.bindings, t.mods, t.key)
    }

    #[test]
    fn a_key_list_change_made_on_super_slash_still_applies() {
        let found = in_force(&keys_with(&[("every-key", "LOGO+slash", "LOGO+j")]));
        assert_eq!(does(&found, "LOGO+j"), Some(Action::ShortcutSheet));
        assert_eq!(does(&found, "LOGO+k"), None);
        assert_eq!(does(&found, "LOGO+slash"), None);
    }

    #[test]
    fn a_moved_key_works_on_its_new_keys_and_not_its_old_ones() {
        let found = in_force(&keys_with(&[("close", "ALT+F4", "LOGO+c")]));
        assert_eq!(does(&found, "LOGO+c"), Some(Action::Close));
        assert_eq!(does(&found, "ALT+F4"), None);
        let super_c = Trigger::parse("LOGO+c").unwrap();
        assert!(found.moved.contains(&(super_c.mods, super_c.key)));
    }

    #[test]
    fn a_moved_key_keeps_its_place_in_the_list() {
        let found = in_force(&keys_with(&[("close", "ALT+F4", "LOGO+c")]));
        let defaults = keys::checked(keys::defaults(KeyStyle::Windows), KeyStyle::Windows);
        let place = |list: &[Binding]| list.iter().position(|b| b.action == Action::Close);
        assert_eq!(place(&found.bindings), place(&defaults));
    }

    #[test]
    fn a_turned_off_key_reaches_the_app_instead() {
        let found = in_force(&keys_with(&[("close", "ALT+F4", "")]));
        assert_eq!(does(&found, "ALT+F4"), None);
        assert!(found.bindings.iter().all(|b| b.action != Action::Close));
    }

    #[test]
    fn the_way_out_and_take_back_keys_cannot_be_changed() {
        let mut keys = Keys::default();
        for style in KeyStyle::ALL {
            for binding in keys::defaults(style).iter().filter(|b| is_locked(b)) {
                let was = Trigger::from_press(binding.mods, binding.key).spec();
                keys.change_key(style, &binding.action.id(), &was, "");
            }
        }
        for style in KeyStyle::ALL {
            let found = in_style(&keys, style);
            let take_back = keys::binding_for(&found.bindings, Action::TakeBack);
            assert!(take_back.is_some(), "{style:?}");
            assert_eq!(
                does(&in_style(&keys, style), "CTRL+ALT+Delete"),
                Some(Action::WayOut)
            );
        }
        // Nothing can be moved onto them either.
        let found = in_force(&keys_with(&[
            ("close", "ALT+F4", "CTRL+ALT+Delete"),
            ("lock", "LOGO+l", "LOGO+Escape"),
        ]));
        assert_eq!(does(&found, "CTRL+ALT+Delete"), Some(Action::WayOut));
        assert_eq!(does(&found, "LOGO+Escape"), Some(Action::TakeBack));
        // The way out's other key changes like any other.
        let found = in_force(&keys_with(&[("way-out", "LOGO+x", "LOGO+End")]));
        assert_eq!(does(&found, "LOGO+End"), Some(Action::WayOut));
        assert_eq!(does(&found, "LOGO+x"), None);
    }

    #[test]
    fn a_key_kept_for_typing_aids_and_games_is_yours_if_you_choose_it() {
        let found = in_force(&keys_with(&[("float", "LOGO+SHIFT+v", "LOGO+space")]));
        assert_eq!(does(&found, "LOGO+space"), Some(Action::ToggleFloating));
        let super_only = Mods {
            logo: true,
            ..Mods::default()
        };
        assert_eq!(found.moved, [(super_only, Keysym::space)]);
    }

    #[test]
    fn the_workspace_keys_can_move_to_the_f_keys() {
        let found = in_force(&keys_with(&[(WORKSPACE_KEYS, "numbers", "function-keys")]));
        assert_eq!(does(&found, "LOGO+F3"), Some(Action::Workspace(3)));
        assert_eq!(
            does(&found, "LOGO+SHIFT+F9"),
            Some(Action::MoveToWorkspace(9))
        );
        assert_eq!(does(&found, "LOGO+3"), None);
        // The keys held with them change as before.
        let found = in_force(&keys_with(&[
            (WORKSPACE_KEYS, "numbers", "function-keys"),
            ("workspace", "LOGO", "LOGO+CTRL"),
        ]));
        assert_eq!(does(&found, "LOGO+CTRL+F2"), Some(Action::Workspace(2)));
        assert_eq!(does(&found, "LOGO+F2"), None);
        assert_eq!(
            does(&found, "LOGO+SHIFT+F2"),
            Some(Action::MoveToWorkspace(2))
        );
    }

    #[test]
    fn a_change_never_takes_the_console_or_emergency_keys() {
        for keys in ["CTRL+ALT+F2", "ALT+Print"] {
            let found = in_force(&keys_with(&[("close", "ALT+F4", keys)]));
            assert_eq!(does(&found, keys), None, "{keys}");
            assert!(found.moved.is_empty(), "{keys}");
        }
    }

    #[test]
    fn a_set_changes_the_keys_held_with_it_together() {
        let found = in_force(&keys_with(&[("focus", "LOGO", "ALT+LOGO+CTRL")]));
        for (key, direction) in [
            (Keysym::Left, Direction::Left),
            (Keysym::Right, Direction::Right),
            (Keysym::Up, Direction::Up),
            (Keysym::Down, Direction::Down),
        ] {
            let held = trigger::parse_held("LOGO+CTRL+ALT").unwrap();
            assert_eq!(
                keys::action_for(&found.bindings, held, key),
                Some(Action::Focus(direction))
            );
            assert_eq!(
                keys::action_for(&found.bindings, trigger::parse_held("LOGO").unwrap(), key),
                None
            );
        }
        // Switching windows keeps Shift for going back.
        let found = in_force(&keys_with(&[("switch-window", "ALT", "LOGO")]));
        assert_eq!(
            does(&found, "LOGO+Tab"),
            Some(Action::CycleWindows { forward: true })
        );
        assert_eq!(
            does(&found, "LOGO+SHIFT+Tab"),
            Some(Action::CycleWindows { forward: false })
        );
        assert_eq!(does(&found, "ALT+Tab"), None);
    }

    #[test]
    fn changes_come_back_when_you_switch_style_back() {
        let mut keys = keys_with(&[("close", "ALT+F4", "LOGO+c")]);
        keys.style = KeyStyle::Mac;
        let mac = in_force(&keys);
        assert_eq!(
            mac.bindings,
            keys::checked(keys::defaults(KeyStyle::Mac), KeyStyle::Mac)
        );
        keys.style = KeyStyle::Windows;
        assert_eq!(does(&in_force(&keys), "LOGO+c"), Some(Action::Close));
    }

    #[test]
    fn a_change_the_style_no_longer_has_does_nothing() {
        let keys = keys_with(&[("close", "LOGO+F9", "LOGO+c"), ("no-such", "ALT+F4", "")]);
        let found = in_force(&keys);
        assert_eq!(
            found.bindings,
            keys::checked(keys::defaults(KeyStyle::Windows), KeyStyle::Windows)
        );
    }

    #[test]
    fn every_action_has_its_own_name() {
        for style in KeyStyle::ALL {
            let bindings = keys::defaults(style);
            for a in &bindings {
                for b in &bindings {
                    if a.action != b.action {
                        assert_ne!(
                            a.action.id(),
                            b.action.id(),
                            "{:?} {:?}",
                            a.action,
                            b.action
                        );
                    }
                }
            }
        }
    }
}
