mod compositor;
mod xdg_shell;

use std::os::unix::io::OwnedFd;

use crate::{Slipstream, focus::KeyboardFocus};

use smithay::input::dnd::{DnDGrab, DndGrabHandler, GrabType, Source};
use smithay::input::keyboard::LedState;
use smithay::input::pointer::{CursorImageStatus, Focus};
use smithay::input::{Seat, SeatHandler, SeatState};
use smithay::reexports::wayland_protocols::xdg::decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode as DecorationMode;
use smithay::reexports::wayland_protocols_misc::server_decoration::server::org_kde_kwin_server_decoration::{
    Mode as KdeMode, OrgKdeKwinServerDecoration,
};
use smithay::reexports::wayland_server::WEnum;
use smithay::wayland::shell::kde::decoration::{KdeDecorationHandler, KdeDecorationState};
use smithay::reexports::wayland_server::Resource;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::Serial;
use smithay::wayland::compositor::with_states;
use smithay::wayland::fractional_scale::{FractionalScaleHandler, with_fractional_scale};
use smithay::wayland::idle_inhibit::IdleInhibitHandler;
use smithay::wayland::idle_notify::{IdleNotifierHandler, IdleNotifierState};
use smithay::wayland::output::OutputHandler;
use smithay::input::pointer::PointerHandle;
use smithay::wayland::keyboard_shortcuts_inhibit::{
    KeyboardShortcutsInhibitHandler, KeyboardShortcutsInhibitState, KeyboardShortcutsInhibitor,
};
use smithay::wayland::pointer_constraints::PointerConstraintsHandler;
use smithay::wayland::seat::WaylandFocus;
use smithay::wayland::selection::data_device::{
    DataDeviceHandler, DataDeviceState, WaylandDndGrabHandler, set_data_device_focus,
};
use smithay::wayland::selection::primary_selection::{
    PrimarySelectionHandler, PrimarySelectionState, set_primary_focus,
};
use smithay::wayland::selection::{SelectionHandler, SelectionSource, SelectionTarget};
use smithay::wayland::shell::xdg::ToplevelSurface;
use smithay::wayland::shell::xdg::decoration::XdgDecorationHandler;
use smithay::wayland::xdg_activation::{
    XdgActivationHandler, XdgActivationState, XdgActivationToken, XdgActivationTokenData,
};

impl SeatHandler for Slipstream {
    type KeyboardFocus = KeyboardFocus;
    // The pointer aims at the same type as the keyboard, which is what Smithay's popup grab
    // needs: it moves the pointer's focus to whatever the keyboard is focused on.
    type PointerFocus = KeyboardFocus;
    type TouchFocus = WlSurface;

    fn seat_state(&mut self) -> &mut SeatState<Slipstream> {
        &mut self.protocols.seat_state
    }

    fn cursor_image(&mut self, _seat: &Seat<Self>, image: CursorImageStatus) {
        // A client's cursor is its own pixels, which could be drawn over the password card.
        if self.polkit.is_up() {
            return;
        }
        self.cursor_status = image;
    }

    fn focus_changed(&mut self, seat: &Seat<Self>, focused: Option<&KeyboardFocus>) {
        self.concentration.end();
        let dh = &self.display_handle;
        let client = focused
            .and_then(|focus| focus.wl_surface())
            .and_then(|surface| dh.get_client(surface.id()).ok());
        set_data_device_focus(dh, seat, client.clone());
        set_primary_focus(dh, seat, client);
        // The keyboard is still being changed over here, so the grabs are looked at once it has.
        let focused = focused.cloned();
        self.loop_handle
            .insert_idle(move |state| state.grabs_after_focus_change(focused.as_ref()));
    }

    fn led_state_changed(&mut self, _seat: &Seat<Self>, led_state: LedState) {
        self.update_leds(led_state);
    }
}

/// Games locking or confining the pointer: whether a constraint holds is `takeback.rs`'s call.
impl PointerConstraintsHandler for Slipstream {
    fn new_constraint(&mut self, _surface: &WlSurface, _pointer: &PointerHandle<Self>) {
        self.update_pointer_constraint();
    }
}

