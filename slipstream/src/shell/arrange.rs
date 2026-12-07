//! Super+T held: tiling, floating and gravity's arrangements side by side, each drawn from the
//! workspace's own windows. The strip keeps the three apart with dividers: tiling, where windows
//! go where you put them; floating, where every window floats, new ones too; and the four
//! arrangements gravity makes for itself.
//!
//! A quick Super+T puts the workspace in the arrangement last kept, or back to tiling. Keep Super
//! down and a strip of the arrangements appears — tiling, floating, grid, centre, wide,
//! spotlight — with the one in force selected. Each further
//! T, or ← and →, moves along it, and the workspace takes that arrangement there and then, so
//! what the strip points at is what the screen shows. Letting go of Super keeps it; Esc puts back
//! what was there before Super+T.
//!
//! Like Alt+Tab's switcher, the strip is drawn only once Super has been held a moment, so a quick
//! press flips the arrangement without anything flashing up.

use smithay::{
    backend::renderer::{ImportMem, Renderer, element::memory::MemoryRenderBufferRenderElement},
    utils::{Logical, Point, Rectangle, Size},
};

use crate::{
    gravity::Rung,
    layout::Rect,
    motion::{QUICK, REDUCED_FADE},
    paint::{Painted, Painter},
    panel::{self, DESIGN_PX},
    text::{self, Face, Style},
};

/// The arrangements on the strip, in order.
pub const CHOICES: [Rung; 6] = [
    Rung::Tiling,
    Rung::Floating,
    Rung::Grid,
    Rung::Centre,
    Rung::Wide,
    Rung::Spotlight,
];

/// How long Super must still be held after Super+T before the strip is drawn, in seconds.
pub const APPEAR: f64 = 0.2;

// The strip's measurements, in design pixels.
const TILE_W: f32 = 168.0;
const TILE_GAP: f32 = 10.0;
const INSET: f32 = 14.0;
const LABEL_H: f32 = 34.0;
const PADDING: f32 = 24.0;
const FOOT_H: f32 = 40.0;
/// The row of headings over the tiles: tiling's, floating's, and gravity's over its four.
const HEAD_H: f32 = 44.0;
/// The space between tiling, floating and gravity's arrangements, with a divider down its middle.
const GROUP_GAP: f32 = 44.0;
/// Where gravity's arrangements start along `CHOICES`.
const GRAVITY_AT: usize = 2;
/// The title bar across the top of each window in floating's picture: how high, and its shade.
const TITLE_BAND: f32 = 5.0;
const TITLE_SHADE: u32 = 0x00000080;
/// Room around the strip for its shadow.
const MARGIN: f32 = 64.0;
/// Its lower edge above the bottom of the screen.
const BOTTOM: f32 = 96.0;

/// One window in a picture of an arrangement: where it sits, as fractions of the tiling area,
/// and whether it's the one the arrangement is centred on.
pub type Pane = ([f32; 4], bool);

/// Super+T while it's held.
pub struct Arrange<W> {
    selected: usize,
    /// When Super+T was pressed, on wall time.
    started: f64,
    /// The window the arrangements are centred on, and its workspace.
    pub window: W,
    pub workspace: usize,
    /// What Esc puts back on the workspace: its gravity, its maximised window, and whether it
    /// floated.
    pub before: (crate::gravity::Gravity<W>, Option<W>, bool),
    reduced_motion: bool,
    shown: Option<Look>,
    painted: Option<Painted>,
    /// Each tile, by index, where it was drawn: logical pixels on the screen.
    hits: Vec<(usize, Rectangle<f64, Logical>)>,
}

impl<W> Arrange<W> {
    /// Super+T, with `selected` already in force.
    pub fn start(
        selected: Rung,
        window: W,
        workspace: usize,
        before: (crate::gravity::Gravity<W>, Option<W>, bool),
        now: f64,
        reduced_motion: bool,
    ) -> Self {
        Self {
            selected: CHOICES.iter().position(|r| *r == selected).unwrap_or(0),
            started: now,
            window,
            workspace,
            before,
            reduced_motion,
            shown: None,
            painted: None,
            hits: Vec::new(),
        }
    }

    /// Another T, or an arrow: the selection moves one along, wrapping. Returns the new choice.
    pub fn step(&mut self, forward: bool) -> Rung {
        let count = CHOICES.len();
        self.selected = if forward {
            (self.selected + 1) % count
        } else {
            (self.selected + count - 1) % count
        };
        CHOICES[self.selected]
    }

    /// A tile clicked: that arrangement, if there is one at `index`.
    pub fn select(&mut self, index: usize) -> Option<Rung> {
        let rung = *CHOICES.get(index)?;
        self.selected = index;
        Some(rung)
    }

