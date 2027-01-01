//! What a window's client has said about itself (its app id, title, minimum size and parent),
//! and the size and state it is told in return.

use smithay::{
    reexports::wayland_protocols::xdg::decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode as DecorationMode,
    utils::{FrameExtents, Logical},
    wayland::shell::xdg::XdgToplevelSurfaceRoleAttributes,
};

use super::*;

/// The most a client's minimum size is taken at, in logical pixels: wider and taller than any
/// tiling area, so a real minimum is never cut short.
const MIN_SIZE_LIMIT: i32 = 16384;

/// The smallest size a window's client will draw at, width and height, 0 where it sets none.
pub(crate) fn min_size(window: &Window) -> (i32, i32) {
    if let Some(surface) = window.x11_surface() {
        // Its shadow is counted in it, as in every size of its own.
        let shadow = surface.frame_extents();
        return clamp_min_size(surface.min_size().map_or((0, 0), |size| {
            (
                size.w - shadow.left - shadow.right,
                size.h - shadow.top - shadow.bottom,
            )
        }));
    }
    window.toplevel().map_or((0, 0), |toplevel| {
        with_states(toplevel.wl_surface(), |states| {
            let size = states
                .cached_state
                .get::<SurfaceCachedState>()
                .current()
                .min_size;
            clamp_min_size((size.w, size.h))
        })
    })
}

/// A minimum size as a client sent it, brought into range. Neither `xdg_toplevel.set_min_size`
/// nor X11's size hints are checked before they arrive, and a width near `i32::MAX` would
/// overflow the tiling's arithmetic.
fn clamp_min_size((w, h): (i32, i32)) -> (i32, i32) {
    (w.clamp(0, MIN_SIZE_LIMIT), h.clamp(0, MIN_SIZE_LIMIT))
}

/// Reads an xdg toplevel's role data: its title and app id, as its client last set them.
pub(super) fn toplevel_data<T>(
    surface: &WlSurface,
    read: impl FnOnce(&XdgToplevelSurfaceRoleAttributes) -> Option<T>,
) -> Option<T> {
    with_states(surface, |states| {
        let data = states
            .data_map
            .get::<XdgToplevelSurfaceData>()?
            .lock()
            .ok()?;
        read(&data)
    })
}

pub(crate) fn window_title(window: &Window) -> String {
    if let Some(surface) = window.x11_surface() {
        return surface.title();
    }
    window
        .toplevel()
        .and_then(|toplevel| toplevel_data(toplevel.wl_surface(), |data| data.title.clone()))
        .unwrap_or_default()
}

/// A window's Wayland app ID or X11 class, lowercased, to match it to its desktop entry.
pub(crate) fn window_app_id(window: &Window) -> Option<String> {
    if let Some(surface) = window.x11_surface() {
        return Some(surface.class().to_lowercase());
    }
    let toplevel = window.toplevel()?;
    toplevel_data(toplevel.wl_surface(), |data| data.app_id.clone()).map(|id| id.to_lowercase())
}

/// Whether a Wayland window's title is still `title` and its app ID, lowercased as
/// `window_app_id` gives it, still `app_id`, read where they are kept without copying either.
pub(crate) fn names_are(window: &Window, title: &str, app_id: &str) -> bool {
    let Some(toplevel) = window.toplevel() else {
        return false;
    };
    toplevel_data(toplevel.wl_surface(), |data| {
        let id = data.app_id.as_deref().unwrap_or_default();
        let same_id = if id.is_ascii() {
            id.len() == app_id.len()
                && id
                    .bytes()
                    .zip(app_id.bytes())
                    .all(|(a, b)| a.to_ascii_lowercase() == b)
        } else {
            id.to_lowercase() == app_id
        };
        Some(data.title.as_deref().unwrap_or_default() == title && same_id)
    })
    .unwrap_or(title.is_empty() && app_id.is_empty())
}

/// The last dot-separated segment of an app ID, with the first letter capitalised:
/// `com.discord.Discord` → `Discord`, `spotify` → `Spotify`.
pub(super) fn pretty_name(app_id: &str) -> String {
    let last = app_id.rsplit('.').next().unwrap_or(app_id);
    let mut chars = last.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
    }
}

/// How the log names a window: by its app id, never by its title, which can hold a folder, a
/// document's name, a URL or who a message is from. `window_name` is for text on the screen.
pub(crate) fn logged_app(window: &Window) -> String {
    window_app_id(window).unwrap_or_else(|| "unknown app".to_string())
}

