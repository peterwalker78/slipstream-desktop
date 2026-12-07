//! Alt+Tab's switcher: every open window as a tile, most recently used first, with the selection
//! moving on each Tab while Alt is held.
//!
//! The selection is the only thing that changes while Alt is down: no window is focused, restored
//! or scrolled to, so passing over a fullscreen game's neighbours or a minimised window leaves
//! them alone. Letting go of Alt commits the choice; Esc leaves everything as it was. The card is
//! drawn only once Alt has been held a moment, so a quick Alt+Tab flips without anything flashing
//! up.

use resvg::tiny_skia::Pixmap;
use smithay::{
    backend::renderer::{ImportMem, Renderer, element::memory::MemoryRenderBufferRenderElement},
    utils::{Logical, Point, Rectangle, Size},
};

use crate::{
    Slipstream,
    motion::{QUICK, REDUCED_FADE},
    paint::{Painted, Painter},
    panel::{self, DESIGN_PX},
    state::{window_app_id, window_title},
    text::{self, Face, Style},
};

/// How long Alt must still be held after the first Tab before the card is drawn, in seconds.
pub const APPEAR: f64 = 0.12;
/// Tiles in a row at most; past that the row scrolls to keep the selection in view.
pub const ACROSS: usize = 7;

// The card's measurements, in design pixels.
const TILE_W: f32 = 200.0;
const TILE_H: f32 = 128.0;
const TILE_GAP: f32 = 10.0;
const PADDING: f32 = 24.0;
/// Room around the card for its shadow.
const MARGIN: f32 = 64.0;
const ICON: f32 = 48.0;
const INSET: f32 = 14.0;
/// The code rain's green, for the glyph that marks a minimised window.
const RAIN: u32 = panel::MINT;

/// What letting go of Alt does.
#[derive(Debug, PartialEq)]
pub enum Commit<W> {
    /// Go to the window's workspace and focus it.
    Focus(W),
    /// Bring the window back out of the code rain.
    Restore(W),
}

/// How the switcher ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// Alt let go, or a tile clicked: the selection is committed.
    Release,
    /// Esc with Alt held: nothing changes.
    Escape,
}

/// What one tile shows.
#[derive(Debug, Clone, PartialEq)]
pub struct Tile {
    pub app_id: Option<String>,
    pub name: String,
    pub title: String,
    /// The workspace's name or number, or `None` for a minimised window, which gets the rain glyph.
    pub workspace: Option<String>,
}

/// Everything the painted card depends on.
#[derive(Clone, PartialEq)]
struct Look {
    tiles: Vec<Tile>,
    selected: usize,
    scroll: usize,
    across: usize,
    screen: Size<i32, Logical>,
    scale: f64,
    ring: u32,
}

pub struct Switcher<W> {
    /// Most recently used first, as they were when Alt+Tab began.
    windows: Vec<W>,
    selected: usize,
    /// The first tile in view.
    scroll: usize,
    /// When the first Tab was pressed, on wall time.
    started: f64,
    reduced_motion: bool,
    shown: Option<Look>,
    painted: Option<Painted>,
    /// Each tile in view, by index, where it was drawn: logical pixels on the screen.
    hits: Vec<(usize, Rectangle<f64, Logical>)>,
}

impl<W: Clone + PartialEq> Switcher<W> {
    /// The first Tab (or, going `forward` false, Shift+Tab) over `windows`, most recently used
    /// first: the selection starts on the next one along, or the last. When the first is the
    /// window in use (`first_is_current`) there is nothing to switch between with fewer than
    /// two; otherwise (the one in use is elsewhere, or there is none) the first is a window to
    /// go to like any other, and the selection starts on it.
    pub fn start(
        windows: Vec<W>,
        forward: bool,
        first_is_current: bool,
        now: f64,
        reduced_motion: bool,
    ) -> Option<Self> {
        let skip = usize::from(first_is_current);
        if windows.len() <= skip {
            return None;
        }
        let selected = if forward { skip } else { windows.len() - 1 };
        Some(Self {
            windows,
            selected,
            scroll: 0,
            started: now,
            reduced_motion,
            shown: None,
            painted: None,
            hits: Vec::new(),
        })
    }

    /// Another Tab, or Shift+Tab: the selection moves one along, wrapping.
    pub fn step(&mut self, forward: bool) {
        let count = self.windows.len();
        if count == 0 {
            return;
        }
        self.selected = if forward {
            (self.selected + 1) % count
        } else {
            (self.selected + count - 1) % count
        };
    }

    pub fn selected(&self) -> &W {
        &self.windows[self.selected]
    }

    pub fn windows(&self) -> &[W] {
        &self.windows
    }

