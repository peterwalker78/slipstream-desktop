//! Shortcuts of the person's own, each opening an app or running a command (the settings file's
//! `[[keys.app]]`) or doing one of a plugin's actions (`[[keys.plugin]]`).
//!
//! One works only while its keys mean nothing else: not a key of the style in force, not one kept
//! for input methods, screen readers and games, not a key that types, and not an app's own
//! shortcut. One that clashes after the style changes is kept, does nothing, and works again if
//! the style changes back; the Settings app says why it does nothing meanwhile.

use slipstream_config::{AppKey, KeyStyle, PluginKey, shortcuts::Granted};

use crate::keys::Binding;

use super::trigger::{Refusal, Trigger};

/// What one does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Does {
    /// Opens the app with this desktop file ID.
    Open(String),
    /// Runs this command line, as a terminal's shell would.
    Run(String),
    /// Does a plugin's action, as a press of a button with its id: the plugin's id and name, and
    /// the action's id.
    Plugin {
        plugin: String,
        from: String,
        action: String,
    },
}

/// One that works.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnKey {
    pub trigger: Trigger,
    pub does: Does,
    /// The app's name, the command, or the action's label, for the key list.
    pub name: String,
}

impl OwnKey {
    /// What it does, for the key list.
    pub fn says(&self) -> String {
        match &self.does {
            Does::Open(_) => format!("open {}", self.name),
            Does::Run(command) => format!("run {command}"),
            Does::Plugin { from, .. } => format!("{from}: {}", self.name),
        }
    }

    /// Why an app can't have its keys too.
    pub fn refusal(&self) -> Refusal {
        match &self.does {
            Does::Open(_) => Refusal::Opens(self.name.clone()),
            Does::Run(command) => Refusal::Runs(command.clone()),
            Does::Plugin { from, .. } => Refusal::Taken(from.clone()),
        }
    }
}

/// Why `trigger` can't open an app in `style`, whose keys in force are `bindings`, if it can't.
pub fn refusal(
    style: KeyStyle,
    bindings: &[Binding],
    trigger: Trigger,
    granted: &Granted,
) -> Option<Refusal> {
    if let Err(refusal) = trigger.check_with(style, bindings) {
        return Some(refusal);
    }
    granted
        .held_by_another(&trigger.spec(), "")
        .map(|app| Refusal::Taken(app.to_string()))
}

/// The ones that work in `style`, in the file's order. Of two on the same keys, the first works.
pub fn usable(
    style: KeyStyle,
    bindings: &[Binding],
    keys: &[AppKey],
    granted: &Granted,
    name: impl Fn(&str) -> String,
) -> Vec<OwnKey> {
    let mut usable: Vec<OwnKey> = Vec::new();
    for key in keys {
        let Some(trigger) = Trigger::parse(&key.keys) else {
            tracing::warn!(
                keys = key.keys,
                "ignoring a shortcut whose keys can't be read"
            );
            continue;
        };
        let (does, named) = match key.runs() {
            Some(command) => (Does::Run(command.to_string()), command.to_string()),
            None if key.app.is_empty() => continue,
            None => (Does::Open(key.app.clone()), name(&key.app)),
        };
        if refusal(style, bindings, trigger, granted).is_some()
            || usable.iter().any(|own| own.trigger == trigger)
        {
            continue;
        }
        usable.push(OwnKey {
            trigger,
            does,
            name: named,
        });
    }
    usable
}