/// Virtual machines and remote desktops asking for every key, granted to the focused window.
impl KeyboardShortcutsInhibitHandler for Slipstream {
    fn keyboard_shortcuts_inhibit_state(&mut self) -> &mut KeyboardShortcutsInhibitState {
        &mut self.protocols.keyboard_shortcuts_inhibit_state
    }

    fn new_inhibitor(&mut self, inhibitor: KeyboardShortcutsInhibitor) {
        self.asked_again(&inhibitor.wl_surface().clone());
        self.update_shortcuts_inhibitor();
    }
}

/// `ext-idle-notify`: swayidle and the like wait on this for the seat to go quiet.
impl IdleNotifierHandler for Slipstream {
    fn idle_notifier_state(&mut self) -> &mut IdleNotifierState<Self> {
        &mut self.protocols.idle_notifier_state
    }
}

/// Apps playing video ask for the screen to stay awake; while any does, the UI doesn't fade, and
/// nothing waiting on `ext-idle-notify` is told the seat has gone quiet either.
impl IdleInhibitHandler for Slipstream {
    fn inhibit(&mut self, surface: WlSurface) {
        self.idle.inhibitors.push(surface);
        self.follow_idle_inhibitors();
    }

    fn uninhibit(&mut self, surface: WlSurface) {
        self.idle
            .inhibitors
            .retain(|inhibitor| *inhibitor != surface);
        self.follow_idle_inhibitors();
    }
}

//
// Clipboard, middle-click paste and drag-and-drop
//

/// Selections from Wayland apps are offered to X11 apps too.
impl SelectionHandler for Slipstream {
    type SelectionUserData = crate::screenshot::Selection;

    fn new_selection(
        &mut self,
        ty: SelectionTarget,
        source: Option<SelectionSource>,
        _seat: Seat<Self>,
    ) {
        // A copy an app made is read for the clipboard history once the selection is in place.
        if ty == SelectionTarget::Clipboard
            && let Some(types) = source.as_ref().map(|source| source.mime_types())
        {
            self.loop_handle
                .insert_idle(move |state| state.clipboard_changed(types, false));
        }
        if let Some(xwm) = self.xwm.as_mut()
            && let Err(err) = xwm.new_selection(ty, source.map(|source| source.mime_types()))
        {
            tracing::warn!(?err, ?ty, "couldn't offer the selection to X11 apps");
        }
    }

    fn send_selection(
        &mut self,
        ty: SelectionTarget,
        mime_type: String,
        fd: OwnedFd,
        _seat: Seat<Self>,
        user_data: &crate::screenshot::Selection,
    ) {
        match user_data {
            crate::screenshot::Selection::Image(png) => {
                if mime_type == crate::screenshot::PNG {
                    crate::screenshot::send_image(png.clone(), fd);
                }
                return;
            }
            crate::screenshot::Selection::Text(text) => {
                if crate::history::TEXT_TYPES.contains(&mime_type.as_str()) {
                    let text = text.clone();
                    crate::screenshot::send_bytes(move || text.as_bytes().to_vec(), fd);
                }
                return;
            }
            crate::screenshot::Selection::X11 => {}
        }
        if let Some(xwm) = self.xwm.as_mut()
            && let Err(err) = xwm.send_selection(ty, mime_type, fd)
        {
            tracing::warn!(?err, "couldn't pass an X11 app's selection on");
        }
    }
}

impl DataDeviceHandler for Slipstream {
    fn data_device_state(&mut self) -> &mut DataDeviceState {
        &mut self.protocols.data_device_state
    }
}

impl PrimarySelectionHandler for Slipstream {
    fn primary_selection_state(&mut self) -> &mut PrimarySelectionState {
        &mut self.protocols.primary_selection_state
    }
}