    /// Whether Alt has been held long enough for the card to be drawn.
    pub fn visible(&self, now: f64) -> bool {
        now - self.started >= APPEAR
    }

    /// The tile under a point in logical pixels on the screen, if the card is showing it.
    pub fn tile_at(&self, pos: Point<f64, Logical>) -> Option<usize> {
        self.hits
            .iter()
            .find(|(_, area)| area.contains(pos))
            .map(|(index, _)| *index)
    }

    /// Where the selection is, counting from the most recently used.
    pub fn selected_index(&self) -> usize {
        self.selected
    }

    /// Where each window was drawn, for clicks, when something other than the card drew them:
    /// front-most first.
    pub fn set_hits(&mut self, hits: Vec<(usize, Rectangle<f64, Logical>)>) {
        self.hits = hits;
    }

    pub fn select(&mut self, index: usize) {
        if index < self.windows.len() {
            self.selected = index;
        }
    }

    /// `window` has closed. The selection stays on the same window, or moves to the one that took
    /// its place. Whether anything is left to switch to.
    pub fn forget(&mut self, window: &W) -> bool {
        let Some(at) = self.windows.iter().position(|w| w == window) else {
            return true;
        };
        self.windows.remove(at);
        if at < self.selected {
            self.selected -= 1;
        }
        self.selected = self.selected.min(self.windows.len().saturating_sub(1));
        !self.windows.is_empty()
    }

    /// The switcher ending: with Alt's release, what to do with the selection, told whether a
    /// window is minimised; with Esc, nothing at all.
    pub fn finish(self, end: End, minimised: impl Fn(&W) -> bool) -> Option<Commit<W>> {
        if end == End::Escape {
            return None;
        }
        let window = self.windows.into_iter().nth(self.selected)?;
        Some(if minimised(&window) {
            Commit::Restore(window)
        } else {
            Commit::Focus(window)
        })
    }
}

/// Tiles in a row on a screen `screen_w` logical pixels wide, for `count` windows.
fn across(screen_w: i32, count: usize) -> usize {
    let room = screen_w as f32 / DESIGN_PX - 2.0 * PADDING - 40.0 + TILE_GAP;
    let fits = (room / (TILE_W + TILE_GAP)).floor().max(1.0) as usize;
    count.min(ACROSS).min(fits).max(1)
}

/// The first tile in view: `scroll` moved no further than it takes to show `selected`.
fn scroll_to_show(scroll: usize, selected: usize, count: usize, across: usize) -> usize {
    let scroll = if selected < scroll {
        selected
    } else if selected >= scroll + across {
        selected + 1 - across
    } else {
        scroll
    };
    scroll.min(count.saturating_sub(across))
}

impl<W> Switcher<W> {
    /// The card, centred on a screen `screen` big, with `tiles` for the windows in order. `icon`
    /// finds an app's icon at a size in device pixels, and is asked only when the card repaints.
    pub fn element<R>(
        &mut self,
        renderer: &mut R,
        frame: crate::panel::Frame,
        ring: u32,
        tiles: Vec<Tile>,
        icon: &mut dyn FnMut(&str, u32) -> Option<Pixmap>,
    ) -> Option<MemoryRenderBufferRenderElement<R>>
    where
        R: Renderer + ImportMem,
        R::TextureId: Send + Clone + 'static,
    {
        let (screen, scale, now) = (frame.size, frame.scale, frame.time);
        let across = across(screen.w, tiles.len());
        self.scroll = scroll_to_show(self.scroll, self.selected, tiles.len(), across);
        let look = Look {
            tiles,
            selected: self.selected,
            scroll: self.scroll,
            across,
            screen,
            scale,
            ring,
        };
        if self.shown.as_ref() != Some(&look) {
            self.painted = paint(&look, icon);
            self.shown = Some(look);
        }
        let painted = self.painted.as_ref()?;
        let at = Point::<f64, Logical>::from((
            ((screen.w - painted.logical.w) / 2) as f64,
            ((screen.h - painted.logical.h) / 2).max(0) as f64,
        ));
        // Where each tile in view landed, for clicks.
        self.hits = (0..across)
            .map(|column| {
                let x = MARGIN + PADDING + column as f32 * (TILE_W + TILE_GAP);
                let y = MARGIN + PADDING;
                (
                    self.scroll + column,
                    Rectangle::new(
                        (at.x + (x * DESIGN_PX) as f64, at.y + (y * DESIGN_PX) as f64).into(),
                        ((TILE_W * DESIGN_PX) as f64, (TILE_H * DESIGN_PX) as f64).into(),
                    ),
                )
            })
            .collect();
        let fade = if self.reduced_motion {
            REDUCED_FADE
        } else {
            QUICK
        };
        let alpha = ((now - self.started - APPEAR) / fade).clamp(0.0, 1.0) as f32;
        painted.element(renderer, at, alpha)
    }
}

