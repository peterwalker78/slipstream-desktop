//! Floating windows: the ones that sit above a workspace's tiling rather than in it.
//!
//! A new window floats when it has a parent (a dialog) or its height is fixed (a splash screen, a
//! picture-in-picture player). A dialog opens centred over its parent; anything else keeps the
//! size it asked for and opens centred in the tiling area. Floating windows are always above the
//! tiled ones on their workspace, with children above their parents. Each keeps its place as a
//! fraction of the tiling area, so a screen that changes size, or a workspace moved to another
//! screen, keeps it in the same part of the screen.
//!
//! Generic over the window type so it's unit-tested without Wayland.

use smithay::{
    desktop::Window,
    reexports::wayland_protocols::xdg::{
        decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode as DecorationMode,
        shell::server::xdg_toplevel,
    },
    wayland::{compositor::with_states, shell::xdg::SurfaceCachedState},
};

use crate::{
    layout::{Direction, Rect},
    state::{
        Slipstream, is_child_of, logged_app, min_size, window_app_id, window_title, with_shadow,
    },
};

/// How far Super+Alt+arrow moves a floating window, in logical pixels.
pub const MOVE_STEP: i32 = 50;
/// How far a window moves off its tile when it's floated, so it's seen to come loose.
pub const LOOSEN: i32 = 50;
/// The least a floated tile shrinks to, so a small one stays a window.
const LOOSEN_MIN: i32 = 120;

/// Where a window floated from tile `rect` goes, and its size: loosened off the tile, with its
/// title bar `head` high inside where the tile was, so a full-height tile doesn't float off the
/// bottom of the screen.
pub fn loosened(rect: Rect, head: i32) -> ((i32, i32), (i32, i32)) {
    (
        (rect.x + LOOSEN, rect.y + LOOSEN + head),
        (
            (rect.w - LOOSEN).max(LOOSEN_MIN),
            (rect.h - LOOSEN - head).max(LOOSEN_MIN),
        ),
    )
}
/// How far down and right a new window opens from one already where it would have gone, so
/// windows opened one after another on a floating workspace don't hide each other.
pub const CASCADE: i32 = 32;

/// Where a maximised floating window was, as a fraction of the area, and the size it was.
type Unmaximised = ((f64, f64), (i32, i32));

/// One floating window.
#[derive(Debug, Clone, PartialEq)]
pub struct Float<T> {
    pub window: T,
    /// The top-left corner, as a fraction of the tiling area's width and height from its corner.
    pub at: (f64, f64),
    /// A size asked for by the keys, until the window is floated again; its own size otherwise.
    pub asked: Option<(i32, i32)>,
    /// Maximised: where it was and the size it was asked for before, to go back to.
    pub before: Option<Unmaximised>,
    /// Resized by the pointer: whether its right and its bottom edge stay where they are, being
    /// opposite the edges pulled. Until it's moved or sized some other way.
    pub held: Option<(bool, bool)>,
}

/// Where a window `own` big goes while it catches up with `asked`, the place and size it's being
/// pulled to: at the size it last drew, with the edges that aren't being pulled where they are
/// (`held`: the right, the bottom). It's never stretched or squashed under the pointer, and
/// pulling its left edge doesn't shake its right one.
pub fn catching_up(asked: Rect, own: (i32, i32), (right, bottom): (bool, bool)) -> Rect {
    let (w, h) = own;
    if w <= 0 || h <= 0 {
        return asked;
    }
    Rect {
        x: if right {
            asked.x + asked.w - w
        } else {
            asked.x
        },
        y: if bottom {
            asked.y + asked.h - h
        } else {
            asked.y
        },
        w,
        h,
    }
}

/// A workspace's floating windows, back to front.
#[derive(Debug, Clone)]
pub struct Floating<T> {
    list: Vec<Float<T>>,
}

impl<T> Default for Floating<T> {
    fn default() -> Self {
        Self { list: Vec::new() }
    }
}

/// Where a `size` window goes centred in `area`, keeping its top left corner in the area when it
/// is bigger, so its title bar can be reached.
pub fn centred(area: Rect, (w, h): (i32, i32)) -> (i32, i32) {
    (
        area.x + ((area.w - w) / 2).max(0),
        area.y + ((area.h - h) / 2).max(0),
    )
}

/// The part of `area` a window may take as it opens or is maximised: inside `gap`, with room for a
/// title bar `head` high above it.
pub fn room(area: Rect, gap: i32, head: i32) -> Rect {
    Rect {
        x: area.x + gap,
        y: area.y + gap + head,
        w: (area.w - 2 * gap).max(1),
        h: (area.h - 2 * gap - head).max(1),
    }
}

/// The size a new window that wants `size` opens at: its own where it fits in `room`, and no
/// bigger than that where it doesn't, unless its minimum size `min` is.
pub fn fitted(room: Rect, (w, h): (i32, i32), min: (i32, i32)) -> (i32, i32) {
    (w.min(room.w.max(min.0)), h.min(room.h.max(min.1)))
}

/// `rect` moved inside `area`, preferring its top left corner where it doesn't fit.
pub fn clamped(area: Rect, rect: Rect) -> Rect {
    let x = rect.x.min(area.x + area.w - rect.w).max(area.x);
    let y = rect.y.min(area.y + area.h - rect.h).max(area.y);
    Rect { x, y, ..rect }
}

/// How much of a floating window stays on screen when it's dragged over an edge, across and
/// down, so there is always enough of it, title bar included, to take hold of and bring back.
pub const KEEP: i32 = 96;

/// `rect` (a window and the title bar on top of it, together) moved only as far as it must to
/// stay within reach in `area`: it may hang over the left, right and bottom edges, keeping `KEEP`
/// of its width and its top `KEEP / 2` on screen, but its top edge, where it's taken hold of,
/// never goes above the area.
pub fn reachable(area: Rect, rect: Rect) -> Rect {
    let keep = KEEP.min(rect.w);
    let x = rect
        .x
        .min(area.x + area.w - keep)
        .max(area.x + keep - rect.w);
    let y = rect
        .y
        .min(area.y + area.h - (KEEP / 2).min(rect.h))
        .max(area.y);
    Rect { x, y, ..rect }
}

/// `float` fills `area` inside `gap`, with room for a title bar `head` high above it.
fn fill<T>(float: &mut Float<T>, area: Rect, gap: i32, head: i32) {
    let room = room(area, gap, head);
    float.at = fraction(area, (room.x, room.y));
    float.asked = Some((room.w, room.h));
    float.held = None;
}

