//! Arranging windows with the pointer: dragging the gap between two tiles resizes them,
//! Super+drag swaps two windows, and a floating window is moved by Super+drag or its own title
//! bar, and resized by its own edges.
//!
//! Each is a pointer grab. While one is held no client has the pointer, so the press, the motion
//! and the release never reach an app. A grab always ends: on the release, on Esc, when the
//! screen locks and on a switch to another virtual terminal, so the pointer is never left caught.
//!
//! Smithay holds the pointer's lock while it calls a grab, so nothing here, nor anything it calls
//! on `Slipstream`, may ask the pointer for anything.

use smithay::{
    backend::input::InputTime,
    desktop::{Window, WindowSurfaceType},
    input::pointer::{
        AxisFrame, ButtonEvent, CursorIcon, Focus, GestureHoldBeginEvent, GestureHoldEndEvent,
        GesturePinchBeginEvent, GesturePinchEndEvent, GesturePinchUpdateEvent,
        GestureSwipeBeginEvent, GestureSwipeEndEvent, GestureSwipeUpdateEvent, GrabStartData,
        MotionEvent, PointerGrab, PointerInnerHandle, RelativeMotionEvent,
    },
    utils::{Logical, Point, SERIAL_COUNTER, Serial},
};

use smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel;

use crate::{
    Slipstream,
    floating::{TitleButton, title_button_at, title_buttons},
    focus::KeyboardFocus,
    input::BTN_LEFT,
    layout::{Divider, Rect},
    lift::Lift,
    state::min_size,
};

/// A drag under way.
#[derive(Debug)]
pub enum Drag {
    /// A gap on workspace `workspace`, whose split had ratio `from` when the drag began.
    Gap {
        workspace: usize,
        path: Vec<bool>,
        from: f32,
    },
    /// A window being dragged onto another tile: the one under the pointer, and whether Esc
    /// called it off.
    Swap {
        window: Window,
        over: Option<Window>,
        cancelled: bool,
    },
    /// A floating window being moved, from where it and the pointer started, and whether the
    /// pointer has gone far enough yet for it to be a move rather than a click.
    Move {
        window: Window,
        from: Point<i32, Logical>,
        pointer: Point<f64, Logical>,
        moving: bool,
    },
    /// A floating window being resized by `edges`, from its place and the pointer's at the start.
    Resize {
        window: Window,
        edges: xdg_toplevel::ResizeEdge,
        from: Rect,
        pointer: Point<f64, Logical>,
    },
}

/// The pointer's cursor over a divider: side by side, the gap moves left and right.
fn resize_cursor(divider: &Divider) -> CursorIcon {
    if divider.vertical {
        CursorIcon::ColResize
    } else {
        CursorIcon::RowResize
    }
}

/// A part of the frame Slipstream draws round a floating window that leaves its decorations to
/// it (`floating::wears_title_bar`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FramePart {
    /// The title bar: a press there moves the window.
    Title,
    /// A button at the title bar's right end.
    Button(TitleButton),
    /// Just outside an edge or a corner: a press there resizes the window by it.
    Edge(xdg_toplevel::ResizeEdge),
}

/// How far outside a framed window its edges can be taken hold of, in logical pixels.
const FRAME_EDGE: f64 = 6.0;
/// How soon a second press on a title bar makes a double click, in seconds.
const DOUBLE_CLICK: f64 = 0.4;
/// How far the pointer goes, in logical pixels, before a press on a title bar moves the window:
/// a click that wobbles a little is still a click, and a maximised window stays maximised.
const MOVE_AFTER: f64 = 4.0;

fn edge_cursor(edge: xdg_toplevel::ResizeEdge) -> CursorIcon {
    use xdg_toplevel::ResizeEdge::*;
    match edge {
        Top | Bottom => CursorIcon::NsResize,
        Left | Right => CursorIcon::EwResize,
        TopLeft | BottomRight => CursorIcon::NwseResize,
        _ => CursorIcon::NeswResize,
    }
}