fn paint(look: &Look, icon: &mut dyn FnMut(&str, u32) -> Option<Pixmap>) -> Option<Painted> {
    let card_w = 2.0 * PADDING + look.across as f32 * TILE_W + (look.across - 1) as f32 * TILE_GAP;
    let card_h = 2.0 * PADDING + TILE_H;
    let logical = Size::<i32, Logical>::from((
        ((card_w + 2.0 * MARGIN) * DESIGN_PX).ceil() as i32,
        ((card_h + 2.0 * MARGIN) * DESIGN_PX).ceil() as i32,
    ));
    let device = (
        (logical.w as f64 * look.scale).round().max(1.0) as i32,
        (logical.h as f64 * look.scale).round().max(1.0) as i32,
    );
    let f = look.scale as f32 * DESIGN_PX;
    let mut p = Painter::new(device.0 as u32, device.1 as u32, f)?;
    panel::glass(&mut p, MARGIN, MARGIN, card_w, card_h);

    let name_style = Style::new(Face::Body, 14.0, panel::INK);
    let title_style = Style::new(Face::Body, 12.0, panel::HINT);
    let chip_style = Style::new(Face::Mono, 11.0, 0xc4cad6ff);
    let icon_px = (ICON * f).round() as u32;
    let visible = look
        .tiles
        .iter()
        .enumerate()
        .skip(look.scroll)
        .take(look.across);
    for (column, (index, tile)) in visible.enumerate() {
        let x = MARGIN + PADDING + column as f32 * (TILE_W + TILE_GAP);
        let y = MARGIN + PADDING;
        if index == look.selected {
            p.fill(
                x,
                y,
                TILE_W,
                TILE_H,
                panel::TILE_RADIUS,
                panel::selection_fill(look.ring),
            );
            panel::focus_ring(&mut p, x, y, TILE_W, TILE_H, panel::TILE_RADIUS, look.ring);
        } else {
            p.fill(x, y, TILE_W, TILE_H, panel::TILE_RADIUS, panel::TILE);
        }
        match tile.app_id.as_deref().and_then(|id| icon(id, icon_px)) {
            Some(pixmap) => p.image(&pixmap, x + INSET, y + INSET),
            None => placeholder(&mut p, &tile.name, x + INSET, y + INSET),
        }
        // Top right: the workspace chip, or the rain glyph for a minimised window.
        let right = x + TILE_W - INSET;
        match &tile.workspace {
            Some(label) => {
                let label = text::ellipsize(label, &chip_style, 80.0);
                let w = text::width(&label, &chip_style) + 14.0;
                p.fill(right - w, y + INSET, w, 20.0, 5.0, panel::QUIET);
                p.text(&label, right - w + 7.0, y + INSET + 10.0, &chip_style);
            }
            None => {
                for (i, (dy, h)) in [(0.0, 13.0), (5.0, 9.0), (2.0, 12.0)]
                    .into_iter()
                    .enumerate()
                {
                    p.fill(
                        right - 14.0 + i as f32 * 6.0,
                        y + INSET + dy,
                        2.5,
                        h,
                        1.2,
                        RAIN,
                    );
                }
            }
        }
        let room = TILE_W - 2.0 * INSET;
        let name = text::ellipsize(&tile.name, &name_style, room);
        p.text(&name, x + INSET, y + 86.0, &name_style);
        let title = text::ellipsize(&tile.title, &title_style, room);
        p.text(&title, x + INSET, y + 107.0, &title_style);
    }
    Some(Painted::from_painter(p, logical, look.scale))
}

/// A coloured square with the app's initial, for an app with no icon.
fn placeholder(p: &mut Painter, name: &str, x: f32, y: f32) {
    panel::app_placeholder(p, name, x + 4.0, y + 4.0, ICON - 8.0, 11.0, 22.0);
}