/// The smallest rectangle holding both.
fn union(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    Rect {
        x,
        y,
        w: (a.x + a.w).max(b.x + b.w) - x,
        h: (a.y + a.h).max(b.y + b.h) - y,
    }
}

fn fraction(area: Rect, (x, y): (i32, i32)) -> (f64, f64) {
    (
        (x - area.x) as f64 / area.w.max(1) as f64,
        (y - area.y) as f64 / area.h.max(1) as f64,
    )
}

impl<T: Clone + PartialEq> Floating<T> {
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn contains(&self, window: &T) -> bool {
        self.list.iter().any(|float| float.window == *window)
    }

    /// The windows, back to front.
    pub fn windows(&self) -> Vec<T> {
        self.list.iter().map(|float| float.window.clone()).collect()
    }

    /// The front-most window.
    pub fn top(&self) -> Option<T> {
        self.list.last().map(|float| float.window.clone())
    }

    pub fn get(&self, window: &T) -> Option<&Float<T>> {
        self.list.iter().find(|float| float.window == *window)
    }

    /// A new floating window `size` big, in front: centred over `over` (its parent, where it's
    /// drawn) when given, otherwise in `area`, and kept inside `area` either way.
    pub fn add(&mut self, window: T, size: (i32, i32), over: Option<Rect>, area: Rect) {
        let (x, y) = match over {
            Some(parent) => (
                parent.x + (parent.w - size.0) / 2,
                parent.y + (parent.h - size.1) / 2,
            ),
            None => self.cascaded(centred(area, size), area, &window),
        };
        self.add_at(window, (x, y), size, area);
    }

    /// A new floating window as `add` places it, or one too big for `room` (`fitted`) asked to be
    /// smaller and centred there.
    pub fn add_fitted(
        &mut self,
        window: T,
        size: (i32, i32),
        min: (i32, i32),
        over: Option<Rect>,
        area: Rect,
        room: Rect,
    ) {
        let fit = fitted(room, size, min);
        if fit == size {
            self.add(window, size, over, area);
        } else {
            self.add_at(window.clone(), centred(room, fit), fit, area);
            self.ask(&window, fit);
        }
    }

    /// `at`, or down and right of it by `CASCADE` as many times as there's a window other than
    /// `window` there already.
    pub fn cascaded(&self, (mut x, mut y): (i32, i32), area: Rect, window: &T) -> (i32, i32) {
        let corners: Vec<(i32, i32)> = self
            .list
            .iter()
            .filter(|float| float.window != *window)
            .map(|float| {
                (
                    area.x + (float.at.0 * area.w as f64).round() as i32,
                    area.y + (float.at.1 * area.h as f64).round() as i32,
                )
            })
            .collect();
        for _ in 0..corners.len() {
            let taken = corners
                .iter()
                .any(|&(cx, cy)| (cx - x).abs() < CASCADE / 2 && (cy - y).abs() < CASCADE / 2);
            if !taken {
                break;
            }
            x += CASCADE;
            y += CASCADE;
        }
        (x, y)
    }

    /// A floating window in front with its top left corner at `at`, kept inside `area`.
    pub fn add_at(&mut self, window: T, at: (i32, i32), size: (i32, i32), area: Rect) {
        let rect = clamped(
            area,
            Rect {
                x: at.0,
                y: at.1,
                w: size.0,
                h: size.1,
            },
        );
        self.list.retain(|float| float.window != window);
        self.list.push(Float {
            window,
            at: fraction(area, (rect.x, rect.y)),
            asked: None,
            before: None,
            held: None,
        });
    }

    /// Replaces the entry for `float`'s window, keeping its place in the stack.
    pub fn update(&mut self, float: Float<T>) {
        if let Some(kept) = self
            .list
            .iter_mut()
            .find(|kept| kept.window == float.window)
        {
            *kept = float;
        }
    }

    /// Puts back a window taken off another workspace, keeping its place.
    pub fn put(&mut self, float: Float<T>) {
        self.list.retain(|kept| kept.window != float.window);
        self.list.push(float);
    }

    pub fn remove(&mut self, window: &T) -> Option<Float<T>> {
        let index = self.list.iter().position(|float| float.window == *window)?;
        Some(self.list.remove(index))
    }

    /// `window` to the front, and then any of its children in front of it, so a dialog is never
    /// lost behind the window it belongs to.
    pub fn raise(&mut self, window: &T, is_child_of: impl Fn(&T, &T) -> bool) {
        let Some(float) = self.remove(window) else {
            return;
        };
        self.list.push(float);
        let mut parents = vec![window.clone()];
        let mut index = 0;
        while index < self.list.len() - 1 {
            let child = &self.list[index].window;
            if parents.iter().any(|parent| is_child_of(child, parent)) {
                let float = self.list.remove(index);
                parents.push(float.window.clone());
                self.list.push(float);
            } else {
                index += 1;
            }
        }
    }

    /// Where each window is in `area`, back to front, at the size `size_of` says it is (or the
    /// size the keys asked for), kept inside `area`.
    pub fn rects(&self, area: Rect, size_of: &dyn Fn(&T) -> (i32, i32)) -> Vec<(T, Rect)> {
        self.rects_headed(area, size_of, &|_| 0)
    }

    /// As `rects`, with room kept above each window for the title bar Slipstream draws on it,
    /// `head_of` high. A window may hang over the edges of `area` where it was dragged, but
    /// always stays within reach (`reachable`), its title bar on screen.
    pub fn rects_headed(
        &self,
        area: Rect,
        size_of: &dyn Fn(&T) -> (i32, i32),
        head_of: &dyn Fn(&T) -> i32,
    ) -> Vec<(T, Rect)> {
        self.list
            .iter()
            .map(|float| {
                let (w, h) = float.asked.unwrap_or_else(|| size_of(&float.window));
                let head = head_of(&float.window);
                let rect = Rect {
                    x: area.x + (float.at.0 * area.w as f64).round() as i32,
                    y: area.y + (float.at.1 * area.h as f64).round() as i32 - head,
                    w: w.max(1),
                    h: h.max(1) + head,
                };
                let framed = reachable(area, rect);
                let inside = Rect {
                    y: framed.y + head,
                    h: framed.h - head,
                    ..framed
                };
                (float.window.clone(), inside)
            })
            .collect()
    }

