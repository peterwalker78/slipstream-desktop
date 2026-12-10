//! Slipstream's own keys as the compositor beside this app lists them (`slipstream --key-rows`),
//! and its verdict on moving one (`slipstream --check-change`). The compositor knows its keys, so
//! this app needs no keyboard tables of its own.

use slipstream_config::KeyStyle;

/// The list: its groups, and every key in force, to find by pressing it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Rows {
    pub groups: Vec<Group>,
    pub binds: Vec<Bind>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Group {
    pub title: String,
    pub rows: Vec<Row>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Row {
    /// What it does, as the shortcut sheet says it.
    pub does: String,
    pub keys: Vec<Key>,
    /// Keys of the row that never change, as keycaps.
    pub fixed: Vec<String>,
}

/// One of a row's keys, or a set of keys that changes together.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Key {
    /// What it does, or the set's name, as the settings file has it.
    pub id: String,
    /// The keys as the style has them and as they are now, as the specification writes them;
    /// `now` is empty when it's turned off.
    pub was: String,
    pub now: String,
    /// Keycaps now (empty when off) and as the style has them.
    pub label: String,
    pub was_label: String,
    pub set: bool,
    pub locked: bool,
    pub changed: bool,
}

impl Key {
    pub fn off(&self) -> bool {
        self.now.is_empty()
    }
}

/// A key in force: the keys held with it and its name, as the specification writes them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Bind {
    pub held: String,
    pub key: String,
    /// The id of its row's key.
    pub id: String,
}

/// What the compositor says to moving a key.
#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    Ok {
        now: String,
        label: String,
        warning: String,
    },
    /// Another key is there already: what it does, its id and its keys as the style has them.
    Clash {
        now: String,
        label: String,
        other_does: String,
        other_id: String,
        other_was: String,
    },
    Refused(String),
}

/// The list for `style`, read from the compositor, or `None` without one to ask.
pub fn read(style: KeyStyle) -> Option<Rows> {
    let compositor = crate::previews::compositor()?;
    let output = std::process::Command::new(compositor)
        .args(["--key-rows", style.id()])
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    let rows = parse(&String::from_utf8_lossy(&output.stdout));
    (!rows.groups.is_empty()).then_some(rows)
}

/// The compositor's verdict on moving `id` from `was` to `now` in `style`.
pub fn check(style: KeyStyle, id: &str, was: &str, now: &str) -> Option<Verdict> {
    let compositor = crate::previews::compositor()?;
    let output = std::process::Command::new(compositor)
        .args(["--check-change", style.id(), id, was, now])
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    verdict(&String::from_utf8_lossy(&output.stdout))
}

/// The other changes that go back with one, as `(action, was)`: any that would otherwise be left
/// on the keys it goes back to.
pub fn put_back_together(style: KeyStyle, id: &str, was: &str) -> Vec<(String, String)> {
    let Some(compositor) = crate::previews::compositor() else {
        return Vec::new();
    };
    let Some(output) = std::process::Command::new(compositor)
        .args(["--put-back", style.id(), id, was])
        .output()
        .ok()
        .filter(|output| output.status.success())
    else {
        return Vec::new();
    };
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| match line.split('\t').collect::<Vec<_>>()[..] {
            ["also", action, was] => Some((action.to_string(), was.to_string())),
            _ => None,
        })
        .collect()
}

fn parse(text: &str) -> Rows {
    // The desktop's own sheet draws Return as ⏎; the interface font has no such glyph, and a
    // search for "enter" should find it.
    let text = text.replace('⏎', "Enter");
    let mut rows = Rows::default();
    for line in text.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        let field = |at: usize| fields.get(at).copied().unwrap_or_default().to_string();
        match fields[0] {
            "group" => rows.groups.push(Group {
                title: field(1),
                rows: Vec::new(),
            }),
            "row" => {
                if let Some(group) = rows.groups.last_mut() {
                    group.rows.push(Row {
                        does: field(1),
                        ..Row::default()
                    });
                }
            }
            "key" => {
                let flags = field(6);
                let flag = |name: &str| flags.split(',').any(|flag| flag == name);
                let key = Key {
                    id: field(1),
                    was: field(2),
                    now: field(3),
                    label: field(4),
                    was_label: field(5),
                    set: flag("set"),
                    locked: flag("locked"),
                    changed: flag("changed"),
                };
                if let Some(row) = rows.groups.last_mut().and_then(|g| g.rows.last_mut()) {
                    row.keys.push(key);
                }
            }
            "fixed" => {
                if let Some(row) = rows.groups.last_mut().and_then(|g| g.rows.last_mut()) {
                    row.fixed.push(field(1));
                }
            }
            "bind" => rows.binds.push(Bind {
                held: field(1),
                key: field(2),
                id: field(3),
            }),
            _ => {}
        }
    }
    rows
}

fn verdict(text: &str) -> Option<Verdict> {
    let line = text.lines().next()?;
    let fields: Vec<&str> = line.split('\t').collect();
    let field = |at: usize| fields.get(at).copied().unwrap_or_default().to_string();
    let said = match fields[0] {
        "ok" => Verdict::Ok {
            now: field(1),
            label: field(2),
            warning: field(3),
        },
        "clash" => Verdict::Clash {
            now: field(1),
            label: field(2),
            other_does: field(3),
            other_id: field(4),
            other_was: field(5),
        },
        "refused" => Verdict::Refused(field(1)),
        _ => return None,
    };
    Some(said)
}