/// Whether `window` is `parent`'s own: an xdg toplevel whose parent is its surface, or an X11
/// window transient for it.
pub(crate) fn is_child_of(window: &Window, parent: &Window) -> bool {
    if let (Some(child), Some(parent)) = (window.toplevel(), parent.wl_surface()) {
        return child.parent().as_ref() == Some(&*parent);
    }
    if let (Some(child), Some(parent)) = (window.x11_surface(), parent.x11_surface()) {
        return child.is_transient_for() == Some(parent.window_id());
    }
    false
}

/// X11 windows that place themselves and are never tiled: menus, tooltips and drag images, and the
/// docks, desktop widgets and notifications `xwayland::own_layer` picks out when they map.
pub(crate) fn places_itself(window: &Window) -> bool {
    window
        .x11_surface()
        .is_some_and(|surface| surface.is_override_redirect())
        || window.user_data().get::<PlacesItself>().is_some()
}

/// Marks a managed X11 window that keeps the place it picks, in `places_itself`.
pub(crate) struct PlacesItself;

/// How many times a pid the X server couldn't give is asked for again before it is given up on.
const PID_TRIES: u8 = 3;

/// The pid of the X11 client behind `surface`, as the X server knows it from the client's socket
/// (the X-Resource extension), kept once known. Never `_NET_WM_PID`, which a client sets for
/// itself and can set to any other process's. `None` when the server can't say; it is asked again
/// at the next lookup, a few times at most. The reply is waited for: Smithay has no other way to
/// ask, and its window manager waits on the server's replies the same way.
pub(crate) fn x11_client_pid(surface: &smithay::xwayland::X11Surface) -> Option<u32> {
    /// The pid once known, else how many times it couldn't be had.
    struct ClientPid(std::cell::Cell<Result<u32, u8>>);
    surface
        .user_data()
        .insert_if_missing(|| ClientPid(std::cell::Cell::new(Err(0))));
    let kept = surface.user_data().get::<ClientPid>()?;
    match kept.0.get() {
        Ok(pid) => Some(pid),
        Err(tries) if tries >= PID_TRIES => None,
        Err(tries) => {
            // Smithay answers 0 when it couldn't ask.
            let pid = surface.get_client_pid().ok().filter(|pid| *pid > 0);
            kept.0.set(pid.ok_or(tries + 1));
            pid
        }
    }
}

/// How opaque an X11 window asks to be drawn (`_NET_WM_WINDOW_OPACITY`, which compositing window
/// managers honour), from 0 to 1. A Wayland window, or one that doesn't say, is opaque.
pub(crate) fn own_opacity(window: &Window) -> f32 {
    window
        .x11_surface()
        .map_or(1.0, |surface| opacity_of(surface.opacity()))
}

/// `_NET_WM_WINDOW_OPACITY` as a share of fully opaque, 1 where a window doesn't set it.
fn opacity_of(opacity: Option<u32>) -> f32 {
    opacity.map_or(1.0, |opacity| (opacity as f64 / u32::MAX as f64) as f32)
}

/// Below this opacity a window can't honestly be seen.
const SEEN_FROM: f32 = 0.1;

/// A window too see-through to be seen. It gets neither the pointer nor the keyboard: an invisible
/// window that took clicks or typing could catch what was meant for the window under it.
pub(crate) fn unseen(window: &Window) -> bool {
    own_opacity(window) < SEEN_FROM
}

/// `unseen`, from the opacity an X11 window has set, for one that has no `Window` yet.
pub(crate) fn unseen_opacity(opacity: Option<u32>) -> bool {
    opacity_of(opacity) < SEEN_FROM
}

/// An X11 window that takes no keyboard input at all: ICCCM's "no input" model, which neither
/// accepts focus nor asks for `WM_TAKE_FOCUS`.
pub(crate) fn takes_no_input(window: &Window) -> bool {
    window
        .x11_surface()
        .is_some_and(|surface| surface.input_model() == smithay::xwayland::xwm::WmInputModel::None)
}

/// Tells a window it isn't the active one any more, and sends that to its client.
pub(crate) fn deactivate(window: &Window) {
    window.set_activated(false);
    if let Some(toplevel) = window.toplevel()
        && toplevel.is_initial_configure_sent()
    {
        toplevel.send_pending_configure();
    }
}