impl Slipstream {
    /// The framed window whose title bar, button or edge is under `pos`, topmost first: a
    /// window in front covers the frames behind it, and a menu or an app's panel or launcher in
    /// front of them all covers every frame.
    pub fn frame_at(&self, pos: Point<f64, Logical>) -> Option<(Window, FramePart)> {
        use xdg_toplevel::ResizeEdge;
        if self.pointer_blocked()
            || self
                .layer_surface_under(pos, &crate::layers::FRONT)
                .is_some()
            || self.popup_at(pos)
        {
            return None;
        }
        for window in self.space.elements().rev() {
            if self.off_its_screen(window, pos) {
                continue;
            }
            let Some(rect) = self.drawn_rect(window) else {
                continue;
            };
            let (x, y, w, h) = (rect.x as f64, rect.y as f64, rect.w as f64, rect.h as f64);
            if pos.x >= x && pos.x < x + w && pos.y >= y && pos.y < y + h {
                return None;
            }
            let head = self.title_head(window) as f64;
            if head <= 0.0 {
                continue;
            }
            let top = y - head;
            if pos.x >= x && pos.x < x + w && pos.y >= top && pos.y < y {
                let buttons = title_buttons(window, rect.w);
                let part = title_button_at(buttons, x + w - pos.x)
                    .map_or(FramePart::Title, FramePart::Button);
                return Some((window.clone(), part));
            }
            let e = FRAME_EDGE;
            let near = pos.x >= x - e && pos.x < x + w + e && pos.y >= top - e && pos.y < y + h + e;
            if !near {
                continue;
            }
            let (left, right) = (pos.x < x, pos.x >= x + w);
            let (upper, lower) = (pos.y < top, pos.y >= y + h);
            let edge = match (left, right, upper, lower) {
                (true, _, true, _) => ResizeEdge::TopLeft,
                (_, true, true, _) => ResizeEdge::TopRight,
                (true, _, _, true) => ResizeEdge::BottomLeft,
                (_, true, _, true) => ResizeEdge::BottomRight,
                (true, ..) => ResizeEdge::Left,
                (_, true, ..) => ResizeEdge::Right,
                (_, _, true, _) => ResizeEdge::Top,
                _ => ResizeEdge::Bottom,
            };
            return Some((window.clone(), FramePart::Edge(edge)));
        }
        None
    }

    /// Whether one of a window's menus or other popups is under `pos`.
    fn popup_at(&self, pos: Point<f64, Logical>) -> bool {
        self.space.elements().any(|window| {
            self.space.element_location(window).is_some_and(|at| {
                let local = pos - (at - window.geometry().loc).to_f64();
                window
                    .surface_under(local, WindowSurfaceType::POPUP)
                    .is_some()
            })
        })
    }

    /// The gap under `pos` that the pointer can take hold of, with its workspace: only on the
    /// plain desktop, with nothing of Slipstream's own over it, and not while a window fills the
    /// screen or the tiling area, or gravity arranges the workspace.
    fn divider_at(&self, pos: Point<f64, Logical>) -> Option<(usize, Divider)> {
        if self.pointer_blocked() {
            return None;
        }
        let index = self.screen_at(pos)?;
        let workspace = self.screens.get(index)?.workspace;
        let ws = self.workspaces.get(workspace);
        if self.fullscreen_on(workspace) || ws.maximised.is_some() || ws.gravity.is_on() {
            return None;
        }
        let area = self.screen_area(index)?;
        ws.layout
            .dividers(area, &min_size)
            .into_iter()
            .find(|divider| divider.contains(pos.x, pos.y))
            .map(|divider| (workspace, divider))
    }

    /// The pointer moved to `pos` with no grab of its own: over a gap it shows the resize cursor.
    /// Whether it is over one, so no client gets the pointer there.
    pub fn hover_divider(&mut self, pos: Point<f64, Logical>) -> bool {
        if self.drag.is_some() {
            return true;
        }
        let over = self.divider_at(pos);
        if over.is_none()
            && let Some((_, part)) = self.frame_at(pos)
        {
            let icon = match part {
                FramePart::Edge(edge) => edge_cursor(edge),
                FramePart::Title | FramePart::Button(_) => CursorIcon::Default,
            };
            self.set_cursor_override(Some(icon));
            return true;
        }
        self.set_cursor_override(over.as_ref().map(|(_, divider)| resize_cursor(divider)));
        over.is_some()
    }

