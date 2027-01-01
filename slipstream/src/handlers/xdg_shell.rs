use smithay::{
    desktop::{
        PopupKeyboardGrab, PopupKind, PopupManager, PopupPointerGrab, PopupUngrabStrategy, Window,
        find_popup_root_surface, get_popup_toplevel_coords,
    },
    input::{Seat, pointer::Focus},
    reexports::{
        wayland_protocols::xdg::shell::server::xdg_toplevel,
        wayland_server::protocol::{wl_output, wl_seat, wl_surface::WlSurface},
    },
    utils::Serial,
    wayland::{
        input_method::InputMethodKeyboardGrab,
        shell::xdg::{
            PopupSurface, PositionerState, ToplevelSurface, XdgShellHandler, XdgShellState,
        },
    },
};

use crate::{Slipstream, focus::KeyboardFocus};

impl XdgShellHandler for Slipstream {
    fn xdg_shell_state(&mut self) -> &mut XdgShellState {
        &mut self.protocols.xdg_shell_state
    }

    fn new_toplevel(&mut self, surface: ToplevelSurface) {
        // A toplevel exists from the moment a client creates it, and plenty are never shown: Qt
        // makes one and drops it again as a drag starts. Tiling on creation gave each of those a
        // tile and the keyboard for the millisecond it lived, which retiled the workspace twice
        // and left focus somewhere else. It's tiled when it maps instead — `map_if_ready` in the
        // commit handler. Its initial configure waits for its first commit too
        // (`send_initial_configure`), when its minimum size is known, so it can carry the size of
        // the tile it will get and its first buffer is already the right size.
        self.untrack_background_app(surface.wl_surface());
        self.unmapped.push(Window::new_wayland_window(surface));
    }

    fn toplevel_destroyed(&mut self, surface: ToplevelSurface) {
        // One that never mapped was never tiled: dropping it changes nothing on screen.
        self.unmapped
            .retain(|window| window.toplevel() != Some(&surface));
        self.fullscreen_on_map
            .retain(|window| window.toplevel() != Some(&surface));
        self.maximise_on_map
            .retain(|window| window.toplevel() != Some(&surface));
        if let Some(window) = self.toplevel_window(&surface) {
            self.remove_window(&window);
            self.track_closed_app(&window);
        }
    }

    // F11, fullscreen video, games. Players and games often ask before they map at all, so a
    // toplevel still waiting for its first buffer is noted and goes fullscreen as it maps.
    fn fullscreen_request(
        &mut self,
        surface: ToplevelSurface,
        output: Option<wl_output::WlOutput>,
    ) {
        if let Some(window) = self.toplevel_window(&surface) {
            // A player or a game may name the screen it wants to fill — a monitor picker in its
            // own settings. Send the window there first, then fill that screen.
            if let Some(wanted) = output.as_ref().and_then(|o| self.output_named(o)) {
                self.send_window_to_screen(&window, &wanted);
            }
            self.set_fullscreen(&window, true);
        } else if let Some(window) = self.unmapped_window(&surface) {
            self.fullscreen_on_map.retain(|waiting| waiting != &window);
            self.fullscreen_on_map.push(window);
        }
    }

    fn unfullscreen_request(&mut self, surface: ToplevelSurface) {
        if let Some(window) = self.toplevel_window(&surface) {
            self.set_fullscreen(&window, false);
        } else if let Some(window) = self.unmapped_window(&surface) {
            self.fullscreen_on_map.retain(|waiting| waiting != &window);
        }
    }

    // A floating window's own maximise button, and apps that open maximised as they were left.
    fn maximize_request(&mut self, surface: ToplevelSurface) {
        self.maximise_asked(&surface, true);
    }

    fn unmaximize_request(&mut self, surface: ToplevelSurface) {
        self.maximise_asked(&surface, false);
    }

    fn minimize_request(&mut self, surface: ToplevelSurface) {
        if let Some(window) = self.toplevel_window(&surface) {
            self.minimise_asked(&window);
        }
    }