    /// Moves `window` by `(dx, dy)` inside `area`, `size` being how big it is. One already
    /// dragged over an edge isn't pulled back in, nor pushed further out.
    pub fn move_by(&mut self, window: &T, (dx, dy): (i32, i32), size: (i32, i32), area: Rect) {
        let Some(float) = self.list.iter_mut().find(|float| float.window == *window) else {
            return;
        };
        let x = area.x + (float.at.0 * area.w as f64).round() as i32;
        let y = area.y + (float.at.1 * area.h as f64).round() as i32;
        let now = Rect {
            x,
            y,
            w: size.0,
            h: size.1,
        };
        let rect = clamped(
            union(area, now),
            Rect {
                x: x + dx,
                y: y + dy,
                ..now
            },
        );
        float.at = fraction(area, (rect.x, rect.y));
        float.held = None;
    }

    /// Moves `window`'s top left corner to `at`, as a pointer drag does. Where it's drawn is kept
    /// within reach (`reachable`), so it may hang over an edge.
    pub fn move_to(&mut self, window: &T, at: (i32, i32), area: Rect) {
        if let Some(float) = self.list.iter_mut().find(|float| float.window == *window) {
            float.at = fraction(area, at);
            // Dragged, a maximised window is just where it's put now.
            float.before = None;
            float.held = None;
        }
    }

    /// `window`, `size` now, fills `area` inside `gap`, with room for a title bar `head` high
    /// above it, or goes back to where it was and the size it was. Whether it's maximised now.
    /// The size is asked for on the way back even if it was the window's own choice: left to
    /// choose, the window would keep the maximised size.
    pub fn toggle_maximised(
        &mut self,
        window: &T,
        size: (i32, i32),
        area: Rect,
        gap: i32,
        head: i32,
    ) -> bool {
        let Some(float) = self.list.iter_mut().find(|float| float.window == *window) else {
            return false;
        };
        if let Some((at, size)) = float.before.take() {
            float.at = at;
            float.asked = Some(size);
            float.held = None;
            return false;
        }
        float.before = Some((float.at, float.asked.unwrap_or(size)));
        fill(float, area, gap, head);
        true
    }

    /// Every maximised window fills `area` as it is now, inside `gap`, with room for its title
    /// bar (`head_of`): the area changes as windows go into the rain and come out, and a
    /// workspace moves between screens.
    pub fn refill(&mut self, area: Rect, gap: i32, head_of: &dyn Fn(&T) -> i32) {
        for float in self.list.iter_mut().filter(|float| float.before.is_some()) {
            let head = head_of(&float.window);
            fill(float, area, gap, head);
        }
    }

    /// Whether `window` is maximised.
    pub fn is_maximised(&self, window: &T) -> bool {
        self.get(window).is_some_and(|float| float.before.is_some())
    }

    /// Asks `window` for `size`.
    pub fn ask(&mut self, window: &T, size: (i32, i32)) {
        if let Some(float) = self.list.iter_mut().find(|float| float.window == *window) {
            float.asked = Some(size);
            float.held = None;
        }
    }

    /// Asks `window` for `size` as the pointer pulls its edges, its right and bottom ones `held`
    /// where they are or not.
    pub fn pull(&mut self, window: &T, size: (i32, i32), held: (bool, bool)) {
        self.ask(window, size);
        if let Some(float) = self.list.iter_mut().find(|float| float.window == *window) {
            float.held = Some(held);
        }
    }

    /// The floating window to focus from `from` going `direction`: the nearest by its centre along
    /// that way.
    pub fn neighbour(
        &self,
        from: &T,
        direction: Direction,
        area: Rect,
        size_of: &dyn Fn(&T) -> (i32, i32),
    ) -> Option<T> {
        let rects = self.rects(area, size_of);
        let centre = |rect: &Rect| {
            (
                rect.x as f64 + rect.w as f64 / 2.0,
                rect.y as f64 + rect.h as f64 / 2.0,
            )
        };
        let (_, from_rect) = rects.iter().find(|(window, _)| window == from)?;
        let (fx, fy) = centre(from_rect);
        rects
            .iter()
            .filter(|(window, _)| window != from)
            .filter_map(|(window, rect)| {
                let (x, y) = centre(rect);
                let distance = match direction {
                    Direction::Left => fx - x,
                    Direction::Right => x - fx,
                    Direction::Up => fy - y,
                    Direction::Down => y - fy,
                };
                (distance > 0.0).then_some((window, distance))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(window, _)| window.clone())
    }
}

// The desktop's side of it: which windows float, and what the keys, the pointer and the
// compositor's own bookkeeping do with them.

/// The largest size a window's client will draw at, 0 where it sets none.
fn max_size(window: &Window) -> (i32, i32) {
    if let Some(surface) = window.x11_surface() {
        return surface.max_size().map_or((0, 0), |size| (size.w, size.h));
    }
    window.toplevel().map_or((0, 0), |toplevel| {
        with_states(toplevel.wl_surface(), |states| {
            let size = states
                .cached_state
                .get::<SurfaceCachedState>()
                .current()
                .max_size;
            (size.w, size.h)
        })
    })
}

/// Whether a new window opens floating: one with a parent (a dialog), an X11 window that says it
/// is a dialog, a palette, a toolbar or a splash screen, or is modal, or one whose height is
/// fixed (a splash screen). Firefox's picture-in-picture player floats too.
pub fn opens_floating(window: &Window) -> bool {
    let picture_in_picture = window_app_id(window).is_some_and(|id| id.ends_with("firefox"))
        && window_title(window) == "Picture-in-Picture";
    if picture_in_picture || is_dialog(window) {
        return true;
    }
    let (min, max) = (min_size(window).1, max_size(window).1);
    min > 0 && min == max
}

/// Whether `window` is a dialog or the like: it has a parent, or is an X11 window that says so.
fn is_dialog(window: &Window) -> bool {
    let has_parent = match (window.toplevel(), window.x11_surface()) {
        (Some(toplevel), _) => toplevel.parent().is_some(),
        (None, Some(surface)) => surface.is_transient_for().is_some(),
        _ => false,
    };
    has_parent
        || window.x11_surface().is_some_and(|surface| {
            use smithay::xwayland::xwm::WmWindowType::*;
            surface.is_modal()
                || matches!(
                    surface.window_type(),
                    // A dock reaches here only when it sits along no screen's edge.
                    Some(Dialog | Utility | Toolbar | Splash | Dock)
                )
        })
}

/// The title bar Slipstream draws on a floating window that leaves its decorations to it, in
/// logical pixels high.
pub const TITLE_H: i32 = 30;

/// A button on that title bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TitleButton {
    Minimise,
    /// Or puts it back, once it's maximised.
    Maximise,
    Close,
}