impl Slipstream {
    /// The switcher's card, once Alt has been held long enough, for a screen `screen` big.
    pub fn switcher_element<R>(
        &mut self,
        renderer: &mut R,
        screen: Size<i32, Logical>,
        scale: f64,
    ) -> Option<MemoryRenderBufferRenderElement<R>>
    where
        R: Renderer + ImportMem,
        R::TextureId: Send + Clone + 'static,
    {
        let now = self.wall();
        let mut switcher = self.switcher.take()?;
        let element = if switcher.visible(now) {
            let tiles = switcher
                .windows()
                .iter()
                .map(|window| Tile {
                    app_id: window_app_id(window),
                    name: self.stream_name(window),
                    title: window_title(window),
                    workspace: (!self.rain.contains(window)).then(|| {
                        self.workspaces
                            .find(window)
                            .map(|index| self.workspaces.label(index))
                            .unwrap_or_else(|| {
                                if self.is_docked(window) { "bar" } else { "" }.to_string()
                            })
                    }),
                })
                .collect();
            let ring = self.panel_ring();
            let (accent, attention, bar) = (
                self.panel_accent(),
                self.panel_attention(),
                self.bar_place(),
            );
            let explorer = &mut self.explorer;
            let frame = crate::panel::Frame {
                size: screen,
                scale,
                time: now,
                accent,
                attention,
                ring,
                bar,
                reduced_motion: false,
            };
            switcher.element(renderer, frame, ring, tiles, &mut |id, px| {
                explorer.app_icon(id, px)
            })
        } else {
            None
        };
        self.switcher = Some(switcher);
        element
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn three() -> Switcher<&'static str> {
        Switcher::start(vec!["a", "b", "c"], true, true, 10.0, false).unwrap()
    }

    #[test]
    fn a_quick_flip_draws_nothing() {
        let switcher = three();
        assert!(!switcher.visible(10.05), "released within 60 ms");
        assert!(switcher.visible(10.2), "held past the moment it takes");
        assert_eq!(
            switcher.finish(End::Release, |_| false),
            Some(Commit::Focus("b")),
            "the flip still lands on the previous window"
        );
        assert!(
            Switcher::start(vec!["a"], true, true, 0.0, false).is_none(),
            "nothing to switch to"
        );
    }

    #[test]
    fn from_a_workspace_of_its_own_the_first_window_is_one_to_go_to() {
        // An empty workspace with two minimised windows: a quick flip brings back the most
        // recent one, and with only one there it can still be brought back.
        let switcher = Switcher::start(vec!["a", "b"], true, false, 0.0, false).unwrap();
        assert_eq!(
            switcher.finish(End::Release, |_| false),
            Some(Commit::Focus("a"))
        );
        let one = Switcher::start(vec!["a"], true, false, 0.0, false).unwrap();
        assert_eq!(one.selected_index(), 0);
        assert!(Switcher::start(Vec::<&str>::new(), true, false, 0.0, false).is_none());
    }

    #[test]
    fn escape_restores_nothing() {
        let mut switcher = three();
        switcher.step(true);
        assert_eq!(*switcher.selected(), "c");
        assert_eq!(switcher.finish(End::Escape, |w| *w == "c"), None);
    }

    #[test]
    fn a_minimised_window_is_restored_only_on_release() {
        let mut switcher = three();
        // Tabbing past the minimised "b" and on round changes nothing but the selection.
        switcher.step(true);
        switcher.step(true);
        switcher.step(false);
        assert_eq!(*switcher.selected(), "c");
        assert_eq!(
            three().finish(End::Release, |w| *w == "b"),
            Some(Commit::Restore("b"))
        );
        assert_eq!(
            switcher.finish(End::Release, |w| *w == "b"),
            Some(Commit::Focus("c"))
        );
        let backwards = Switcher::start(vec!["a", "b", "c"], false, true, 0.0, false).unwrap();
        assert_eq!(
            *backwards.selected(),
            "c",
            "Shift+Tab starts at the far end"
        );
    }

    #[test]
    fn seven_across_then_scrolls() {
        assert_eq!(across(1536, 9), ACROSS);
        assert_eq!(across(1536, 3), 3);
        assert!(across(1024, 9) < ACROSS, "a narrow screen takes fewer");
        let mut scroll = 0;
        for selected in 0..ACROSS {
            scroll = scroll_to_show(scroll, selected, 9, ACROSS);
            assert_eq!(scroll, 0);
        }
        scroll = scroll_to_show(scroll, 7, 9, ACROSS);
        assert_eq!(scroll, 1);
        scroll = scroll_to_show(scroll, 8, 9, ACROSS);
        assert_eq!(scroll, 2);
        scroll = scroll_to_show(scroll, 4, 9, ACROSS);
        assert_eq!(scroll, 2, "still in view");
        assert_eq!(scroll_to_show(scroll, 0, 9, ACROSS), 0, "wrapping round");
    }

    #[test]
    fn a_closed_window_leaves_the_selection_where_it_was() {
        let mut switcher = three();
        switcher.step(true);
        assert!(switcher.forget(&"a"));
        assert_eq!(*switcher.selected(), "c");
        assert!(switcher.forget(&"c"));
        assert_eq!(
            *switcher.selected(),
            "b",
            "the selected one gone: the one before"
        );
        assert!(!switcher.forget(&"b"));
    }
}