    /// Slipstream's own cursor in place of the one clients set, or `None` to give it back.
    pub fn set_cursor_override(&mut self, icon: Option<CursorIcon>) {
        if self.cursor_override != icon {
            tracing::info!("cursor {}", icon.map_or("from the app", |icon| icon.name()));
            self.cursor_override = icon;
        }
    }

    /// A left press at `pos`: on a gap it starts a resize, and with Super held on a tiled window
    /// it starts a swap. Whether the press was taken, in which case a grab now has the pointer
    /// (or, under gravity, a toast said why not) and no client is to get it.
    pub fn start_drag(
        &mut self,
        pos: Point<f64, Logical>,
        button: u32,
        serial: Serial,
        super_held: bool,
    ) -> bool {
        if button != BTN_LEFT || self.lock.is_some() {
            return false;
        }
        let pointer = self.seat.get_pointer().unwrap();
        if pointer.is_grabbed() {
            return false;
        }
        let start = GrabStartData {
            focus: None,
            button,
            location: pos,
        };
        if let Some((workspace, divider)) = self.divider_at(pos) {
            let Some(from) = self
                .workspaces
                .get(workspace)
                .layout
                .ratio_of(&divider.path)
            else {
                return false;
            };
            tracing::info!(vertical = divider.vertical, from, "dragging a gap");
            self.drag = Some(Drag::Gap {
                workspace,
                path: divider.path.clone(),
                from,
            });
            self.set_cursor_override(Some(resize_cursor(&divider)));
            pointer.set_grab(self, GapGrab { start, divider }, serial, Focus::Clear);
            return true;
        }
        // A floating window's title bar moves it, its buttons do what they show, and its edges
        // resize it.
        if let Some((window, part)) = self.frame_at(pos) {
            return match part {
                // A double click maximises it, or puts it back.
                FramePart::Title => {
                    let now = self.wall();
                    let double = self
                        .title_pressed
                        .take()
                        .is_some_and(|(pressed, at)| pressed == window && now - at < DOUBLE_CLICK);
                    if double {
                        self.toggle_floating_maximised(&window);
                        return true;
                    }
                    self.title_pressed = Some((window.clone(), now));
                    self.start_floating_move(window, pos, button, serial)
                }
                FramePart::Button(button) => {
                    match button {
                        TitleButton::Minimise => self.minimise(&window),
                        TitleButton::Maximise => self.toggle_floating_maximised(&window),
                        TitleButton::Close => self.close_window(&window),
                    }
                    true
                }
                FramePart::Edge(edge) => {
                    self.focus_window(&window);
                    self.start_floating_resize(window, edge, pos, button, serial)
                }
            };
        }
        if !super_held || self.pointer_blocked() {
            return false;
        }
        let Some((window, _)) = self.window_under(pos) else {
            return false;
        };
        if self.workspaces.is_floating(&window) {
            return self.start_floating_move(window, pos, button, serial);
        }
        if self.workspaces.find(&window).is_none() {
            return false;
        }
        if self.is_fullscreen(&window) {
            return false;
        }
        tracing::info!("dragging a window to swap it");
        self.focus_window(&window);
        self.drag = Some(Drag::Swap {
            window: window.clone(),
            over: None,
            cancelled: false,
        });
        self.set_cursor_override(Some(CursorIcon::Grabbing));
        pointer.set_grab(self, SwapGrab { start }, serial, Focus::Clear);
        true
    }

    /// Takes the pointer to move floating `window`, from `pos`. Whether it did.
    pub fn start_floating_move(
        &mut self,
        window: Window,
        pos: Point<f64, Logical>,
        button: u32,
        serial: Serial,
    ) -> bool {
        let Some(geo) = self.space.element_geometry(&window) else {
            return false;
        };
        let pointer = self.seat.get_pointer().unwrap();
        let start = GrabStartData {
            focus: None,
            button,
            location: pos,
        };
        tracing::info!("moving a floating window");
        self.focus_window(&window);
        self.drag = Some(Drag::Move {
            window,
            from: geo.loc,
            pointer: pos,
            moving: false,
        });
        self.set_cursor_override(Some(CursorIcon::Grabbing));
        pointer.set_grab(self, FloatGrab { start }, serial, Focus::Clear);
        true
    }