/// The title a bar keeps clear of its buttons, to be read and dragged by, in logical pixels.
const TITLE_CLEAR: i32 = 60;

/// The buttons on `window`'s title bar, `width` logical pixels wide, left to right up to its right
/// end. A dialog goes with the window it belongs to, so it only closes; a window that can't
/// change size isn't maximised; and one too narrow for them all keeps the one it can't do without.
pub fn title_buttons(window: &Window, width: i32) -> &'static [TitleButton] {
    let (min, max) = (min_size(window), max_size(window));
    let fixed = (min.0 > 0 && min.0 == max.0) || (min.1 > 0 && min.1 == max.1);
    buttons_for(is_dialog(window), fixed, width)
}

fn buttons_for(dialog: bool, fixed: bool, width: i32) -> &'static [TitleButton] {
    use TitleButton::*;
    let all: &[TitleButton] = match (dialog, fixed) {
        (true, _) => &[Close],
        (_, true) => &[Minimise, Close],
        _ => &[Minimise, Maximise, Close],
    };
    if width < all.len() as i32 * TITLE_H + TITLE_CLEAR {
        &[Close]
    } else {
        all
    }
}

/// Which of `buttons` is `from_right` in from a title bar's right end, in logical pixels.
pub fn title_button_at(buttons: &[TitleButton], from_right: f64) -> Option<TitleButton> {
    if from_right < 0.0 {
        return None;
    }
    let along = (from_right / TITLE_H as f64) as usize;
    buttons.iter().rev().nth(along).copied()
}

/// Whether a floating window wears Slipstream's title bar: one whose app left its decorations to
/// Slipstream (a Wayland app that took up the offer, an X11 one that didn't turn them off), and
/// that isn't a splash screen, a dock or a picture-in-picture player. GTK apps draw their own
/// header bars and never ask, and Chrome and Electron apps ask to draw theirs, so none of them
/// gets a second one.
pub fn wears_title_bar(window: &Window) -> bool {
    if let Some(toplevel) = window.toplevel() {
        let left_to_us = toplevel.with_committed_state(|state| {
            state.and_then(|state| state.decoration_mode) == Some(DecorationMode::ServerSide)
        }) && !crate::handlers::draws_its_own(toplevel.wl_surface())
            // Or over KDE's protocol, as Ghostty asks.
            || crate::handlers::kde_server_side(toplevel.wl_surface());
        // Only then is its name looked at, which this asks on every frame it floats.
        let picture_in_picture = || {
            window_app_id(window).is_some_and(|id| id.ends_with("firefox"))
                && window_title(window) == "Picture-in-Picture"
        };
        return left_to_us && !picture_in_picture();
    }
    if let Some(surface) = window.x11_surface() {
        use smithay::xwayland::xwm::WmWindowType::*;
        return !surface.is_decorated()
            && !surface.is_override_redirect()
            && matches!(
                surface.window_type(),
                None | Some(Normal | Dialog | Utility)
            );
    }
    false
}

/// A window's own size, as it last drew itself.
pub fn own_size(window: &Window) -> (i32, i32) {
    let size = window.geometry().size;
    (size.w, size.h)
}

/// Tells a floating window where it is: no tiled edges and not fullscreen, at `asked` if the keys
/// set a size, otherwise at whatever size it chooses. X11 windows are told their place as well.
/// It's told whether it's `maximised` too, so its own button offers the way back, and an app that
/// draws its own title bar is told to go ahead.
pub fn configure_floating(window: &Window, asked: Option<(i32, i32)>, rect: Rect, maximised: bool) {
    if let Some(toplevel) = window.toplevel() {
        let own = crate::handlers::draws_its_own(toplevel.wl_surface());
        toplevel.with_pending_state(|state| {
            if own && state.decoration_mode.is_some() {
                state.decoration_mode = Some(DecorationMode::ClientSide);
            }
            if let Some((w, h)) = asked {
                state.size = Some((w, h).into());
            }
            for edge in [
                xdg_toplevel::State::TiledLeft,
                xdg_toplevel::State::TiledRight,
                xdg_toplevel::State::TiledTop,
                xdg_toplevel::State::TiledBottom,
                xdg_toplevel::State::Fullscreen,
            ] {
                state.states.unset(edge);
            }
            if maximised {
                state.states.set(xdg_toplevel::State::Maximized);
            } else {
                state.states.unset(xdg_toplevel::State::Maximized);
            }
        });
        if toplevel.is_initial_configure_sent() {
            toplevel.send_pending_configure();
        }
    } else if let Some(surface) = window.x11_surface() {
        if surface.is_maximized() != maximised {
            let _ = surface.set_maximized(maximised);
        }
        // One size at a time: an app that can say when it has drawn the last one isn't sent
        // another until then, so a slow one keeps up with the pointer rather than falling behind.
        let _ = surface.configure_with_sync(with_shadow(rect, surface.frame_extents()), None);
    }
}

impl Slipstream {
    /// Where `window` is drawn in the space, if it is.
    pub(crate) fn drawn_rect(&self, window: &Window) -> Option<Rect> {
        let geo = self.space.element_geometry(window)?;
        Some(Rect {
            x: geo.loc.x,
            y: geo.loc.y,
            w: geo.size.w,
            h: geo.size.h,
        })
    }