impl DndGrabHandler for Slipstream {}
impl WaylandDndGrabHandler for Slipstream {
    fn dnd_requested<S: Source>(
        &mut self,
        source: S,
        _icon: Option<WlSurface>,
        seat: Seat<Self>,
        serial: Serial,
        type_: GrabType,
    ) {
        if self.lock.is_some() {
            source.cancel();
            return;
        }
        match type_ {
            GrabType::Pointer => {
                let Some(ptr) = seat.get_pointer() else {
                    source.cancel();
                    return;
                };
                // The drag takes over the press that started it.
                let Some(start_data) = ptr.grab_start_data() else {
                    source.cancel();
                    return;
                };
                let grab = DnDGrab::new_pointer(&self.display_handle, start_data, source, seat);
                ptr.set_grab(self, grab, serial, Focus::Keep);
            }
            // There is no touch input to drag with.
            GrabType::Touch => source.cancel(),
        }
    }
}

//
// Decorations
//

/// An app that asked over xdg-decoration to draw its own title bar, as Chrome and Electron apps
/// do, kept on its surface for `floating::wears_title_bar`.
#[derive(Default)]
struct DrawsItsOwn(std::cell::Cell<bool>);

/// Whether `surface` asked to draw its own title bar.
pub fn draws_its_own(surface: &WlSurface) -> bool {
    with_states(surface, |states| {
        states
            .data_map
            .get::<DrawsItsOwn>()
            .is_some_and(|asked| asked.0.get())
    })
}

/// Tiled windows get no title bars: clients are asked to leave decorations to Slipstream, which
/// draws the focus ring. (Without this, Qt apps draw their own fallback title bars.) GTK apps
/// ignore the request and keep their header bars. A floating window gets what it asked for
/// (`floating::configure_floating`).
impl XdgDecorationHandler for Slipstream {
    fn new_decoration(&mut self, toplevel: ToplevelSurface) {
        toplevel.with_pending_state(|state| {
            state.decoration_mode = Some(DecorationMode::ServerSide);
        });
    }

    fn request_mode(&mut self, toplevel: ToplevelSurface, mode: DecorationMode) {
        let own = mode == DecorationMode::ClientSide;
        let was = with_states(toplevel.wl_surface(), |states| {
            states.data_map.insert_if_missing(DrawsItsOwn::default);
            states
                .data_map
                .get::<DrawsItsOwn>()
                .is_some_and(|asked| asked.0.replace(own))
        });
        let floating = self.floats_on_screen(toplevel.wl_surface());
        toplevel.with_pending_state(|state| {
            state.decoration_mode = Some(if own && floating {
                DecorationMode::ClientSide
            } else {
                DecorationMode::ServerSide
            });
        });
        if toplevel.is_initial_configure_sent() {
            toplevel.send_pending_configure();
        }
        if was != own && floating {
            self.retile();
        }
    }

    fn unset_mode(&mut self, toplevel: ToplevelSurface) {
        XdgDecorationHandler::request_mode(self, toplevel, DecorationMode::ServerSide);
    }
}

/// An app that asked for a title bar from the desktop over KDE's protocol (Ghostty with
/// `window-decoration = server`), kept on its surface for `floating::wears_title_bar`.
#[derive(Default)]
struct KdeServerSide(std::cell::Cell<bool>);

/// Whether `surface` asked over KDE's protocol for the desktop to draw its title bar.
pub fn kde_server_side(surface: &WlSurface) -> bool {
    with_states(surface, |states| {
        states
            .data_map
            .get::<KdeServerSide>()
            .is_some_and(|asked| asked.0.get())
    })
}

/// KDE's older decoration protocol: whatever mode an app asks for it gets, and one that asks the
/// desktop to decorate it wears Slipstream's title bar while it floats, like an xdg-decoration
/// app. Tiled, it has none, as every tile.
impl KdeDecorationHandler for Slipstream {
    fn kde_decoration_state(&self) -> &KdeDecorationState {
        &self.protocols.kde_decoration_state
    }

    fn request_mode(
        &mut self,
        surface: &WlSurface,
        decoration: &OrgKdeKwinServerDecoration,
        mode: WEnum<KdeMode>,
    ) {
        let WEnum::Value(mode) = mode else {
            return;
        };
        decoration.mode(mode);
        self.set_kde_server_side(surface, mode == KdeMode::Server);
    }