/// Tells a window its place: the whole screen when `full`, else tile `r`, at a size it can draw
/// (`size_for_tile`), with its tiled edges marked.
pub(super) fn configure(window: &Window, r: Rect, full: bool) {
    let r = if full {
        r
    } else {
        size_for_tile(r, min_size(window))
    };
    if let Some(toplevel) = window.toplevel() {
        toplevel.with_pending_state(|state| {
            state.size = Some((r.w, r.h).into());
            // No title bar in a tile, whatever the app was told while it floated.
            if state.decoration_mode.is_some() {
                state.decoration_mode = Some(DecorationMode::ServerSide);
            }
            // Tiled edges tell clients to drop rounded corners and shadows there.
            for edge in [
                xdg_toplevel::State::TiledLeft,
                xdg_toplevel::State::TiledRight,
                xdg_toplevel::State::TiledTop,
                xdg_toplevel::State::TiledBottom,
            ] {
                if full {
                    state.states.unset(edge);
                } else {
                    state.states.set(edge);
                }
            }
            state.states.unset(xdg_toplevel::State::Maximized);
            if full {
                state.states.set(xdg_toplevel::State::Fullscreen);
            } else {
                state.states.unset(xdg_toplevel::State::Fullscreen);
            }
        });
        // Before a client's first commit, its initial configure carries this state instead.
        if toplevel.is_initial_configure_sent() {
            toplevel.send_pending_configure();
        }
    } else if let Some(surface) = window.x11_surface() {
        // Filling the screen, a window sheds its shadow, so it's told the screen itself.
        let shadow = if full {
            FrameExtents::default()
        } else {
            surface.frame_extents()
        };
        let _ = surface.configure(with_shadow(r, shadow));
    }
}

/// What to tell an X11 window so that the part of it you see fills `r`. An app that draws its own
/// shadow (`_GTK_FRAME_EXTENTS`) counts it in its size, where every size here leaves it out: told
/// `r` itself, a floating window would lose its shadow's width again each time it was placed,
/// down to nothing.
pub(crate) fn with_shadow(r: Rect, shadow: FrameExtents<i32, Logical>) -> Rectangle<i32, Logical> {
    Rectangle::new((r.x, r.y).into(), (r.w, r.h).into()) + shadow
}

/// The size to ask of a window for tile `r`, given its minimum size. The tile itself when the
/// window can go that small. When it can't, the window is drawn scaled down into its tile, so it
/// is asked for the tile's shape at the smallest size it accepts: scaled, it then fills the tile
/// exactly, instead of leaving a band of the tile empty below or beside it.
fn size_for_tile(r: Rect, (min_w, min_h): (i32, i32)) -> Rect {
    if r.w <= 0 || r.h <= 0 || (r.w >= min_w && r.h >= min_h) {
        return r;
    }
    let k = (min_w as f64 / r.w as f64).max(min_h as f64 / r.h as f64);
    Rect {
        w: ((r.w as f64 * k).ceil() as i32).max(min_w),
        h: ((r.h as f64 * k).ceil() as i32).max(min_h),
        ..r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_x11_window_with_its_own_shadow_keeps_its_size() {
        let seen = Rect {
            x: 100,
            y: 80,
            w: 1452,
            h: 844,
        };
        let shadow = FrameExtents::new(26, 26, 24, 28);
        let told = with_shadow(seen, shadow);
        assert_eq!(told, Rectangle::new((74, 56).into(), (1504, 896).into()));
        // What's measured back is what was asked for, however often it's placed.
        assert_eq!(
            told - shadow,
            Rectangle::new((100, 80).into(), (1452, 844).into())
        );
    }

    #[test]
    fn a_window_that_wont_fit_its_tile_is_asked_for_the_tile_s_shape() {
        let tile = Rect {
            x: 10,
            y: 20,
            w: 700,
            h: 900,
        };
        assert_eq!(
            size_for_tile(tile, (400, 300)),
            tile,
            "it fits: the tile itself"
        );
        let asked = size_for_tile(tile, (1034, 277));
        assert_eq!((asked.x, asked.y), (10, 20));
        assert!(asked.w >= 1034 && asked.h >= 277);
        let (shape, asked_shape) = (
            tile.w as f64 / tile.h as f64,
            asked.w as f64 / asked.h as f64,
        );
        assert!(
            (shape - asked_shape).abs() < 0.01,
            "{shape} against {asked_shape}"
        );
        let tall = size_for_tile(tile, (100, 1200));
        assert!(tall.h >= 1200 && (tall.w as f64 / tall.h as f64 - shape).abs() < 0.01);
    }

    #[test]
    fn only_a_window_all_but_transparent_is_unseen() {
        assert!(unseen_opacity(Some(0)));
        assert!(unseen_opacity(Some(u32::MAX / 20)));
        assert!(!unseen_opacity(Some(u32::MAX / 5)));
        assert!(!unseen_opacity(None), "a window that doesn't say is opaque");
    }

    #[test]
    fn a_minimum_size_from_a_client_is_brought_into_range() {
        assert_eq!(clamp_min_size((940, 0)), (940, 0), "a real minimum stands");
        assert_eq!(
            clamp_min_size((i32::MAX, i32::MIN)),
            (MIN_SIZE_LIMIT, 0),
            "nothing past the limit, nothing below zero"
        );
    }
}