    /// A new window that floats: on its parent's workspace, centred over its parent, or on the
    /// workspace on screen, centred there.
    pub fn add_floating(&mut self, window: Window) {
        let parent = self
            .workspaces
            .all_windows()
            .into_iter()
            .find(|candidate| is_child_of(&window, candidate));
        let workspace = parent
            .as_ref()
            .and_then(|parent| self.workspaces.find(parent))
            .unwrap_or_else(|| self.active_workspace());
        let Some(area) = self.area_for_workspace(workspace) else {
            return;
        };
        let over = parent.as_ref().and_then(|parent| self.drawn_rect(parent));
        let (w, h) = own_size(&window);
        let sized = w > 0 && h > 0;
        let size = if sized { (w, h) } else { (640, 480) };
        let room = self.floating_room(&window, workspace, area);
        self.workspaces.get_mut(workspace).floating.add_fitted(
            window.clone(),
            size,
            min_size(&window),
            over,
            area,
            room,
        );
        // Many toolkits map before they know their size: it's centred again when it does.
        if !sized {
            self.centre_when_sized
                .push((window.clone(), parent.clone()));
        }
        self.retile();
        // An ordinary window waits behind one filling the screen, as it does on a tiled
        // workspace (`add_window`): a game or a video isn't interrupted.
        let behind = !opens_floating(&window) && self.fullscreen_on(workspace);
        if !behind && self.may_take_keyboard(&window, None) {
            self.focus_window(&window);
        } else {
            self.next_in_line(&window);
        }
        tracing::info!(
            workspace = workspace + 1,
            app = logged_app(&window),
            dialog = parent.is_some(),
            "new window floating"
        );
    }

    /// The room there is for `window` to open floating on workspace `index`, in its `area`.
    pub fn floating_room(&self, window: &Window, index: usize, area: Rect) -> Rect {
        let gap = self.workspaces.get(index).layout.outer_gap;
        room(area, gap, self.head_if_floating(window))
    }

    /// A floating window that opened before it knew its size has one now: it's centred with it,
    /// over its parent or in its area, as it would have been.
    pub fn centre_now_sized(&mut self, window: &Window) {
        let Some(at) = self
            .centre_when_sized
            .iter()
            .position(|(waiting, _)| waiting == window)
        else {
            return;
        };
        let size = own_size(window);
        if size.0 <= 0 || size.1 <= 0 {
            return;
        }
        let (_, parent) = self.centre_when_sized.remove(at);
        let Some(index) = self.workspaces.find(window) else {
            return;
        };
        let Some(area) = self.area_for_workspace(index) else {
            return;
        };
        let over = parent.and_then(|parent| self.drawn_rect(&parent));
        let room = self.floating_room(window, index, area);
        let min = min_size(window);
        let floating = &mut self.workspaces.get_mut(index).floating;
        let Some(mut float) = floating.get(window).cloned() else {
            return;
        };
        let mut placed = Floating::default();
        placed.add_fitted(window.clone(), size, min, over, area, room);
        let fresh = placed.get(window);
        let shrunk = fresh.is_some_and(|fresh| fresh.asked.is_some());
        if let Some(fresh) = fresh {
            float.at = fresh.at;
            float.asked = fresh.asked.or(float.asked);
        }
        // One opened after another, not over a parent, is stepped clear of those already there.
        if over.is_none() && !shrunk {
            let (x, y) = floating.cascaded(centred(area, size), area, window);
            float.at = (
                (x - area.x) as f64 / area.w.max(1) as f64,
                (y - area.y) as f64 / area.h.max(1) as f64,
            );
        }
        floating.update(float);
    }

    /// A window that asked to be maximised before it could be is now.
    pub fn maximise_if_waiting(&mut self, window: &Window) {
        if let Some(at) = self.maximise_on_map.iter().position(|w| w == window) {
            self.maximise_on_map.remove(at);
            self.set_floating_maximised(window, true);
        }
    }

    /// A workspace's floating windows go over its tiles, back to front, and the window filling the
    /// screen over them: left behind them, a click on it would bring one up in front of it, and
    /// the next would land on that one and end the fullscreen.
    pub fn restack_floating(&mut self, workspace: usize) {
        let floating = self.workspaces.get(workspace).floating.windows();
        for window in floating.into_iter().chain(self.fullscreen_at(workspace)) {
            if self.space.element_location(&window).is_some() {
                self.space.raise_element(&window, false);
            }
        }
    }

    /// Whether `window` floats on workspace `index`: a dialog or the like always does, and on a
    /// floating workspace every window does.
    pub fn floats_on(&self, window: &Window, index: usize) -> bool {
        opens_floating(window) || self.workspaces.get(index).floats
    }

    /// How high the title bar Slipstream draws on `window` is, or 0 for none: only a floating
    /// window wears one (`head_if_floating`).
    pub fn title_head(&self, window: &Window) -> i32 {
        if self.workspaces.is_floating(window) {
            self.head_if_floating(window)
        } else {
            0
        }
    }

    /// How high a title bar `window` wears whenever it floats, or 0: one that leaves its title
    /// bar to the desktop (`wears_title_bar`), and never while it fills the screen. For room to
    /// be made for it before it floats, as well as while it does.
    pub fn head_if_floating(&self, window: &Window) -> i32 {
        if !self.is_fullscreen(window) && wears_title_bar(window) {
            TITLE_H
        } else {
            0
        }
    }

    /// Whether `window`, focused, wears the focus ring: every window but one floating on a
    /// floating workspace, where the window in front is the one in use. One tiled there by hand
    /// still wears it, as it would anywhere.
    pub fn wears_ring(&self, window: &Window) -> bool {
        !self.workspaces.is_floating(window)
            || !self
                .workspaces
                .find(window)
                .is_some_and(|index| self.workspaces.get(index).floats)
    }

    /// Workspace `index` floats every window on it from now on, new ones too, or tiles them
    /// again (`Workspace::float_all`, `tile_all`). A window filling the screen comes out of it
    /// first, so it floats at a size of its own.
    pub fn set_workspace_floating(&mut self, index: usize, on: bool) {
        if self.workspaces.get(index).floats == on {
            return;
        }
        let Some(area) = self
            .area_for_workspace(index)
            .or_else(|| self.output_area())
        else {
            return;
        };
        if on {
            if let Some(full) = self.fullscreen_at(index) {
                self.set_fullscreen(&full, false);
            }
            let heads: Vec<(Window, i32)> = self
                .workspaces
                .get(index)
                .layout
                .windows()
                .into_iter()
                .map(|window| {
                    let head = self.head_if_floating(&window);
                    (window, head)
                })
                .collect();
            let ws = self.workspaces.get_mut(index);
            let tiles = ws.rects_within(area, &min_size);
            let head = |window: &Window| {
                heads
                    .iter()
                    .find(|(w, _)| w == window)
                    .map_or(0, |(_, head)| *head)
            };
            ws.float_all(&tiles, area, &head);
        } else {
            self.workspaces
                .get_mut(index)
                .tile_all(&|window: &Window| opens_floating(window), area);
        }
        tracing::info!(
            workspace = index + 1,
            floating = on,
            "workspace arrangement"
        );
        self.retile();
        // The window you were in stays in front, and keeps the keyboard.
        if let Some(window) = self.focused_window() {
            self.focus_window(&window);
        }
    }

