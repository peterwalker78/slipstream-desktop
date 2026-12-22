//! The menu of an app on the bar, put there by a plugin that needs `background-apps`: the same
//! menu Background Apps draws (`tray_menu.rs`), dropping from under the app's icon instead of its
//! chip, as other desktops' trays show an app's menu. While it's open it has the keys and the
//! pointer, as a panel does, and a click anywhere else puts it away.

use smithay::{
    backend::renderer::gles::GlesRenderer,
    input::keyboard::Keysym,
    utils::{Logical, Rectangle},
};

use crate::{
    Slipstream, bar,
    flow::Drawer,
    render::OutputElement,
    tray::{self, Command},
    tray_menu::{self, End, Ghost, Menu, Outcome},
};

#[derive(Default)]
pub struct BarMenu {
    menu: Option<Menu>,
    /// Menus put away, fading where they were.
    ghosts: Vec<Ghost>,
    /// When an entry was chosen: the menu closes once its flash has shown.
    chosen_at: Option<f64>,
    /// The time it was last drawn at, for a menu closed without one.
    now: f64,
    reduced_motion: bool,
    /// Never opened: the menu comes and goes as a card, not a drawer. Here for `Panel`.
    pub(crate) drawer: Drawer,
}

impl BarMenu {
    pub fn is_open(&self) -> bool {
        self.menu.is_some()
    }

    /// The tray item whose menu is open.
    pub fn item(&self) -> Option<&str> {
        self.menu.as_ref().map(Menu::item)
    }

    /// Opens tray item `item`'s menu under `anchor`, its icon, in logical pixels on the screen.
    pub fn open(&mut self, item: String, anchor: Rectangle<f64, Logical>, now: f64) {
        self.close_at(now);
        self.menu = Some(Menu::new(item, anchor, false, now));
    }

    pub fn close(&mut self) {
        self.close_at(self.now);
    }

    /// Puts the menu away at `now`, its cards fading where they were.
    pub fn close_at(&mut self, now: f64) {
        if let Some(menu) = self.menu.take() {
            self.ghosts.extend(menu.into_ghosts(now));
        }
        self.chosen_at = None;
    }

    pub fn forget_painted_text(&mut self) {}

    /// The open menu's entries have arrived, or changed.
    pub fn layout(&mut self, item: &str, layout: tray::menu::Layout, now: f64) {
        if let Some(menu) = self.menu.as_mut().filter(|menu| menu.item() == item) {
            menu.set_layout(layout, now);
        }
    }

    pub fn failed(&mut self, item: &str) {
        if let Some(menu) = self.menu.as_mut().filter(|menu| menu.item() == item) {
            menu.set_failed();
        }
    }

    fn key(&mut self, sym: Keysym, shift: bool, now: f64) -> Option<Outcome> {
        Some(self.menu.as_mut()?.key(sym, shift, now))
    }

    fn hover(&mut self, x: f64, y: f64, now: f64) -> Option<Outcome> {
        Some(self.menu.as_mut()?.hover(x, y, now))
    }

    /// A press at (`x`, `y`): what the menu makes of it, or `None` outside it.
    fn click(&mut self, x: f64, y: f64, now: f64) -> Option<Outcome> {
        self.menu.as_mut()?.click(x, y, now)
    }

    /// Closes the menu once a chosen entry's flash has shown.
    pub fn finish_choice(&mut self, now: f64) {
        if let Some(at) = self.chosen_at
            && now - at >= tray_menu::confirm_length(self.reduced_motion)
        {
            self.close_at(now);
        }
    }

    /// The menu and any put away still fading, into `out`, front first.
    pub fn elements(
        &mut self,
        renderer: &mut GlesRenderer,
        frame: crate::panel::Frame,
        icons: &mut crate::explorer::Explorer,
        out: &mut Vec<OutputElement>,
    ) {
        let now = frame.time;
        self.now = now;
        self.reduced_motion = frame.reduced_motion;
        if let Some(menu) = self.menu.as_mut() {
            out.extend(
                menu.elements(
                    renderer,
                    frame,
                    frame.ring,
                    frame.reduced_motion,
                    &mut |name, px| icons.named_icon(name, px),
                )
                .into_iter()
                .map(OutputElement::Memory),
            );
        }
        self.ghosts.retain(|ghost| !ghost.faded(now));
        out.extend(
            self.ghosts
                .iter()
                .filter_map(|ghost| ghost.element(renderer, now, frame.reduced_motion))
                .map(OutputElement::Memory),
        );
    }
}