    /// Takes the pointer to resize floating `window` by `edges`, from `pos`. Whether it did.
    pub fn start_floating_resize(
        &mut self,
        window: Window,
        edges: xdg_toplevel::ResizeEdge,
        pos: Point<f64, Logical>,
        button: u32,
        serial: Serial,
    ) -> bool {
        let Some(from) = self.drawn_rect(&window) else {
            return false;
        };
        let pointer = self.seat.get_pointer().unwrap();
        let start = GrabStartData {
            focus: None,
            button,
            location: pos,
        };
        tracing::info!(?edges, "resizing a floating window");
        self.drag = Some(Drag::Resize {
            window,
            edges,
            from,
            pointer: pos,
        });
        pointer.set_grab(self, FloatGrab { start }, serial, Focus::Clear);
        true
    }

    /// The pointer is at `at` while a floating window is moved or resized.
    fn drag_floating(&mut self, at: Point<f64, Logical>) {
        let (window, place, pulled) = match &mut self.drag {
            Some(Drag::Move {
                window,
                from,
                pointer,
                moving,
            }) => {
                let delta = at - *pointer;
                *moving |= delta.x.hypot(delta.y) >= MOVE_AFTER;
                if !*moving {
                    return;
                }
                let place = (
                    from.x + delta.x.round() as i32,
                    from.y + delta.y.round() as i32,
                );
                (window.clone(), place, None)
            }
            Some(Drag::Resize {
                window,
                edges,
                from,
                pointer,
            }) => {
                use xdg_toplevel::ResizeEdge as Edge;
                let (dx, dy) = ((at.x - pointer.x) as i32, (at.y - pointer.y) as i32);
                let (min_w, min_h) = min_size(window);
                let (min_w, min_h) = (min_w.max(100), min_h.max(60));
                let left = matches!(edges, Edge::Left | Edge::TopLeft | Edge::BottomLeft);
                let right = matches!(edges, Edge::Right | Edge::TopRight | Edge::BottomRight);
                let top = matches!(edges, Edge::Top | Edge::TopLeft | Edge::TopRight);
                let bottom = matches!(edges, Edge::Bottom | Edge::BottomLeft | Edge::BottomRight);
                let w = if left {
                    (from.w - dx).max(min_w)
                } else if right {
                    (from.w + dx).max(min_w)
                } else {
                    from.w
                };
                let h = if top {
                    (from.h - dy).max(min_h)
                } else if bottom {
                    (from.h + dy).max(min_h)
                } else {
                    from.h
                };
                // Pulling a left or top edge moves the corner with it.
                let x = if left { from.x + from.w - w } else { from.x };
                let y = if top { from.y + from.h - h } else { from.y };
                (window.clone(), (x, y), Some(((w, h), (left, top))))
            }
            _ => return,
        };
        let Some(index) = self.workspaces.find(&window) else {
            return;
        };
        let Some(area) = self.area_for_workspace(index) else {
            return;
        };
        let floating = &mut self.workspaces.get_mut(index).floating;
        floating.move_to(&window, place, area);
        if let Some((size, held)) = pulled {
            floating.pull(&window, size, held);
        }
        self.drag_retile_due = true;
    }

    /// The gap being dragged, with the pointer `at` along its axis: its split takes that ratio
    /// in the tree now, and the tiles follow at the next frame.
    fn drag_gap(&mut self, workspace: usize, divider: &Divider, at: f64) {
        let ratio = divider.ratio_at(at);
        let layout = &mut self.workspaces.get_mut(workspace).layout;
        if layout.ratio_of(&divider.path) != Some(ratio) {
            layout.set_ratio(&divider.path, ratio);
            self.drag_retile_due = true;
        }
    }

    /// Before a frame is drawn: the tiles follow a dragged gap, so clients are configured at most
    /// once a frame however fast the pointer reports.
    pub fn retile_for_drag(&mut self) {
        if std::mem::take(&mut self.drag_retile_due) {
            self.retile();
        }
    }

