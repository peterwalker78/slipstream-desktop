//! The apps in the background on the bar, when Settings puts them there: which, what the bar
//! draws for each, and what a press on one does. An app on the bar isn't in Background apps too.

use std::time::Instant;

use smithay::wayland::xdg_activation::XdgActivationTokenData;

use super::*;
use crate::tray::{self, Command, Snapshot, item::Status};

#[derive(Default)]
pub struct OnBar {
    /// A tray item asked to come forward from its icon on the bar: one that refuses shows its
    /// menu instead.
    pub(super) activation: Option<String>,
    /// The apps on the bar as last put together, for each icon size a bar asked for, and what
    /// from. Screens at different scales each have theirs.
    built: Vec<(BarInputs, std::rc::Rc<[crate::bar::TrayApp]>)>,
    /// The tray items on the bar, by key, in their order there: what a press on one finds.
    pub(super) keys: Vec<String>,
}

/// The most apps the bar shows; the rest stay in Background apps.
const MOST_ON_BAR: usize = 12;

/// What the apps on the bar are put together from.
#[derive(PartialEq)]
struct BarInputs {
    tray: u64,
    keys: Vec<String>,
    px: u32,
    catalog: u64,
}

impl Slipstream {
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

    /// The tray items on the bar, by key, in the tray's order: every one but those that say they
    /// have nothing to show just now, up to `MOST_ON_BAR`, while Settings has them there.
    pub fn bar_keys(&self) -> Vec<String> {
        if !self.settings.appearance.background_apps_on_bar {
            return Vec::new();
        }
        self.background
            .tray
            .items()
            .iter()
            .filter(|item| item.props.status != Status::Passive)
            .take(MOST_ON_BAR)
            .map(|item| item.key.clone())
            .collect()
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