    fn release(&mut self, _decoration: &OrgKdeKwinServerDecoration, surface: &WlSurface) {
        self.set_kde_server_side(surface, false);
    }
}

impl Slipstream {
    /// Notes what `surface` asked for, and makes room for a title bar or takes it away, but only
    /// when that changes something on screen: a floating window's answer changing. Asking again
    /// and again costs an app's own requests, never a retile each.
    fn set_kde_server_side(&mut self, surface: &WlSurface, on: bool) {
        let was = with_states(surface, |states| {
            states.data_map.insert_if_missing(KdeServerSide::default);
            states
                .data_map
                .get::<KdeServerSide>()
                .is_some_and(|asked| asked.0.replace(on))
        });
        if was != on && self.floats_on_screen(surface) {
            self.retile();
        }
    }

    /// Whether `surface` is a floating window's, on screen.
    fn floats_on_screen(&self, surface: &WlSurface) -> bool {
        self.space
            .elements()
            .find(|window| window.wl_surface().as_deref() == Some(surface))
            .is_some_and(|window| self.workspaces.is_floating(window))
    }
}

//
// Activation
//

/// Apps bringing a window forward: a link clicked in one app opening in a browser already
/// running, say. Whether it happens is `Slipstream::activation_requested`'s call.
impl XdgActivationHandler for Slipstream {
    fn activation_state(&mut self) -> &mut XdgActivationState {
        &mut self.protocols.xdg_activation_state
    }

    fn token_created(&mut self, _token: XdgActivationToken, data: XdgActivationTokenData) -> bool {
        // A token for a click or key press in the app you're in means a window may be on its
        // way because you asked. That key press, Enter on a file say, was no typing, so the
        // window may take the keyboard as it opens, unless you've typed again by then.
        if self.asked_in_focus(&data) {
            self.concentration.end();
            self.concentration.asked(std::time::Instant::now());
        }
        // Tokens nobody used are dropped once they're too old to be honoured anyway.
        self.protocols
            .xdg_activation_state
            .retain_tokens(|_, data| data.timestamp.elapsed().as_secs() < 120);
        true
    }

    fn request_activation(
        &mut self,
        token: XdgActivationToken,
        data: XdgActivationTokenData,
        surface: WlSurface,
    ) {
        self.protocols.xdg_activation_state.remove_token(&token);
        self.activation_requested(&data, &surface);
    }
}

//
// Wl Output & Xdg Output
//

impl OutputHandler for Slipstream {}

/// Needed by the cursor-shape protocol, which lets apps name a cursor from the theme rather than
/// drawing their own.
impl smithay::input::tablet::TabletSeatHandler for Slipstream {
    type ToolFocus = KeyboardFocus;
}

/// Portal dialogs (a file chooser for a sandboxed app) name the window they belong to.
impl smithay::wayland::xdg_foreign::XdgForeignHandler for Slipstream {
    fn xdg_foreign_state(&mut self) -> &mut smithay::wayland::xdg_foreign::XdgForeignState {
        &mut self.protocols.xdg_foreign_state
    }
}

impl FractionalScaleHandler for Slipstream {
    fn new_fractional_scale(&mut self, surface: WlSurface) {
        // The scale of the screen its window is on, once it has one; the focused screen, where a
        // new window opens, before that. `retile` keeps it up to date as windows move.
        let mut root = surface.clone();
        while let Some(parent) = smithay::wayland::compositor::get_parent(&root) {
            root = parent;
        }
        let window = self
            .space
            .elements()
            .find(|window| window.wl_surface().as_deref() == Some(&root))
            .cloned();
        let scale = window
            .and_then(|window| self.output_for_window(&window))
            .or_else(|| self.screens.focused_output())
            .or_else(|| self.space.outputs().next().cloned())
            .map(|output| output.current_scale().fractional_scale())
            .unwrap_or(1.0);
        with_states(&surface, |states| {
            with_fractional_scale(states, |fractional| fractional.set_preferred_scale(scale));
        });
    }
}

smithay::delegate_dispatch2!(Slipstream);