    /// The window taken hold of at `from` is dragged over `pos`: the tile there on its workspace
    /// is the one it would swap with. Once the pointer has moved far enough to mean a drag, it
    /// lifts and follows the pointer; a press let go without moving leaves it as it was.
    fn drag_over(&mut self, from: Point<f64, Logical>, pos: Point<f64, Logical>) {
        let under = self.window_under(pos).map(|(window, _)| window);
        let Some(Drag::Swap { window, over, .. }) = &self.drag else {
            return;
        };
        let window = window.clone();
        let home = self.workspaces.find(&window);
        let target = under.filter(|other| *other != window && self.workspaces.find(other) == home);
        let mut changed = *over != target;
        if let Some(Drag::Swap { over, .. }) = &mut self.drag {
            *over = target;
        }
        let lifted = self.lift.as_ref().is_some_and(|lift| lift.window == window);
        if !lifted {
            if (pos.x - from.x).hypot(pos.y - from.y) < crate::lift::LIFT_AFTER {
                return;
            }
            let Some(home) = self.motion.target(&window) else {
                return;
            };
            let now = self.clock.tick();
            let reduced = self.motion.reduced_motion;
            self.lift = Some(Lift::new(window, (from.x, from.y), home, now, reduced));
            changed = true;
        }
        if let Some(lift) = &mut self.lift {
            lift.follow((pos.x, pos.y));
        }
        if changed {
            self.aim_lift();
        }
    }

    /// Shows where letting the dragged tile go would put every tile: the landing frame at its
    /// place, and the others drawn in theirs. Only the drawing changes; the layout waits for the
    /// drop. Called again after any retile during the drag, so it follows a layout that changes
    /// under it.
    pub fn aim_lift(&mut self) {
        let now = self.clock.tick();
        let Some(Drag::Swap {
            window,
            over,
            cancelled,
        }) = &self.drag
        else {
            return;
        };
        let Some(index) = self.workspaces.find(window) else {
            return;
        };
        let Some(area) = self.area_for_workspace(index) else {
            return;
        };
        let ws = self.workspaces.get(index);
        let moved = match over {
            Some(over) if !cancelled => {
                crate::lift::moved_by_swap(ws, window, over, area, &min_size)
            }
            _ => Vec::new(),
        };
        let motion = &self.motion;
        let places: Vec<(Window, [f64; 4])> = ws
            .layout
            .windows()
            .into_iter()
            .filter_map(|tile| {
                let to = match moved.iter().find(|(id, _)| *id == tile) {
                    Some((_, r)) => [r.x as f64, r.y as f64, r.w as f64, r.h as f64],
                    None => motion.target(&tile)?,
                };
                Some((tile, to))
            })
            .collect();
        if let Some(lift) = &mut self.lift {
            let shown = |id: &Window| Some((motion.frame(id, now)?.rect, motion.target(id)?));
            lift.aim(&places, shown, now);
        }
    }

    /// The dragged tile is let go, swapped or not, and the lift ends: each tile it had moved
    /// settles from where it is drawn into the place the layout now has for it, and the dragged
    /// one comes back down to its own size on the way, all by the usual window motion.
    fn settle_lift(&mut self) {
        let now = self.clock.tick();
        let Some(lift) = self.lift.take() else {
            return;
        };
        let dragged = lift.window.clone();
        let motion = &self.motion;
        let (from, scale) = lift.release(|id| Some(motion.frame(id, now)?.rect), now);
        for (id, rect) in from {
            let scale = (id == dragged).then_some(scale);
            self.motion
                .glide_from(&id, rect, scale, now, crate::lift::SETTLE);
        }
    }

    /// The dragged window was let go: over another tile, the two swap places, and the keyboard
    /// stays with the one dragged.
    fn drop_window(&mut self) {
        let Some(Drag::Swap {
            window,
            over: Some(over),
            cancelled: false,
        }) = self.drag.take()
        else {
            return;
        };
        let Some(workspace) = self.workspaces.find(&window) else {
            return;
        };
        if self.workspaces.get_mut(workspace).swap(&window, &over) {
            tracing::info!("swapped two tiles by dragging");
            self.retile();
        }
    }