impl Slipstream {
    /// Opens tray item `item`'s menu under its icon, number `index` on the focused screen's bar,
    /// or puts it away if it's the one already open.
    pub(crate) fn open_bar_menu(&mut self, item: String, index: usize) {
        if self.bar_menu.item() == Some(item.as_str()) {
            self.bar_menu.close_at(self.clock.now());
            return;
        }
        let Some(anchor) = self.bar_area(bar::Target::App(index)) else {
            return;
        };
        self.close_panels();
        let now = self.clock.tick();
        self.bar_menu.open(item.clone(), anchor, now);
        tray::send(Command::OpenMenu { item });
    }

    pub fn bar_menu_key(&mut self, key: Keysym, shift: bool) {
        let now = self.clock.now();
        if let Some(outcome) = self.bar_menu.key(key, shift, now) {
            self.bar_menu_outcome(outcome);
        }
    }

    /// The pointer moved to `pos` while the menu is open.
    pub fn bar_menu_hover(&mut self, pos: smithay::utils::Point<f64, Logical>) {
        let Some(screen) = self.focused_screen_geometry() else {
            return;
        };
        let now = self.clock.now();
        let (x, y) = (pos.x - screen.loc.x as f64, pos.y - screen.loc.y as f64);
        if let Some(outcome) = self.bar_menu.hover(x, y, now) {
            self.bar_menu_outcome(outcome);
        }
    }

    /// A press of pointer `button` at (`x`, `y`) on the focused screen while the menu is open.
    /// Outside it, the menu goes, and a press on the bar does what it does there, except on the
    /// icon whose menu it was, which only puts it away.
    pub fn bar_menu_click(&mut self, x: f64, y: f64, button: u32) {
        let now = self.clock.now();
        if let Some(outcome) = self.bar_menu.click(x, y, now) {
            self.bar_menu_outcome(outcome);
            return;
        }
        let item = self.bar_menu.item().map(str::to_string);
        self.bar_menu.close_at(now);
        let target = (!self.fullscreen_on_screen())
            .then(|| self.focused_bar_target(x, y))
            .flatten();
        match target {
            Some(bar::Target::App(index)) => {
                if self.background_on_bar(index) != item {
                    self.press_bar_app(index, button);
                }
            }
            Some(target) => self.bar_clicked(target),
            None => {}
        }
    }

    fn bar_menu_outcome(&mut self, outcome: Outcome) {
        for command in outcome.commands {
            tray::send(command);
        }
        match outcome.end {
            End::Open => {}
            End::Closed => self.bar_menu.close_at(self.clock.now()),
            End::Chosen => {
                // Whatever the entry does, a window it brings up was asked for.
                self.concentration.asked(std::time::Instant::now());
                let now = self.clock.now();
                self.bar_menu.chosen_at.get_or_insert(now);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ITEM: &str = ":1.5/StatusNotifierItem";

    fn icon() -> Rectangle<f64, Logical> {
        Rectangle::new((1000.0, 0.0).into(), (26.0, 33.0).into())
    }

    /// The promise in the guide: an app's menu drops from under its icon, takes the keys while
    /// it's open, a click outside it puts it away, and a chosen entry closes it once it has shown.
    #[test]
    fn an_apps_menu_from_the_bar_opens_under_its_icon_and_goes_as_a_menu_does() {
        let mut menu = BarMenu::default();
        assert!(!menu.is_open());
        menu.open(ITEM.into(), icon(), 0.0);
        assert_eq!(menu.item(), Some(ITEM));
        assert_eq!(
            menu.key(Keysym::Escape, false, 0.0),
            Some(Outcome {
                commands: Vec::new(),
                end: End::Closed
            })
        );
        assert!(
            menu.click(5.0, 500.0, 0.0).is_none(),
            "a press far from it is outside"
        );
        menu.close_at(0.0);
        assert!(!menu.is_open());
        assert!(menu.key(Keysym::Escape, false, 0.0).is_none());

        menu.open(ITEM.into(), icon(), 1.0);
        menu.chosen_at = Some(1.0);
        menu.finish_choice(1.0 + tray_menu::confirm_length(false) - 0.01);
        assert!(menu.is_open(), "open while the entry flashes");
        menu.finish_choice(1.0 + tray_menu::confirm_length(false) + 0.01);
        assert!(!menu.is_open());
    }
}