/// `own` with the keys for plugins' actions that work in `style` added, after the ones there: for
/// a plugin that's on and lists the action (`offered`), on keys nothing else has.
pub fn with_plugin_keys(
    mut own: Vec<OwnKey>,
    style: KeyStyle,
    bindings: &[Binding],
    keys: &[PluginKey],
    granted: &Granted,
    offered: &[crate::plugins::Offered],
) -> Vec<OwnKey> {
    for key in keys {
        let Some(trigger) = Trigger::parse(&key.keys) else {
            continue;
        };
        let Some((from, action)) = offered
            .iter()
            .filter(|offered| offered.plugin == key.plugin)
            .find_map(|offered| {
                let action = offered.actions.iter().find(|a| a.id == key.action)?;
                Some((offered.name.clone(), action.label.clone()))
            })
        else {
            continue;
        };
        if refusal(style, bindings, trigger, granted).is_some()
            || own.iter().any(|o| o.trigger == trigger)
        {
            continue;
        }
        own.push(OwnKey {
            trigger,
            does: Does::Plugin {
                plugin: key.plugin.clone(),
                from,
                action: key.action.clone(),
            },
            name: action,
        });
    }
    own
}

/// `slipstream --check-keys`, for the Settings app: a line for each of `specs`, of its keys as
/// the specification writes them, as a person reads them, and why they can't open an app in
/// `style`, empty when they can, separated by tabs. Keys that can't be read have only the reason.
pub fn check_listing(
    style: KeyStyle,
    bindings: &[Binding],
    specs: &[String],
    granted: &Granted,
) -> String {
    let mut text = String::new();
    for spec in specs {
        let line = match Trigger::parse(spec) {
            Some(trigger) => {
                let label = trigger.label();
                let why = refusal(style, bindings, trigger, granted)
                    .map(|refusal| match refusal {
                        // Here, the key can be freed: changed in the list of Slipstream's own.
                        Refusal::Slipstreams(_) => format!(
                            "{} Change that key in the list above, and {label} is free.",
                            refusal.say(&label)
                        ),
                        _ => refusal.say(&label),
                    })
                    .unwrap_or_default();
                format!("{}\t{label}\t{why}", trigger.spec())
            }
            None => format!("{spec}\t\tThose keys can't be read."),
        };
        text.push_str(&line);
        text.push('\n');
    }
    text
}

#[cfg(test)]
mod tests {
    use slipstream_config::shortcuts::Shortcut;

    use super::*;
    use crate::keys;

    /// The keys of `style` as it comes.
    fn style_keys(style: KeyStyle) -> Vec<keys::Binding> {
        keys::checked(keys::defaults(style), style)
    }

    fn trigger(spec: &str) -> Trigger {
        Trigger::parse(spec).unwrap()
    }

    fn app_key(keys: &str, app: &str) -> AppKey {
        AppKey {
            keys: keys.into(),
            app: app.into(),
            command: String::new(),
        }
    }

    #[test]
    fn own_shortcuts_never_take_a_key_of_the_style_in_force() {
        for style in KeyStyle::ALL {
            for binding in keys::checked(keys::defaults(style), style) {
                let trigger = Trigger::from_press(binding.mods, binding.key);
                assert!(
                    refusal(style, &style_keys(style), trigger, &Granted::new()).is_some(),
                    "{style:?} {}",
                    trigger.label()
                );
            }
        }
    }

    #[test]
    fn own_shortcuts_never_take_keys_kept_for_typing_aids_screen_readers_and_games() {
        let kept = [
            "CTRL+ALT+F1",
            "CTRL+ALT+F12",
            "ALT+Sys_Req",
            "CTRL+space",
            "LOGO+period",
            "LOGO+semicolon",
            "CTRL+SHIFT+u",
            "CTRL+SHIFT+g",
            "Insert",
            "LOGO+ALT+s",
            "SHIFT+Tab",
            "F12",
            "SHIFT+F3",
            "CTRL+Tab",
            "ALT+Left",
            "CTRL+ALT+Right",
        ];
        for style in KeyStyle::ALL {
            for spec in kept {
                assert!(
                    refusal(style, &style_keys(style), trigger(spec), &Granted::new()).is_some(),
                    "{style:?} {spec}"
                );
            }
            // Super+Space is IBus's in the Windows style and the launcher in the others.
            assert!(
                refusal(
                    style,
                    &style_keys(style),
                    trigger("LOGO+space"),
                    &Granted::new()
                )
                .is_some()
            );
        }
        // Keys that type stay the focused app's.
        assert_eq!(
            refusal(
                KeyStyle::Windows,
                &style_keys(KeyStyle::Windows),
                trigger("g"),
                &Granted::new()
            ),
            Some(Refusal::Types)
        );
    }