    /// A grab has ended, however it ended: the tiles settle where the drag left them, and the
    /// cursor is the app's again.
    fn drag_ended(&mut self) {
        match self.drag.take() {
            Some(Drag::Gap {
                workspace, path, ..
            }) => {
                self.drag_retile_due = false;
                let ratio = self.workspaces.get(workspace).layout.ratio_of(&path);
                tracing::info!(?ratio, "gap drag ended");
                self.retile();
            }
            Some(Drag::Swap { .. }) => tracing::info!("window drag ended"),
            Some(Drag::Move { .. } | Drag::Resize { .. }) => {
                self.drag_retile_due = false;
                tracing::info!("floating window drag ended");
                self.retile();
            }
            None => {}
        }
        self.settle_lift();
        self.set_cursor_override(None);
    }

    /// Esc during a drag: a gap goes back to where it started, and a window stays where it was.
    pub fn cancel_drag(&mut self) {
        match &mut self.drag {
            Some(Drag::Gap {
                workspace,
                path,
                from,
            }) => {
                let (workspace, path, from) = (*workspace, path.clone(), *from);
                self.workspaces
                    .get_mut(workspace)
                    .layout
                    .set_ratio(&path, from);
            }
            Some(Drag::Swap { cancelled, .. }) => *cancelled = true,
            // A floating window stays where the drag has got it to.
            Some(Drag::Move { .. } | Drag::Resize { .. }) => {}
            None => return,
        }
        tracing::info!("drag called off");
        self.end_drag();
    }

    /// Ends a drag under way, if there is one: for Esc, a switch to another virtual terminal,
    /// and anything else that must leave the pointer free.
    pub fn end_drag(&mut self) {
        if self.drag.is_none() {
            return;
        }
        let pointer = self.seat.get_pointer().unwrap();
        pointer.unset_grab(self, SERIAL_COUNTER.next_serial(), InputTime::now());
        // Another grab had replaced it and already ended it, or nothing was holding it.
        if self.drag.is_some() {
            self.drag_ended();
        }
    }
}

/// Dragging the gap between two tiles.
struct GapGrab {
    start: GrabStartData<Slipstream>,
    divider: Divider,
}

/// Dragging a window onto another tile with Super held.
struct SwapGrab {
    start: GrabStartData<Slipstream>,
}

/// Moving or resizing a floating window.
struct FloatGrab {
    start: GrabStartData<Slipstream>,
}

/// Gives the pointer back once every button is up, after `released` has had its say.
fn on_button(
    grab: &mut dyn PointerGrab<Slipstream>,
    data: &mut Slipstream,
    handle: &mut PointerInnerHandle<'_, Slipstream>,
    event: &ButtonEvent,
    released: impl FnOnce(&mut Slipstream),
) {
    // With no focus, the button reaches no client; Smithay still counts it as held.
    handle.button(data, event);
    if handle.current_pressed().is_empty() {
        released(data);
        handle.unset_grab(grab, data, event.serial, event.time, true);
    }
}