    /// A floating window fills the area, or goes back to where it was: a double click on its
    /// title bar, or the maximise key.
    pub fn toggle_floating_maximised(&mut self, window: &Window) {
        let maximised = self.is_floating_maximised(window);
        self.set_floating_maximised(window, !maximised);
        self.focus_window(window);
    }

    pub fn is_floating_maximised(&self, window: &Window) -> bool {
        self.workspaces
            .find(window)
            .is_some_and(|index| self.workspaces.get(index).floating.is_maximised(window))
    }

    /// A floating window is maximised or put back, without the keyboard going to it: an app may
    /// ask for this while you're in another. A tiled window keeps its tile, as an app that
    /// remembers being maximised would otherwise open over everything beside it. Returns whether
    /// anything changed.
    pub fn set_floating_maximised(&mut self, window: &Window, maximised: bool) -> bool {
        if !self.workspaces.is_floating(window) || self.is_floating_maximised(window) == maximised {
            return false;
        }
        let size = own_size(window);
        // The size it goes back to has to be known first: it's maximised as soon as it is.
        if maximised && (size.0 <= 0 || size.1 <= 0) {
            self.maximise_on_map.push(window.clone());
            return false;
        }
        let Some(index) = self.workspaces.find(window) else {
            return false;
        };
        let Some(area) = self.area_for_workspace(index) else {
            return false;
        };
        let head = self.title_head(window);
        let ws = self.workspaces.get_mut(index);
        let gap = ws.layout.outer_gap;
        ws.floating.toggle_maximised(window, size, area, gap, head);
        self.retile();
        tracing::info!(window = logged_app(window), maximised, "maximise floating");
        true
    }

    /// Super+Shift+V: the focused window floats, or goes back into the tiling.
    pub fn toggle_floating(&mut self) {
        let Some(window) = self.focused_window() else {
            return;
        };
        if self.is_fullscreen(&window) {
            return;
        }
        let Some(index) = self.workspaces.find(&window) else {
            return;
        };
        let Some(area) = self.area_for_workspace(index) else {
            return;
        };
        if self.workspaces.is_floating(&window) {
            self.workspaces.get_mut(index).floating.remove(&window);
            let beside = self.most_recent_tiled(index);
            self.workspaces
                .insert(index, window.clone(), beside.as_ref(), area);
            tracing::info!(app = logged_app(&window), "window tiled");
        } else {
            let drawn = self.drawn_rect(&window);
            // Its title bar fits inside where the tile was, so a full-height tile doesn't
            // float off the bottom of the screen.
            let head = self.head_if_floating(&window);
            self.take_off_workspace(&window);
            let (at, size) = match drawn {
                Some(rect) => loosened(rect, head),
                None => (centred(area, own_size(&window)), own_size(&window)),
            };
            let floating = &mut self.workspaces.get_mut(index).floating;
            floating.add_at(window.clone(), at, size, area);
            floating.ask(&window, size);
            tracing::info!(app = logged_app(&window), "window floating");
        }
        self.retile();
        self.focus_window(&window);
    }

    /// Super+Ctrl+V: the keyboard goes from a floating window to the tiles, or from the tiles to
    /// the front-most floating window.
    pub fn switch_floating_focus(&mut self) {
        let index = self.active_workspace();
        let focused = self.focused_window();
        let floating_focused = focused
            .as_ref()
            .is_some_and(|window| self.workspaces.is_floating(window));
        let next = if floating_focused {
            self.most_recent_tiled(index)
        } else {
            self.workspaces.get(index).floating.top()
        };
        if let Some(window) = next {
            self.focus_window(&window);
        }
    }

    /// The tiled window on workspace `index` used most recently.
    fn most_recent_tiled(&self, index: usize) -> Option<Window> {
        let tiled = self.workspaces.get(index).layout.windows();
        self.focus_history
            .iter()
            .find(|window| tiled.contains(window))
            .cloned()
            .or_else(|| tiled.last().cloned())
    }

    /// Super+arrow on a floating window: the nearest floating window that way, or with none
    /// there, back down to the tiles, so the keys always lead somewhere.
    pub fn focus_floating_direction(&mut self, window: &Window, direction: Direction) {
        let Some(index) = self.workspaces.find(window) else {
            return;
        };
        let Some(area) = self.area_for_workspace(index) else {
            return;
        };
        let next = self
            .workspaces
            .get(index)
            .floating
            .neighbour(window, direction, area, &own_size)
            .or_else(|| self.most_recent_tiled(index));
        if let Some(next) = next {
            self.focus_window(&next);
        }
    }

    /// Super+Alt+arrow on a floating window: it moves that way.
    pub fn move_floating(&mut self, window: &Window, direction: Direction) {
        let Some(index) = self.workspaces.find(window) else {
            return;
        };
        let Some(area) = self.area_for_workspace(index) else {
            return;
        };
        let by = match direction {
            Direction::Left => (-MOVE_STEP, 0),
            Direction::Right => (MOVE_STEP, 0),
            Direction::Up => (0, -MOVE_STEP),
            Direction::Down => (0, MOVE_STEP),
        };
        let floating = &mut self.workspaces.get_mut(index).floating;
        let size = floating
            .get(window)
            .and_then(|float| float.asked)
            .unwrap_or_else(|| own_size(window));
        floating.move_by(window, by, size, area);
        self.retile();
    }