    /// Whether Super has been held long enough for the strip to be drawn.
    pub fn visible(&self, now: f64) -> bool {
        now - self.started >= APPEAR
    }

    /// The tile under a point in logical pixels on the screen, if the strip is showing it.
    pub fn tile_at(&self, pos: Point<f64, Logical>) -> Option<usize> {
        self.hits
            .iter()
            .find(|(_, area)| area.contains(pos))
            .map(|(index, _)| *index)
    }

    /// The strip, centred near the bottom of a screen `screen` big, with a picture of each
    /// arrangement in `pictures`, in the order of `CHOICES`.
    pub fn element<R>(
        &mut self,
        renderer: &mut R,
        frame: crate::panel::Frame,
        ring: u32,
        pictures: Vec<Vec<Pane>>,
        key: String,
    ) -> Option<MemoryRenderBufferRenderElement<R>>
    where
        R: Renderer + ImportMem,
        R::TextureId: Send + Clone + 'static,
    {
        let (screen, scale, now) = (frame.size, frame.scale, frame.time);
        let look = Look {
            pictures,
            selected: self.selected,
            aspect: screen.h as f32 / screen.w.max(1) as f32,
            scale,
            ring,
            key,
        };
        if self.shown.as_ref() != Some(&look) {
            self.painted = paint(&look);
            self.shown = Some(look);
        }
        let painted = self.painted.as_ref()?;
        let at = Point::<f64, Logical>::from((
            ((screen.w - painted.logical.w) / 2) as f64,
            (screen.h - painted.logical.h + ((MARGIN - BOTTOM) * DESIGN_PX) as i32).max(0) as f64,
        ));
        let tile_h = self.shown.as_ref().map_or(0.0, tile_h);
        self.hits = (0..CHOICES.len())
            .map(|index| {
                let x = tile_x(index);
                let y = MARGIN + PADDING + HEAD_H;
                (
                    index,
                    Rectangle::new(
                        (at.x + (x * DESIGN_PX) as f64, at.y + (y * DESIGN_PX) as f64).into(),
                        ((TILE_W * DESIGN_PX) as f64, (tile_h * DESIGN_PX) as f64).into(),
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

/// Everything the strip's picture depends on.
#[derive(Debug, Clone, PartialEq)]
struct Look {
    pictures: Vec<Vec<Pane>>,
    selected: usize,
    /// The screen's height over its width, which each picture keeps.
    aspect: f32,
    scale: f64,
    ring: u32,
    /// Gravity's key, without Super: each further press takes the next arrangement.
    key: String,
}

/// A tile's height: the picture at the screen's shape, and the name under it.
fn tile_h(look: &Look) -> f32 {
    INSET + picture_h(look) + LABEL_H
}

fn picture_h(look: &Look) -> f32 {
    ((TILE_W - 2.0 * INSET) * look.aspect).clamp(60.0, 140.0)
}

fn name(rung: Rung) -> &'static str {
    match rung {
        Rung::Tiling => "Tiling",
        Rung::Floating => "Floating",
        Rung::Grid => "Grid",
        Rung::Centre => "Centre",
        Rung::Wide => "Wide",
        Rung::Spotlight => "Spotlight",
        Rung::Orbit => "Orbit",
        Rung::Distant => "Distant",
    }
}

/// Where tile `index` starts across the strip: tiling first, then floating after a gap, then
/// gravity's four after another.
fn tile_x(index: usize) -> f32 {
    let gaps = index.min(GRAVITY_AT) as f32 * (GROUP_GAP - TILE_GAP);
    MARGIN + PADDING + index as f32 * (TILE_W + TILE_GAP) + gaps
}

fn paint(look: &Look) -> Option<Painted> {
    let card_w = tile_x(CHOICES.len() - 1) + TILE_W + PADDING - MARGIN;
    let tile_h = tile_h(look);
    let card_h = 2.0 * PADDING + HEAD_H + tile_h + FOOT_H;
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

    // The headings, each with a line on what it means, and the divider between them.
    let heading = panel::section_style();
    let note = Style::new(Face::Body, 12.5, panel::HINT);
    let top = MARGIN + PADDING + 6.0;
    p.text("TILING", tile_x(0), top, &heading);
    p.text("you place the windows", tile_x(0), top + 17.0, &note);
    p.text("FLOATING", tile_x(1), top, &heading);
    p.text("free, over each other", tile_x(1), top + 17.0, &note);
    p.text("GRAVITY", tile_x(GRAVITY_AT), top, &heading);
    p.text(
        "the windows place themselves",
        tile_x(GRAVITY_AT),
        top + 17.0,
        &note,
    );
    for group in [1, GRAVITY_AT] {
        let divider = tile_x(group) - GROUP_GAP / 2.0;
        p.fill(
            divider - 0.5,
            MARGIN + PADDING,
            1.0,
            HEAD_H + tile_h,
            0.0,
            panel::DIVIDER,
        );
    }

    let label = Style::new(Face::Body, 14.0, panel::INK);
    let (pw, ph) = (TILE_W - 2.0 * INSET, picture_h(look));
    for (index, rung) in CHOICES.iter().enumerate() {
        let x = tile_x(index);
        let y = MARGIN + PADDING + HEAD_H;
        if index == look.selected {
            let fill = panel::selection_fill(look.ring);
            p.fill(x, y, TILE_W, tile_h, panel::TILE_RADIUS, fill);
            panel::focus_ring(&mut p, x, y, TILE_W, tile_h, panel::TILE_RADIUS, look.ring);
        } else {
            p.fill(x, y, TILE_W, tile_h, panel::TILE_RADIUS, panel::TILE);
        }
        let (px, py) = (x + INSET, y + INSET);
        for &([nx, ny, nw, nh], centre) in look.pictures.get(index).into_iter().flatten() {
            // A hair of gap between panes, whatever the real gaps come to at this size.
            let (wx, wy) = (px + nx * pw + 1.0, py + ny * ph + 1.0);
            let (ww, wh) = ((nw * pw - 2.0).max(2.0), (nh * ph - 2.0).max(2.0));
            let fill = if centre {
                (look.ring & 0xffffff00) | 0x99
            } else {
                panel::QUIET_LIT
            };
            p.fill(wx, wy, ww, wh, 3.0, fill);
            // Floating windows wear title bars: a darker band across each one's top.
            if *rung == Rung::Floating {
                p.fill(wx, wy, ww, TITLE_BAND.min(wh), 3.0, TITLE_SHADE);
            }
        }
        let text = name(*rung);
        let w = text::width(text, &label);
        p.text(
            text,
            x + (TILE_W - w) / 2.0,
            y + INSET + ph + LABEL_H / 2.0,
            &label,
        );
    }

    // The keys, right-aligned along the foot, as on every panel.
    let right = MARGIN + card_w - PADDING;
    let centre = MARGIN + PADDING + HEAD_H + tile_h + FOOT_H / 2.0 + 4.0;
    let start = panel::key_hint(&mut p, right, centre, &["Esc"], "put it back");
    let start = panel::key_hint(
        &mut p,
        start - panel::HINT_GAP,
        centre,
        &["Super"],
        "let go to keep",
    );
    panel::key_hint(
        &mut p,
        start - panel::HINT_GAP,
        centre,
        &[&look.key, "←", "→"],
        "choose",
    );

    Some(Painted::from_painter(p, logical, look.scale))
}

/// A picture of `rects` in `area`, as fractions of it, with `centre` marked.
pub fn picture<W: PartialEq>(rects: &[(W, Rect)], area: Rect, centre: Option<&W>) -> Vec<Pane> {
    let (w, h) = (area.w.max(1) as f32, area.h.max(1) as f32);
    rects
        .iter()
        .map(|(window, rect)| {
            (
                [
                    (rect.x - area.x) as f32 / w,
                    (rect.y - area.y) as f32 / h,
                    rect.w as f32 / w,
                    rect.h as f32 / h,
                ],
                centre == Some(window),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gravity::Gravity;

    fn arrange() -> Arrange<&'static str> {
        Arrange::start(
            Rung::Centre,
            "a",
            0,
            (Gravity::default(), None, false),
            0.0,
            false,
        )
    }

    #[test]
    fn tapping_walks_the_strip_and_wraps() {
        let mut arrange = arrange();
        assert_eq!(arrange.step(true), Rung::Wide);
        assert_eq!(arrange.step(true), Rung::Spotlight);
        assert_eq!(arrange.step(true), Rung::Tiling);
        assert_eq!(arrange.step(true), Rung::Floating);
        assert_eq!(arrange.step(true), Rung::Grid);
        assert_eq!(arrange.step(false), Rung::Floating);
        assert_eq!(arrange.step(false), Rung::Tiling);
        assert_eq!(arrange.step(false), Rung::Spotlight);
    }

    #[test]
    fn nothing_shows_for_a_quick_press() {
        let arrange = arrange();
        assert!(!arrange.visible(APPEAR / 2.0));
        assert!(arrange.visible(APPEAR));
    }

    #[test]
    fn a_picture_is_in_fractions_of_the_area() {
        let area = Rect {
            x: 100,
            y: 50,
            w: 1000,
            h: 500,
        };
        let rects = [(
            "a",
            Rect {
                x: 600,
                y: 50,
                w: 500,
                h: 250,
            },
        )];
        assert_eq!(
            picture(&rects, area, Some(&"a")),
            vec![([0.5, 0.0, 0.5, 0.5], true)]
        );
    }
}