    /// A menu that had the keyboard without a grab of its own to give it back (one opened while
    /// an input method held the keyboard, see `grab`) has gone: the keyboard goes back to the
    /// window it was in.
    fn popup_destroyed(&mut self, surface: PopupSurface) {
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        let had_it = matches!(
            keyboard.current_focus(),
            Some(KeyboardFocus::Wayland(focus)) if focus == *surface.wl_surface()
        );
        // A menu's own grab gives the keyboard back itself; an input method's never does.
        let menus = keyboard
            .with_grab(|_, held| !held.is::<InputMethodKeyboardGrab>())
            .unwrap_or(false);
        if had_it && !menus {
            self.restore_focus();
        }
    }

    fn new_popup(&mut self, surface: PopupSurface, _positioner: PositionerState) {
        self.unconstrain_popup(&surface);
        let _ = self.popups.track_popup(PopupKind::Xdg(surface));
    }

    fn reposition_request(
        &mut self,
        surface: PopupSurface,
        positioner: PositionerState,
        token: u32,
    ) {
        surface.with_pending_state(|state| {
            let geometry = positioner.get_geometry();
            state.geometry = geometry;
            state.positioner = positioner;
        });
        self.unconstrain_popup(&surface);
        surface.send_repositioned(token);
    }

    // Tiled windows ignore drag-to-move and drag-to-resize from their title bars; floating ones
    // move and resize, for a press the app really has.
    fn move_request(&mut self, surface: ToplevelSurface, seat: wl_seat::WlSeat, serial: Serial) {
        match self.pressed_on_floating(&surface, &seat, serial) {
            Some((window, location, button)) => {
                self.start_floating_move(window, location, button, serial);
            }
            None => tracing::debug!("a move was asked for without a press on a floating window"),
        }
    }

    fn resize_request(
        &mut self,
        surface: ToplevelSurface,
        seat: wl_seat::WlSeat,
        serial: Serial,
        edges: xdg_toplevel::ResizeEdge,
    ) {
        if let Some((window, location, button)) = self.pressed_on_floating(&surface, &seat, serial)
        {
            self.start_floating_resize(window, edges, location, button, serial);
        }
    }

    /// A menu asks to take the keyboard and pointer until it's dismissed, so arrows and Esc
    /// reach it and a click outside closes it rather than landing on whatever is behind.
    fn grab(&mut self, surface: PopupSurface, seat: wl_seat::WlSeat, serial: Serial) {
        // Nothing takes the keyboard or the pointer while locked: the menu is dismissed.
        if self.lock.is_some() {
            surface.send_popup_done();
            return;
        }
        let Some(seat) = Seat::<Slipstream>::from_resource(&seat) else {
            return;
        };
        let popup = PopupKind::Xdg(surface);
        let Ok(root) = find_popup_root_surface(&popup) else {
            return;
        };
        let Ok(mut grab) =
            self.popups
                .grab_popup(KeyboardFocus::Wayland(root), popup, &seat, serial)
        else {
            return;
        };
        // Another grab already holds the seat and this one isn't part of it: the client is out
        // of step, so drop the whole chain rather than leave input captured by a stale menu.
        if let Some(keyboard) = seat.get_keyboard() {
            let theirs = keyboard.has_grab(serial)
                || keyboard.has_grab(grab.previous_serial().unwrap_or(serial));
            // An input method holds the keyboard for as long as the app in front is taking text
            // (fcitx5 and a terminal, all the time). That is no stale menu: taking it for one
            // closed every menu of such an app the moment it opened. The menu gets the keyboard's
            // focus, which ends the text and with it the input method's hold; the hold itself is
            // the input method's to let go of, and `popup_destroyed` hands the keyboard back.
            let input_method = keyboard
                .with_grab(|_, held| held.is::<InputMethodKeyboardGrab>())
                .unwrap_or(false);
            if keyboard.is_grabbed() && !theirs && !input_method {
                grab.ungrab(PopupUngrabStrategy::All);
                return;
            }
            keyboard.set_focus(self, grab.current_grab(), serial);
            if !input_method {
                keyboard.set_grab(self, PopupKeyboardGrab::new(&grab), serial);
            }
            tracing::debug!(input_method, "a popup took the keyboard");
        }
        if let Some(pointer) = seat.get_pointer() {
            let theirs = pointer.has_grab(serial)
                || pointer.has_grab(grab.previous_serial().unwrap_or(grab.serial()));
            if pointer.is_grabbed() && !theirs {
                grab.ungrab(PopupUngrabStrategy::All);
                return;
            }
            pointer.set_grab(self, PopupPointerGrab::new(&grab), serial, Focus::Keep);
        }
    }
}