    #[test]
    fn an_apps_own_shortcut_is_not_taken() {
        let mut granted = Granted::new();
        let spec = trigger("CTRL+ALT+m").spec();
        granted.set(
            "org.example.Chat",
            "Chat",
            vec![Shortcut {
                id: "talk".into(),
                trigger: spec.clone(),
                ..Shortcut::default()
            }],
        );
        assert_eq!(
            refusal(
                KeyStyle::Windows,
                &style_keys(KeyStyle::Windows),
                trigger(&spec),
                &granted
            ),
            Some(Refusal::Taken("Chat".into()))
        );
    }

    /// Keys free in `free` that `taken` uses for itself.
    fn clash(free: KeyStyle, taken: KeyStyle) -> Trigger {
        keys::checked(keys::defaults(taken), taken)
            .into_iter()
            .map(|b| Trigger::from_press(b.mods, b.key))
            .find(|t| refusal(free, &style_keys(free), *t, &Granted::new()).is_none())
            .expect("the styles differ somewhere")
    }

    #[test]
    fn changing_style_keeps_own_shortcuts_and_a_clash_only_waits() {
        let keys = vec![app_key(
            &clash(KeyStyle::Windows, KeyStyle::Mac).spec(),
            "org.example.Files",
        )];
        let name = |id: &str| id.to_string();
        let windows = usable(
            KeyStyle::Windows,
            &style_keys(KeyStyle::Windows),
            &keys,
            &Granted::new(),
            name,
        );
        assert_eq!(windows.len(), 1);
        assert!(
            usable(
                KeyStyle::Mac,
                &style_keys(KeyStyle::Mac),
                &keys,
                &Granted::new(),
                name
            )
            .is_empty()
        );
        // Nothing is taken out of the file, so it works again in the Windows style.
        assert_eq!(
            usable(
                KeyStyle::Windows,
                &style_keys(KeyStyle::Windows),
                &keys,
                &Granted::new(),
                name
            ),
            windows
        );
    }

    #[test]
    fn of_two_own_shortcuts_on_the_same_keys_the_first_works() {
        let keys = vec![
            app_key("LOGO+CTRL+g", "org.example.Files"),
            app_key("SUPER+ctrl+G", "org.example.Notes"),
            app_key("not keys", "org.example.Notes"),
        ];
        let own = usable(
            KeyStyle::Windows,
            &style_keys(KeyStyle::Windows),
            &keys,
            &Granted::new(),
            |id| id.rsplit('.').next().unwrap().to_string(),
        );
        assert_eq!(own.len(), 1);
        assert_eq!(
            (&own[0].does, own[0].name.as_str()),
            (&Does::Open("org.example.Files".into()), "Files")
        );
    }

    /// The promise in the keys guide: one of your own shortcuts can run a command, said as it is
    /// in the key list, and its keys are refused to anything else with what they run.
    #[test]
    fn your_own_shortcut_can_run_a_command() {
        let keys = vec![
            AppKey {
                keys: "LOGO+CTRL+e".into(),
                app: String::new(),
                command: " $EDITOR ~/notes.md ".into(),
            },
            // Neither an app nor a command: nothing to do.
            AppKey {
                keys: "LOGO+CTRL+j".into(),
                app: String::new(),
                command: "  ".into(),
            },
        ];
        let own = usable(
            KeyStyle::Windows,
            &style_keys(KeyStyle::Windows),
            &keys,
            &Granted::new(),
            |id| id.to_string(),
        );
        assert_eq!(own.len(), 1);
        assert_eq!(own[0].does, Does::Run("$EDITOR ~/notes.md".into()));
        assert_eq!(own[0].says(), "run $EDITOR ~/notes.md");
        assert_eq!(
            own[0].refusal().say("Super+Ctrl+E"),
            "Super+Ctrl+E already runs $EDITOR ~/notes.md."
        );
    }