    /// Super+[ ] (with Shift for height) on a floating window: a twentieth of the area narrower or
    /// wider, never under its minimum or over the area.
    pub fn resize_floating(&mut self, window: &Window, how: crate::layout::Resize) {
        use crate::layout::Resize;
        let Some(index) = self.workspaces.find(window) else {
            return;
        };
        let Some(area) = self.area_for_workspace(index) else {
            return;
        };
        let floating = &mut self.workspaces.get_mut(index).floating;
        let (w, h) = floating
            .get(window)
            .and_then(|float| float.asked)
            .unwrap_or_else(|| own_size(window));
        let (min_w, min_h) = min_size(window);
        let (step_w, step_h) = (area.w / 20, area.h / 20);
        let size = match how {
            Resize::Wider => (w.saturating_add(step_w).min(area.w), h),
            Resize::Narrower => ((w - step_w).max(min_w.max(100)), h),
            Resize::Taller => (w, h.saturating_add(step_h).min(area.h)),
            Resize::Shorter => (w, (h - step_h).max(min_h.max(60))),
        };
        floating.ask(window, size);
        self.retile();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect {
        x: 0,
        y: 40,
        w: 1000,
        h: 600,
    };

    fn sizes(window: &&str) -> (i32, i32) {
        match *window {
            "big" => (1200, 800),
            _ => (200, 100),
        }
    }

    #[test]
    fn a_window_catching_up_keeps_the_edges_not_being_pulled() {
        let asked = Rect {
            x: 100,
            y: 50,
            w: 700,
            h: 500,
        };
        let own = (800, 600);
        let at = |held| {
            let r = catching_up(asked, own, held);
            assert_eq!((r.w, r.h), own, "drawn at its own size");
            (r.x, r.y)
        };
        assert_eq!(at((false, false)), (100, 50), "its right or bottom pulled");
        assert_eq!(
            at((true, false)),
            (0, 50),
            "its left pulled: its right stays at 800"
        );
        assert_eq!(at((true, true)), (0, -50));
        assert_eq!(catching_up(asked, (700, 500), (true, true)), asked);
        assert_eq!(catching_up(asked, (0, 0), (true, true)), asked);
    }

    #[test]
    fn a_window_without_a_parent_opens_centred_in_the_area() {
        let mut floating = Floating::default();
        floating.add("splash", (200, 100), None, AREA);
        assert_eq!(
            floating.rects(AREA, &sizes),
            vec![(
                "splash",
                Rect {
                    x: 400,
                    y: 290,
                    w: 200,
                    h: 100
                }
            )]
        );
    }

    #[test]
    fn a_window_too_big_to_open_is_asked_to_fit_under_its_title_bar() {
        let room = room(AREA, 10, TITLE_H);
        assert_eq!(
            fitted(room, (200, 100), (0, 0)),
            (200, 100),
            "one that fits"
        );
        assert_eq!(fitted(room, (1920, 100), (0, 0)), (room.w, 100));
        assert_eq!(
            fitted(room, (1920, 900), (1200, 0)),
            (1200, room.h),
            "its minimum"
        );
        let mut floating = Floating::default();
        floating.add_fitted("game", (1920, 1080), (0, 0), None, AREA, room);
        let rects = floating.rects_headed(AREA, &|_| (1920, 1080), &|_| TITLE_H);
        assert_eq!(rects[0].1, room);
        assert!(!floating.is_maximised(&"game"));
    }

    #[test]
    fn a_dialog_opens_centred_over_its_parent_and_stays_inside_the_area() {
        let mut floating = Floating::default();
        let parent = Rect {
            x: 500,
            y: 40,
            w: 500,
            h: 600,
        };
        floating.add("dialog", (200, 100), Some(parent), AREA);
        assert_eq!(
            floating.rects(AREA, &sizes)[0].1,
            Rect {
                x: 650,
                y: 290,
                w: 200,
                h: 100
            }
        );
        let near_the_edge = Rect {
            x: 900,
            y: 40,
            w: 100,
            h: 50,
        };
        floating.add("other", (200, 100), Some(near_the_edge), AREA);
        assert_eq!(
            floating.rects(AREA, &sizes)[1].1.x,
            800,
            "moved in from the right edge"
        );
    }

    #[test]
    fn a_window_bigger_than_the_area_keeps_its_top_left_corner_in_it() {
        let mut floating = Floating::default();
        floating.add("big", (1200, 800), None, AREA);
        let (_, rect) = floating.rects(AREA, &sizes)[0];
        assert_eq!((rect.x, rect.y), (AREA.x, AREA.y));
    }

    #[test]
    fn the_place_follows_the_area_when_it_changes_size() {
        let mut floating = Floating::default();
        floating.add_at("a", (500, 340), (200, 100), AREA);
        let wider = Rect {
            w: 2000,
            h: 1200,
            ..AREA
        };
        assert_eq!(floating.rects(wider, &sizes)[0].1.x, 1000);
    }

    #[test]
    fn raising_brings_a_windows_children_along_in_front() {
        let mut floating = Floating::default();
        for window in ["parent", "child", "other"] {
            floating.add(window, (200, 100), None, AREA);
        }
        floating.raise(&"parent", |child, parent| {
            *child == "child" && *parent == "parent"
        });
        assert_eq!(floating.windows(), vec!["other", "parent", "child"]);
    }

    #[test]
    fn focus_moves_to_the_nearest_centre_that_way() {
        let mut floating = Floating::default();
        floating.add_at("left", (0, 40), (200, 100), AREA);
        floating.add_at("middle", (400, 300), (200, 100), AREA);
        floating.add_at("far right", (800, 40), (200, 100), AREA);
        assert_eq!(
            floating.neighbour(&"middle", Direction::Left, AREA, &sizes),
            Some("left")
        );
        assert_eq!(
            floating.neighbour(&"left", Direction::Right, AREA, &sizes),
            Some("middle")
        );
        assert_eq!(
            floating.neighbour(&"far right", Direction::Right, AREA, &sizes),
            None
        );
    }

    #[test]
    fn the_keys_move_a_window_but_never_off_the_area() {
        let mut floating = Floating::default();
        floating.add_at("a", (10, 50), (200, 100), AREA);
        floating.move_by(&"a", (-MOVE_STEP, 0), (200, 100), AREA);
        assert_eq!(floating.rects(AREA, &sizes)[0].1.x, 0);
        floating.move_by(&"a", (MOVE_STEP, MOVE_STEP), (200, 100), AREA);
        assert_eq!(
            floating.rects(AREA, &sizes)[0].1,
            Rect {
                x: 50,
                y: 100,
                w: 200,
                h: 100
            }
        );
    }

    #[test]
    fn a_dragged_window_hangs_over_an_edge_but_stays_within_reach() {
        let mut floating = Floating::default();
        let sizes = |_: &&str| (200, 100);
        floating.add_at("a", (100, 100), (200, 100), AREA);
        // Half off the left: it stays there.
        floating.move_to(&"a", (AREA.x - 100, AREA.y + 100), AREA);
        let rect = floating.rects_headed(AREA, &sizes, &|_| TITLE_H)[0].1;
        assert_eq!(rect.x, AREA.x - 100);
        // Thrown far off the left, right and bottom, a strip of it stays on screen.
        floating.move_to(&"a", (AREA.x - 1000, AREA.y + 100), AREA);
        let rect = floating.rects_headed(AREA, &sizes, &|_| TITLE_H)[0].1;
        assert_eq!(rect.x + rect.w, AREA.x + KEEP);
        floating.move_to(&"a", (AREA.x + AREA.w + 1000, AREA.y + 100), AREA);
        let rect = floating.rects_headed(AREA, &sizes, &|_| TITLE_H)[0].1;
        assert_eq!(rect.x, AREA.x + AREA.w - KEEP);
        floating.move_to(&"a", (AREA.x + 100, AREA.y + AREA.h + 1000), AREA);
        let rect = floating.rects_headed(AREA, &sizes, &|_| TITLE_H)[0].1;
        assert_eq!(rect.y - TITLE_H, AREA.y + AREA.h - KEEP / 2);
        // Its title bar never goes above the top.
        floating.move_to(&"a", (AREA.x + 100, AREA.y - 500), AREA);
        let rect = floating.rects_headed(AREA, &sizes, &|_| TITLE_H)[0].1;
        assert_eq!(rect.y, AREA.y + TITLE_H);
    }

    #[test]
    fn the_keys_move_a_window_hanging_over_an_edge_without_a_jump() {
        let mut floating = Floating::default();
        let sizes = |_: &&str| (200, 100);
        floating.add_at("a", (100, 100), (200, 100), AREA);
        floating.move_to(&"a", (AREA.x - 100, AREA.y + 100), AREA);
        floating.move_by(&"a", (0, MOVE_STEP), (200, 100), AREA);
        let rect = floating.rects(AREA, &sizes)[0].1;
        assert_eq!((rect.x, rect.y), (AREA.x - 100, AREA.y + 100 + MOVE_STEP));
        // Not pushed further out, but brought back in.
        floating.move_by(&"a", (-MOVE_STEP, 0), (200, 100), AREA);
        assert_eq!(floating.rects(AREA, &sizes)[0].1.x, AREA.x - 100);
        floating.move_by(&"a", (MOVE_STEP, 0), (200, 100), AREA);
        assert_eq!(
            floating.rects(AREA, &sizes)[0].1.x,
            AREA.x - 100 + MOVE_STEP
        );
    }

    #[test]
    fn a_title_bar_has_the_buttons_its_window_can_use() {
        use TitleButton::*;
        assert_eq!(buttons_for(false, false, 800), [Minimise, Maximise, Close]);
        assert_eq!(buttons_for(false, true, 800), [Minimise, Close]);
        assert_eq!(buttons_for(true, false, 800), [Close]);
        assert_eq!(
            buttons_for(false, false, 120),
            [Close],
            "room to drag it by"
        );
        let all = buttons_for(false, false, 800);
        let at = |from_right| title_button_at(all, from_right);
        assert_eq!(at(1.0), Some(Close));
        assert_eq!(at(TITLE_H as f64 + 1.0), Some(Maximise));
        assert_eq!(at(TITLE_H as f64 * 2.0 + 1.0), Some(Minimise));
        assert_eq!(at(TITLE_H as f64 * 3.0 + 1.0), None, "the title");
    }

    #[test]
    fn a_title_bar_stays_inside_the_area_above_its_window() {
        let mut floating = Floating::default();
        floating.add_at("a", (100, 0), (200, 100), AREA);
        let sizes = |_: &&str| (200, 100);
        let rects = floating.rects_headed(AREA, &sizes, &|_| TITLE_H);
        assert_eq!(rects[0].1.y, AREA.y + TITLE_H);
        assert_eq!(rects[0].1.h, 100);
        // Without one it may touch the area's top.
        assert_eq!(floating.rects(AREA, &sizes)[0].1.y, AREA.y);
    }

    #[test]
    fn windows_opened_one_after_another_cascade() {
        let mut floating = Floating::default();
        let sizes = |_: &&str| (200, 100);
        for window in ["a", "b", "c"] {
            floating.add(window, (200, 100), None, AREA);
        }
        let rects = floating.rects(AREA, &sizes);
        assert_eq!(rects[1].1.x - rects[0].1.x, CASCADE);
        assert_eq!(rects[2].1.y - rects[1].1.y, CASCADE);
    }

    #[test]
    fn a_maximised_window_fills_the_area_and_goes_back_where_it_was() {
        let mut floating = Floating::default();
        floating.add_at("a", (300, 200), (200, 100), AREA);
        let sizes = |_: &&str| (200, 100);
        let before = floating.rects(AREA, &sizes)[0].1;
        // Never resized: the window chose its own size.
        assert_eq!(floating.get(&"a").unwrap().asked, None);
        assert!(floating.toggle_maximised(&"a", (200, 100), AREA, 10, TITLE_H));
        let filled = floating.rects_headed(AREA, &sizes, &|_| TITLE_H)[0].1;
        assert_eq!((filled.x, filled.y), (AREA.x + 10, AREA.y + 10 + TITLE_H));
        assert_eq!((filled.w, filled.h), (AREA.w - 20, AREA.h - 20 - TITLE_H));
        // Filled, it is that size now, and is asked back to the one it had.
        let size = (filled.w, filled.h);
        assert!(!floating.toggle_maximised(&"a", size, AREA, 10, TITLE_H));
        assert_eq!(floating.get(&"a").unwrap().asked, Some((200, 100)));
        assert_eq!(floating.rects(AREA, &sizes)[0].1, before);
    }

    #[test]
    fn a_maximised_window_fills_the_area_as_it_changes() {
        let mut floating = Floating::default();
        floating.add("a", (200, 100), None, AREA);
        floating.toggle_maximised(&"a", (200, 100), AREA, 10, 0);
        let narrower = Rect {
            w: AREA.w - 300,
            ..AREA
        };
        floating.refill(narrower, 10, &|_| 0);
        let rect = floating.rects(narrower, &|_| (1, 1))[0].1;
        assert_eq!((rect.x, rect.w), (narrower.x + 10, narrower.w - 20));
        // And still goes back to the size it was.
        assert!(!floating.toggle_maximised(&"a", (rect.w, rect.h), narrower, 10, 0));
        assert_eq!(floating.get(&"a").unwrap().asked, Some((200, 100)));
    }
}