/// A popup's commit: its first is answered with its initial configure. Toplevels get theirs from
/// `Slipstream::send_initial_configure`.
pub fn handle_commit(popups: &mut PopupManager, surface: &WlSurface) {
    popups.commit(surface);
    if let Some(PopupKind::Xdg(xdg)) = popups.find_popup(surface)
        && !xdg.is_initial_configure_sent()
    {
        // Only a re-configure is ever refused, so the initial one can't fail.
        xdg.send_configure().expect("initial configure failed");
    }
}

impl Slipstream {
    /// For a move or resize an app asks for: its floating window, and where and with which button
    /// the pointer was pressed, when `serial` is a press on that window still held.
    fn pressed_on_floating(
        &self,
        surface: &ToplevelSurface,
        seat: &wl_seat::WlSeat,
        serial: Serial,
    ) -> Option<(
        Window,
        smithay::utils::Point<f64, smithay::utils::Logical>,
        u32,
    )> {
        use smithay::wayland::seat::WaylandFocus;
        let window = self.toplevel_window(surface)?;
        if !self.workspaces.is_floating(&window) || self.lock.is_some() {
            return None;
        }
        let pointer = Seat::<Slipstream>::from_resource(seat)?.get_pointer()?;
        if !pointer.has_grab(serial) {
            return None;
        }
        let start = pointer.grab_start_data()?;
        let pressed_on = start
            .focus
            .as_ref()
            .and_then(|(focus, _)| focus.wl_surface())
            .map(|pressed| crate::takeback::root_of(&pressed));
        (pressed_on.as_ref() == Some(surface.wl_surface())).then_some((
            window,
            start.location,
            start.button,
        ))
    }

    /// The window for a toplevel, on any workspace or minimised into the code rain. A window closed
    /// while minimised has to be found here too, or its stream outlives it.
    fn toplevel_window(&self, surface: &ToplevelSurface) -> Option<Window> {
        self.all_open_windows().into_iter().find(|w| {
            w.toplevel()
                .is_some_and(|t| t.wl_surface() == surface.wl_surface())
        })
    }

    /// The window for a toplevel that hasn't shown anything yet, so a request it makes before
    /// its first buffer isn't simply dropped.
    fn unmapped_window(&self, surface: &ToplevelSurface) -> Option<Window> {
        self.unmapped
            .iter()
            .find(|window| window.toplevel() == Some(surface))
            .cloned()
    }

    fn unconstrain_popup(&self, popup: &PopupSurface) {
        let Ok(root) = find_popup_root_surface(&PopupKind::Xdg(popup.clone())) else {
            return;
        };
        let Some(window) = self
            .space
            .elements()
            .find(|w| w.toplevel().is_some_and(|t| t.wl_surface() == &root))
        else {
            return;
        };

        // Kept to the screen its window is on, not the first one.
        let Some(output_geo) = self
            .output_for_window(window)
            .and_then(|output| self.space.output_geometry(&output))
        else {
            return;
        };
        let Some(window_geo) = self.space.element_geometry(window) else {
            return;
        };

        // The positioner works relative to the parent's geometry.
        let mut target = output_geo;
        target.loc -= get_popup_toplevel_coords(&PopupKind::Xdg(popup.clone()));
        target.loc -= window_geo.loc;

        popup.with_pending_state(|state| {
            state.geometry = state.positioner.get_unconstrained_geometry(target);
        });
    }
}

impl Slipstream {
    /// An app asks for its window to be maximised, or put back. It's owed an answer even when
    /// nothing changes.
    fn maximise_asked(&mut self, surface: &ToplevelSurface, maximised: bool) {
        self.maximise_on_map
            .retain(|waiting| waiting.toplevel() != Some(surface));
        if let Some(window) = self.toplevel_window(surface) {
            if self.set_floating_maximised(&window, maximised) {
                return;
            }
        } else if maximised && let Some(window) = self.unmapped_window(surface) {
            self.maximise_on_map.push(window);
        }
        // Before its first commit, its initial configure is the answer.
        if surface.is_initial_configure_sent() {
            surface.send_configure();
        }
    }
}
