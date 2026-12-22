//! The apps in the background as the plugins that need `background-apps` see them, and the ones
//! they put on the bar: each tray item's id with the plugins, what the bar draws for each, and what
//! a press on one does.

use std::time::Instant;

use smithay::wayland::xdg_activation::XdgActivationTokenData;

use super::*;
use crate::tray::{self, Command, Snapshot, item::Status};

#[derive(Default)]
pub struct OnBar {
    /// A tray item asked to come forward from its icon on the bar: one that refuses shows its
    /// menu instead.
    pub(super) activation: Option<String>,
    /// The id each tray item goes by with the plugins, kept while it lasts, and the next one.
    ids: Vec<(String, String)>,
    next_id: u32,
    /// The tray's and the app catalogue's revisions as the plugins were last told of the apps.
    told_for: Option<(u64, u64)>,
    /// The apps on the bar as last put together, for each icon size a bar asked for, and what
    /// from. Screens at different scales each have theirs.
    built: Vec<(BarInputs, std::rc::Rc<[crate::bar::TrayApp]>)>,
    /// The tray items on the bar, by key, in their order there: what a press on one finds.
    pub(super) keys: Vec<String>,
}

/// What the apps on the bar are put together from.
#[derive(PartialEq)]
struct BarInputs {
    tray: u64,
    keys: Vec<String>,
    px: u32,
    catalog: u64,
}

impl Slipstream {
    /// The id tray item `key` goes by with the plugins: `app-` and a number, the same for as long
    /// as the item lasts, saying nothing of its bus name.
    fn tray_id(&mut self, key: &str) -> String {
        let background = &mut self.background;
        if let Some((_, id)) = background.on_bar.ids.iter().find(|(known, _)| known == key) {
            return id.clone();
        }
        background.on_bar.next_id += 1;
        let id = format!("app-{}", background.on_bar.next_id);
        background.on_bar.ids.push((key.to_string(), id.clone()));
        id
    }

    /// The plugins that need `background-apps` are told of every tray item, when they change or
    /// one of them has just started.
    pub fn plugins_see_background_apps(&mut self) {
        if !self
            .plugins
            .wants(slipstream_config::plugins::Need::BackgroundApps)
        {
            self.background.on_bar.told_for = None;
            return;
        }
        let now = (
            self.background.tray.revision(),
            self.explorer.catalog_version(),
        );
        let locked = self.lock.is_some();
        if !tell_now(
            locked,
            self.background.on_bar.told_for,
            now,
            self.plugins.apps_untold(),
        ) {
            return;
        }
        self.background.on_bar.told_for = Some(now);
        let items: Vec<Snapshot> = self.background.tray.items().to_vec();
        self.background
            .on_bar
            .ids
            .retain(|(key, _)| items.iter().any(|item| item.key == *key));
        let apps: Vec<slipstream_config::plugins::BackgroundApp> = items
            .iter()
            .map(|item| slipstream_config::plugins::BackgroundApp {
                id: self.tray_id(&item.key),
                app: item.props.id.clone(),
                name: self.item_name(item),
                status: match item.props.status {
                    Status::Passive => "passive",
                    Status::Active => "active",
                    Status::NeedsAttention => "needs-attention",
                },
            })
            .collect();
        self.plugins.background_apps(&apps);
    }

    /// What a tray item is called: its app's name, else its title, else its ID.
    pub(super) fn item_name(&self, item: &Snapshot) -> String {
        let names = [item.props.id.as_str(), item.props.title.as_str()];
        self.explorer
            .app_for_item(&names, item.process.as_ref())
            .map(|app| app.name)
            .or_else(|| Some(item.props.title.clone()).filter(|title| !title.is_empty()))
            .or_else(|| Some(item.props.id.clone()).filter(|id| !id.is_empty()))
            .unwrap_or_else(|| "App".into())
    }

    /// The tray items the plugins put on the bar, by key, in order: each plugin's in turn, none
    /// twice, and at most `MAX_BAR_APPS`.
    pub fn bar_keys(&self) -> Vec<String> {
        use slipstream_config::plugins::{BarApps, MAX_BAR_APPS};
        let items = self.background.tray.items();
        let mut keys: Vec<String> = Vec::new();
        for chosen in self.plugins.bar_apps() {
            let these: Vec<&str> = match &chosen {
                BarApps::All => items
                    .iter()
                    .filter(|item| item.props.status != Status::Passive)
                    .map(|item| item.key.as_str())
                    .collect(),
                BarApps::These(ids) => ids
                    .iter()
                    .filter_map(|id| {
                        self.background
                            .on_bar
                            .ids
                            .iter()
                            .find(|(_, known)| known == id)
                            .map(|(key, _)| key.as_str())
                    })
                    .filter(|key| items.iter().any(|item| item.key == *key))
                    .collect(),
            };
            for key in these {
                if !keys.iter().any(|known| known == key) {
                    keys.push(key.to_string());
                }
            }
        }
        keys.truncate(MAX_BAR_APPS);
        keys
    }