    /// A plugin can't bind keys itself: only the person's own `[[keys.plugin]]` give its actions
    /// keys, and only for a plugin that's on and lists the action, on keys nothing else has.
    #[test]
    fn a_plugin_s_action_has_keys_only_the_person_gave_it() {
        use slipstream_config::plugins::surfaces::Action;
        let offered = [crate::plugins::Offered {
            plugin: "timer".into(),
            name: "Timer".into(),
            actions: vec![Action {
                id: "start".into(),
                label: "Start the timer".into(),
            }],
        }];
        let plugin_key = |keys: &str, plugin: &str, action: &str| PluginKey {
            keys: keys.into(),
            plugin: plugin.into(),
            action: action.into(),
        };
        let apps = vec![app_key("LOGO+CTRL+g", "org.example.Files")];
        let own = usable(
            KeyStyle::Windows,
            &style_keys(KeyStyle::Windows),
            &apps,
            &Granted::new(),
            |id| id.into(),
        );
        let keys = [
            plugin_key("LOGO+CTRL+t", "timer", "start"),
            // Not an action it lists, a plugin that isn't on, keys an app already opens, and a
            // key of the style's own.
            plugin_key("LOGO+CTRL+y", "timer", "format-disk"),
            plugin_key("LOGO+CTRL+u", "lamp", "start"),
            plugin_key("LOGO+CTRL+g", "timer", "start"),
            plugin_key("F12", "timer", "start"),
        ];
        let own = with_plugin_keys(
            own,
            KeyStyle::Windows,
            &style_keys(KeyStyle::Windows),
            &keys,
            &Granted::new(),
            &offered,
        );
        assert_eq!(own.len(), 2);
        assert_eq!(own[1].trigger, trigger("LOGO+CTRL+t"));
        assert_eq!(
            own[1].does,
            Does::Plugin {
                plugin: "timer".into(),
                from: "Timer".into(),
                action: "start".into()
            }
        );
        assert_eq!(own[1].says(), "Timer: Start the timer");
        assert_eq!(own[1].refusal(), Refusal::Taken("Timer".into()));
        assert!(
            with_plugin_keys(
                Vec::new(),
                KeyStyle::Windows,
                &style_keys(KeyStyle::Windows),
                &keys,
                &Granted::new(),
                &[]
            )
            .is_empty()
        );
    }

    #[test]
    fn the_settings_app_is_told_why_keys_cant_be_used() {
        let taken = clash(KeyStyle::Mac, KeyStyle::Windows);
        let specs = [
            "LOGO+CTRL+g".to_string(),
            taken.spec(),
            "nonsense+".to_string(),
        ];
        let listing = check_listing(
            KeyStyle::Windows,
            &style_keys(KeyStyle::Windows),
            &specs,
            &Granted::new(),
        );
        let lines: Vec<Vec<&str>> = listing.lines().map(|l| l.split('\t').collect()).collect();
        assert_eq!(lines[0], ["LOGO+CTRL+g", "Super+Ctrl+G", ""]);
        assert_eq!(
            lines[1][2],
            format!(
                "{} is already Slipstream's, for \u{201c}{}\u{201d}. Change that key in the list above, and {} is free.",
                taken.label(),
                keys::action_for(&style_keys(KeyStyle::Windows), taken.mods, taken.key)
                    .map(|action| action.describe())
                    .unwrap_or_default(),
                taken.label()
            )
        );
        assert_eq!(lines[2][2], "Those keys can't be read.");
    }
}