/// Held keys as the specification writes them (`LOGO+CTRL`) as a person reads them
/// (`Super+Ctrl`).
pub fn held_label(spec: &str) -> String {
    let names: Vec<&str> = spec
        .split('+')
        .filter_map(|part| match part {
            "LOGO" => Some("Super"),
            "CTRL" => Some("Ctrl"),
            "ALT" => Some("Alt"),
            "SHIFT" => Some("Shift"),
            _ => None,
        })
        .collect();
    names.join("+")
}

/// `spec`, as the specification writes it, as a keycap: `LOGO+SHIFT+s` as `Super+Shift+S`.
pub fn cap(spec: &str) -> String {
    let (held, name) = spec.rsplit_once('+').unwrap_or(("", spec));
    let held = held_label(held);
    match held.is_empty() {
        true => key_name(name),
        false => format!("{held}+{}", key_name(name)),
    }
}

/// A key's name as people write it, as the desktop's keycaps do: `Esc`, `PgUp`, `←`, `A`.
fn key_name(name: &str) -> String {
    let named = match name {
        "Escape" => "Esc",
        "Return" | "KP_Enter" => "Enter",
        "space" => "Space",
        "Left" => "←",
        "Right" => "→",
        "Up" => "↑",
        "Down" => "↓",
        "Prior" | "Page_Up" => "PgUp",
        "Next" | "Page_Down" => "PgDn",
        "Delete" => "Del",
        "BackSpace" => "Backspace",
        _ => {
            let typed = gtk4::gdk::Key::from_name(name)
                .and_then(|key| key.to_unicode())
                .filter(|typed| !typed.is_control() && !typed.is_whitespace());
            return typed.map_or(name.to_string(), |typed| typed.to_uppercase().collect());
        }
    };
    named.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LISTED: &str = "group\tApps and windows\n\
        row\tsearch apps and files\n\
        fixed\tSuper\n\
        key\texplorer\tLOGO+s\tLOGO+s\tSuper+S\tSuper+S\t-\n\
        row\tclose window\n\
        key\tclose\tALT+F4\tCTRL+w\tCtrl+W\tAlt+F4\tchanged\n\
        row\tmove focus\n\
        key\tfocus\tLOGO\tLOGO\tSuper+← → ↑ ↓\tSuper+← → ↑ ↓\tset\n\
        group\tPanels and system\n\
        row\tlock, log out, restart, shut down\n\
        key\tway-out\tCTRL+ALT+Delete\tCTRL+ALT+Delete\tCtrl+Alt+Del\tCtrl+Alt+Del\tlocked\n\
        key\tway-out\tLOGO+x\t\t\tSuper+X\tchanged\n\
        bind\tCTRL\tw\tclose\n";

    #[test]
    fn the_compositors_list_is_read() {
        let rows = parse(LISTED);
        assert_eq!(rows.groups.len(), 2);
        let apps = &rows.groups[0].rows;
        assert_eq!(apps[0].fixed, ["Super"]);
        assert!(apps[1].keys[0].changed);
        assert_eq!(apps[1].keys[0].was_label, "Alt+F4");
        assert!(apps[2].keys[0].set);
        let way_out = &rows.groups[1].rows[0].keys;
        assert!(way_out[0].locked && !way_out[0].changed);
        assert!(way_out[1].off());
        assert_eq!(rows.binds[0].id, "close");
    }

    #[test]
    fn the_compositors_verdicts_are_read() {
        assert_eq!(
            verdict("ok\tCTRL+w\tCtrl+W\tApps use Ctrl+W too.\n"),
            Some(Verdict::Ok {
                now: "CTRL+w".into(),
                label: "Ctrl+W".into(),
                warning: "Apps use Ctrl+W too.".into(),
            })
        );
        assert!(matches!(
            verdict("clash\tLOGO+f\tSuper+F\tFill the space, and back\tfill\tLOGO+f\n"),
            Some(Verdict::Clash { other_id, .. }) if other_id == "fill"
        ));
        assert_eq!(
            verdict("refused\tNo.\n"),
            Some(Verdict::Refused("No.".into()))
        );
        assert_eq!(verdict(""), None);
    }

    #[test]
    fn keys_read_as_their_keycaps() {
        assert_eq!(cap("LOGO+SHIFT+s"), "Super+Shift+S");
        assert_eq!(cap("CTRL+ALT+Delete"), "Ctrl+Alt+Del");
        assert_eq!(cap("LOGO+Return"), "Super+Enter");
        assert_eq!(cap("ALT+F4"), "Alt+F4");
        assert_eq!(cap("LOGO+bracketleft"), "Super+[");
    }

    #[test]
    fn held_keys_read_as_their_names() {
        for (spec, label) in [("LOGO", "Super"), ("LOGO+CTRL+ALT", "Super+Ctrl+Alt")] {
            assert_eq!(held_label(spec), label);
        }
    }
}