    /// The apps on the bar, with their icons at `px`, put together again only when something
    /// they're made from has changed.
    pub fn bar_tray_apps(&mut self, px: u32) -> std::rc::Rc<[crate::bar::TrayApp]> {
        let inputs = BarInputs {
            tray: self.background.tray.revision(),
            keys: self.bar_keys(),
            px,
            catalog: self.explorer.catalog_version(),
        };
        // Lists made from anything other than what's there now are no longer drawn.
        self.background.on_bar.built.retain(|(built_from, _)| {
            (built_from.tray, &built_from.keys, built_from.catalog)
                == (inputs.tray, &inputs.keys, inputs.catalog)
        });
        self.background.on_bar.keys = inputs.keys.clone();
        if let Some((_, apps)) = self
            .background
            .on_bar
            .built
            .iter()
            .find(|(built, _)| built.px == px)
        {
            return apps.clone();
        }
        let items: Vec<Snapshot> = inputs
            .keys
            .iter()
            .filter_map(|key| self.background.tray.get(key).cloned())
            .collect();
        let apps: std::rc::Rc<[crate::bar::TrayApp]> = items
            .into_iter()
            .map(|item| {
                let names = [item.props.id.as_str(), item.props.title.as_str()];
                let own = self
                    .explorer
                    .app_for_item(&names, item.process.as_ref())
                    .and_then(|app| self.explorer.app_icon(&app.id, px));
                crate::bar::TrayApp {
                    key: item.key.clone(),
                    name: self.item_name(&item),
                    icon: self.item_icon(&item, own, px),
                    attention: item.props.status == Status::NeedsAttention,
                }
            })
            .collect();
        self.background.on_bar.built.push((inputs, apps.clone()));
        apps
    }

    /// An app's icon on the bar pressed: a left click asks it to come forward, or shows its menu
    /// if that's all it has; a right click shows its menu; a middle click is its second action.
    /// Its menu drops from under its icon.
    pub(crate) fn press_bar_app(&mut self, index: usize, button: u32) {
        let Some(key) = self.background.on_bar.keys.get(index).cloned() else {
            return;
        };
        let Some(item) = self.background.tray.get(&key).cloned() else {
            return;
        };
        let (x, y) = self.bar_app_point(index);
        match button {
            crate::input::BTN_MIDDLE => {
                tray::send(Command::SecondaryActivate { item: key, x, y });
            }
            crate::input::BTN_RIGHT => self.bar_app_menu(&item, index),
            _ if item.props.item_is_menu => self.bar_app_menu(&item, index),
            _ => {
                let data = XdgActivationTokenData::default();
                let token_for = tray::TokenFor::new(Some(&item));
                data.user_data.insert_if_missing(|| token_for);
                let token = self
                    .protocols
                    .xdg_activation_state
                    .create_external_token(data)
                    .0
                    .to_string();
                self.concentration.asked(Instant::now());
                tray::send(Command::Activate {
                    item: key.clone(),
                    x,
                    y,
                    token: Some(token),
                });
                self.background.on_bar.activation = Some(key);
            }
        }
    }

    /// Where the app's icon `index` on the focused screen's bar is, on the screens: under its
    /// middle, for the apps that place what they show by it.
    fn bar_app_point(&self, index: usize) -> (i32, i32) {
        let screen = self
            .focused_screen_geometry()
            .map(|screen| screen.loc)
            .unwrap_or_default();
        let middle = self
            .button_middle(crate::bar::Target::App(index))
            .unwrap_or_default();
        (screen.x + middle as i32, screen.y + crate::bar::HEIGHT)
    }

    /// Tray item `item`'s menu, for its icon `index` on the bar: the one Slipstream draws, under
    /// the icon, or the app's own if it has none to read.
    pub(super) fn bar_app_menu(&mut self, item: &Snapshot, index: usize) {
        if item.props.menu.is_some() {
            self.open_bar_menu(item.key.clone(), index);
        } else {
            let (x, y) = self.bar_app_point(index);
            self.concentration.asked(Instant::now());
            tray::send(Command::ContextMenu {
                item: item.key.clone(),
                x,
                y,
            });
        }
    }

    /// The tray item app `index` on the bar is, by key.
    pub(crate) fn background_on_bar(&self, index: usize) -> Option<String> {
        self.background.on_bar.keys.get(index).cloned()
    }
}

/// Whether the plugins are told of the apps now, the tray and app catalogue being at revisions
/// `now`, and last told at `told_for`. Not while the screen is `locked`, as with the windows
/// open: an app wanting attention says something happened. They hear how things are once it's
/// unlocked, and otherwise only when something changed or a plugin that needs them has started
/// (`untold`).
fn tell_now(locked: bool, told_for: Option<(u64, u64)>, now: (u64, u64), untold: bool) -> bool {
    !locked && (told_for != Some(now) || untold)
}

#[cfg(test)]
mod tests {
    use super::tell_now;

    /// The promise in the plugin guide: nothing is sent while the screen is locked.
    #[test]
    fn plugins_hear_nothing_of_the_apps_in_the_background_while_the_screen_is_locked() {
        assert!(!tell_now(true, None, (1, 1), true));
        assert!(!tell_now(true, Some((1, 1)), (2, 1), false));
        // Unlocked, they hear how things are, then only what changes.
        assert!(tell_now(false, Some((1, 1)), (2, 1), false));
        assert!(!tell_now(false, Some((2, 1)), (2, 1), false));
        assert!(tell_now(false, Some((2, 1)), (2, 1), true));
    }
}