macro_rules! pointer_grab {
    ($grab:ty, motion: $motion:expr, released: $released:expr) => {
        impl PointerGrab<Slipstream> for $grab {
            fn motion(
                &mut self,
                data: &mut Slipstream,
                handle: &mut PointerInnerHandle<'_, Slipstream>,
                _focus: Option<(KeyboardFocus, Point<f64, Logical>)>,
                event: &MotionEvent,
            ) {
                handle.motion(data, None, event);
                let motion: fn(&mut Self, &mut Slipstream, Point<f64, Logical>) = $motion;
                motion(self, data, event.location);
            }

            fn relative_motion(
                &mut self,
                data: &mut Slipstream,
                handle: &mut PointerInnerHandle<'_, Slipstream>,
                _focus: Option<(KeyboardFocus, Point<f64, Logical>)>,
                event: &RelativeMotionEvent,
            ) {
                handle.relative_motion(data, None, event);
            }

            fn button(
                &mut self,
                data: &mut Slipstream,
                handle: &mut PointerInnerHandle<'_, Slipstream>,
                event: &ButtonEvent,
            ) {
                let released: fn(&mut Slipstream) = $released;
                on_button(self, data, handle, event, released);
            }

            // The wheel is swallowed: no client has the pointer while it's held.
            fn axis(
                &mut self,
                _data: &mut Slipstream,
                _handle: &mut PointerInnerHandle<'_, Slipstream>,
                _details: AxisFrame,
            ) {
            }

            fn frame(
                &mut self,
                data: &mut Slipstream,
                handle: &mut PointerInnerHandle<'_, Slipstream>,
            ) {
                handle.frame(data);
            }

            fn gesture_swipe_begin(
                &mut self,
                _data: &mut Slipstream,
                _handle: &mut PointerInnerHandle<'_, Slipstream>,
                _event: &GestureSwipeBeginEvent,
            ) {
            }

            fn gesture_swipe_update(
                &mut self,
                _data: &mut Slipstream,
                _handle: &mut PointerInnerHandle<'_, Slipstream>,
                _event: &GestureSwipeUpdateEvent,
            ) {
            }

            fn gesture_swipe_end(
                &mut self,
                _data: &mut Slipstream,
                _handle: &mut PointerInnerHandle<'_, Slipstream>,
                _event: &GestureSwipeEndEvent,
            ) {
            }

            fn gesture_pinch_begin(
                &mut self,
                _data: &mut Slipstream,
                _handle: &mut PointerInnerHandle<'_, Slipstream>,
                _event: &GesturePinchBeginEvent,
            ) {
            }

            fn gesture_pinch_update(
                &mut self,
                _data: &mut Slipstream,
                _handle: &mut PointerInnerHandle<'_, Slipstream>,
                _event: &GesturePinchUpdateEvent,
            ) {
            }

            fn gesture_pinch_end(
                &mut self,
                _data: &mut Slipstream,
                _handle: &mut PointerInnerHandle<'_, Slipstream>,
                _event: &GesturePinchEndEvent,
            ) {
            }

            fn gesture_hold_begin(
                &mut self,
                _data: &mut Slipstream,
                _handle: &mut PointerInnerHandle<'_, Slipstream>,
                _event: &GestureHoldBeginEvent,
            ) {
            }

            fn gesture_hold_end(
                &mut self,
                _data: &mut Slipstream,
                _handle: &mut PointerInnerHandle<'_, Slipstream>,
                _event: &GestureHoldEndEvent,
            ) {
            }

            fn start_data(&self) -> &GrabStartData<Slipstream> {
                &self.start
            }

            fn unset(&mut self, data: &mut Slipstream) {
                data.drag_ended();
            }
        }
    };
}

pointer_grab!(
    GapGrab,
    motion: |grab, data, at| {
        let Some(Drag::Gap { workspace, .. }) = data.drag else {
            return;
        };
        let along = if grab.divider.vertical { at.x } else { at.y };
        data.drag_gap(workspace, &grab.divider, along);
    },
    released: |_| {}
);

pointer_grab!(
    SwapGrab,
    motion: |grab, data, at| data.drag_over(grab.start.location, at),
    released: |data| data.drop_window()
);

pointer_grab!(
    FloatGrab,
    motion: |_, data, at| data.drag_floating(at),
    released: |_| {}
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{self, Rect};

    #[test]
    fn a_drag_snaps_near_thirds() {
        let divider = Divider {
            strip: Rect {
                x: 495,
                y: layout::OUTER_GAP,
                w: 10,
                h: 600 - 2 * layout::OUTER_GAP,
            },
            vertical: true,
            split: Rect {
                x: 0,
                y: 0,
                w: 900,
                h: 600,
            },
            path: Vec::new(),
            min: (0, 0),
        };
        assert_eq!(divider.ratio_at(310.0), 1.0 / 3.0, "within 0.02 of a third");
        assert_eq!(divider.ratio_at(590.0), 2.0 / 3.0);
        assert_eq!(divider.ratio_at(455.0), 0.5);
        assert!(
            (divider.ratio_at(360.0) - 0.4).abs() < 1e-6,
            "0.4 is left alone"
        );
        assert_eq!(divider.ratio_at(-50.0), layout::MIN_RATIO);
        assert_eq!(divider.ratio_at(2000.0), layout::MAX_RATIO);
    }
}
