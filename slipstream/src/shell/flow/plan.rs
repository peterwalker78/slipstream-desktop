//! A drawer's plan: how its glass appears, the order its pieces come and go in, how far each has
//! grown and the crops it is drawn as. Nothing here draws; the drawer turns each frame's plan into
//! elements.

use smithay::utils::{Logical, Point, Rectangle, Size};

use crate::{anim::Easing, motion::REDUCED_FADE};

/// The bare card's glass appears where it rests over this long.
const GLASS: f64 = 0.12;
/// The pieces start coming in this long after the panel opens, one after another in reading
/// order, their starts spread across `CONTENT` so that each takes `SPAN` of it.
const START: f64 = 0.05;
const CONTENT: f64 = 0.3;
const SPAN: f64 = 0.45;
/// Everything has landed this long after opening.
const LANDED: f64 = START + CONTENT;
/// Closing is the opening run backwards, so it takes as long: the pieces power down last in,
/// first out, and the glass goes after them. Only the paint lingers: input goes to what's
/// underneath the moment it closes.
const CLOSE: f64 = LANDED;
/// The most the first frame of a way in or out moves it on, in seconds: that frame paints the
/// panel and can be slow, and the motion should start from its start rather than skip ahead.
const MOST_STEP: f64 = 0.034;

/// Each piece grows from `GROW_FROM` of its size to all of it.
const GROW_FROM: f64 = 0.82;
/// A piece is a picture on a tube while it powers up or down: fully so for the first `TUBE_HOLD`
/// of its way, settling to clean by `TUBE_CLEAN`, so a piece at rest is pristine.
const TUBE_HOLD: f64 = 0.55;
const TUBE_CLEAN: f64 = 0.95;
/// More pieces than this and the picture comes in whole.
pub const MOST_PIECES: usize = 32;

/// How much of a panel shows: its opacity, how far its bare card's glass has appeared, 0 to 1,
/// and whether it comes in piece by piece at all, which it doesn't with reduced motion.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Look {
    pub alpha: f32,
    pub glass: f32,
    pub lit: bool,
}

/// Nothing shown.
const GONE: Look = Look {
    alpha: 0.0,
    glass: 0.0,
    lit: false,
};

impl Default for Look {
    fn default() -> Self {
        GONE
    }
}

fn in_out(t: f64) -> f64 {
    Easing::InOutCubic.at(t.clamp(0.0, 1.0))
}

/// How far the glass has appeared `since` seconds into an opening, on its own.
fn glass(since: f64) -> f32 {
    in_out(since / GLASS) as f32
}

/// A panel's way in, `since` seconds after it opened, from `from`.
fn opening_look(since: f64, from: Look, reduced_motion: bool) -> Look {
    if reduced_motion {
        let way = (since / REDUCED_FADE).clamp(0.0, 1.0) as f32;
        Look {
            alpha: way + from.alpha * (1.0 - way),
            glass: 1.0,
            lit: false,
        }
    } else {
        Look {
            alpha: 1.0,
            glass: from.glass + (1.0 - from.glass) * glass(since),
            lit: true,
        }
    }
}

/// A closing, `since` seconds in, from what was drawn when it closed: the opening run backwards,
/// or with reduced motion only a fade, no longer than `REDUCED_FADE`. `None` once it has gone.
fn closing_look(from: Look, since: f64, reduced_motion: bool) -> Option<Look> {
    let length = if reduced_motion { REDUCED_FADE } else { CLOSE };
    let t = since / length;
    if t >= 1.0 {
        return None;
    }
    let t = t.max(0.0);
    Some(if reduced_motion {
        Look {
            alpha: from.alpha * (1.0 - t) as f32,
            lit: false,
            ..from
        }
    } else {
        Look {
            glass: from.glass * glass(CLOSE - since),
            lit: true,
            ..from
        }
    })
}

/// Where the piece `order`th in line of `count` starts, as a share of the pieces' time: the first
/// at once, the last with just `SPAN` of it left.
fn piece_start(order: usize, count: usize) -> f64 {
    if count <= 1 {
        0.0
    } else {
        order as f64 / (count - 1) as f64 * (1.0 - SPAN)
    }
}

/// How far the piece `order`th in reading order of `count` is through its way in, 0 to 1, `since`
/// seconds into an opening.
fn way_in(order: usize, count: usize, since: f64) -> f64 {
    let pieces = ((since - START) / CONTENT).clamp(0.0, 1.0);
    ((pieces - piece_start(order, count)) / SPAN).clamp(0.0, 1.0)
}

/// How far the piece `order`th in reading order of `count` still is from gone, 1 to 0, `since`
/// seconds into a closing: its way in, run backwards.
fn way_out(order: usize, count: usize, since: f64) -> f64 {
    way_in(order, count, CLOSE - since)
}

/// How much of a picture on a tube a piece `way` through its way in or out still is: all of it
/// at first, nothing once it has landed.
fn tube(way: f64) -> f32 {
    if way <= 0.0 {
        return 0.0;
    }
    let t = ((way - TUBE_HOLD) / (TUBE_CLEAN - TUBE_HOLD)).clamp(0.0, 1.0);
    (1.0 - t * t * (3.0 - 2.0 * t)) as f32
}

/// How far a piece has grown, from `from` when the opening started, `way` through its way in.
fn grown_opening(from: f32, way: f64) -> f32 {
    from + (1.0 - from) * Easing::OutCubic.at(way) as f32
}

/// How far a piece has grown, from `from` when the closing started, with `way` of it left: the
/// opening's ease run backwards.
fn grown_closing(from: f32, way: f64) -> f32 {
    from * Easing::OutCubic.at(way) as f32
}

/// The order pieces come in, reading the way text does: rows from the top, each from the left.
/// A piece whose top is within `ROW` of the first in a row is in that row. `line` gets the pieces
/// in that order, and `order` each piece's place in it.
fn reading_order(rects: &[Rectangle<f64, Logical>], line: &mut Vec<usize>, order: &mut Vec<usize>) {
    const ROW: f64 = 16.0;
    line.clear();
    line.extend(0..rects.len());
    line.sort_by(|&a, &b| rects[a].loc.y.total_cmp(&rects[b].loc.y));
    let mut start = 0;
    while start < line.len() {
        let top = rects[line[start]].loc.y;
        let end = start
            + line[start..]
                .iter()
                .take_while(|&&n| rects[n].loc.y - top < ROW)
                .count();
        line[start..end].sort_by(|&a, &b| rects[a].loc.x.total_cmp(&rects[b].loc.x));
        start = end;
    }
    order.clear();
    order.resize(rects.len(), 0);
    for (place, &n) in line.iter().enumerate() {
        order[n] = place;
    }
}

/// The pieces a picture comes in as: `rects`, those it was painted with, or `whole`, its card,
/// if it has none or too many.
pub(super) fn pieces<'a>(
    rects: &'a [Rectangle<f64, Logical>],
    whole: &'a [Rectangle<f64, Logical>; 1],
) -> &'a [Rectangle<f64, Logical>] {
    if rects.is_empty() || rects.len() > MOST_PIECES {
        whole
    } else {
        rects
    }
}

/// How the panel is moving: opening or closing, and how long since it started.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Way {
    Opening { since: f64 },
    Closing { since: f64 },
}

/// A panel as drawn this frame: how much of it shows, and whether it has settled, which is when
/// anything laid over it, such as the explorer's caret, can be drawn too.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reveal {
    pub(super) look: Look,
    way: Way,
}

impl Reveal {
    fn new(look: Look, way: Way) -> Self {
        Self { look, way }
    }

    /// Its opacity.
    pub fn alpha(&self) -> f32 {
        self.look.alpha
    }

    /// Whether it is drawn as its own picture: settled, or fading with reduced motion.
    pub fn whole(&self) -> bool {
        !self.look.lit || self.settled()
    }

    pub fn settled(&self) -> bool {
        match self.way {
            Way::Opening { since } => self.look.alpha >= 1.0 && (!self.look.lit || since >= LANDED),
            Way::Closing { .. } => false,
        }
    }
}

/// A drawer going back in: when the close started on the clock it is drawn by, which the first
/// frame after it fills in.
struct Closing {
    started: Option<f64>,
}

/// A drawer's way in and out. It opens from nothing, or from wherever a close it interrupts has
/// got to, and closes by running its opening backwards.
#[derive(Default)]
pub(super) struct Plan {
    /// When it opened, on the clock it is drawn by; a card opens on the first frame it is drawn.
    opened: Option<f64>,
    /// What the opening starts from, and what was last drawn.
    from: Look,
    drawn: Look,
    /// Each piece's growth as the way in or out started, and as last drawn, 0 to 1.
    from_grown: Vec<f32>,
    grown: Vec<f32>,
    /// The pieces in reading order, and each piece's place in it, worked out once per picture.
    line: Vec<usize>,
    order: Vec<usize>,
    /// The picture the reading order was worked out for.
    serial: u64,
    /// The card where it rests, as last revealed.
    card: Rectangle<f64, Logical>,
    closing: Option<Closing>,
    /// How far behind the clock the motion runs, after a slow first frame.
    lag: Option<f64>,
}

impl Plan {
    /// Opens at `now`: from where it is drawn if it was still going back in, otherwise from
    /// nothing.
    pub fn open(&mut self, now: f64) {
        self.opened = Some(now);
        self.lag = None;
        if self.closing.take().is_some() {
            self.from = self.drawn;
            self.from_grown.clone_from(&self.grown);
        } else {
            self.from = GONE;
            self.from_grown.iter_mut().for_each(|grown| *grown = 0.0);
            self.grown.iter_mut().for_each(|grown| *grown = 0.0);
        }
    }

    /// Closes, taking back what it last drew if `drew` says it drew anything. Closing again
    /// while it goes changes nothing. Returns whether it goes.
    pub fn close(&mut self, drew: bool) -> bool {
        if self.closing.is_some() {
            return true;
        }
        self.lag = None;
        self.opened = None;
        self.from = self.drawn;
        self.from_grown.clone_from(&self.grown);
        if !drew || self.drawn.alpha <= 0.0 {
            self.drawn = GONE;
            return false;
        }
        self.closing = Some(Closing { started: None });
        true
    }

    /// Whether it is still going after closing.
    pub fn closing(&self) -> bool {
        self.closing.is_some()
    }

    /// Takes it as drawn `since` seconds after it opened, without drawing it.
    #[cfg(test)]
    pub fn drawn_at(&mut self, since: f64, reduced_motion: bool) {
        self.drawn = opening_look(since, self.from, reduced_motion);
    }

    /// `raw` seconds into a way in or out by the clock, less what a slow first frame held up.
    fn pace(&mut self, raw: f64) -> f64 {
        let lag = *self.lag.get_or_insert((raw - MOST_STEP).max(0.0));
        (raw - lag).max(0.0)
    }

    /// Where the opening has got to at `now`, for a card at `card`.
    pub fn reveal(
        &mut self,
        now: f64,
        reduced_motion: bool,
        card: Rectangle<f64, Logical>,
    ) -> Reveal {
        let opened = *self.opened.get_or_insert(now);
        let since = self.pace(now - opened);
        let look = opening_look(since, self.from, reduced_motion);
        self.drawn = look;
        self.card = card;
        Reveal::new(look, Way::Opening { since })
    }

    /// How it shows at `now` while it goes. `None` once it has gone.
    pub fn closing_reveal(&mut self, now: f64, reduced_motion: bool) -> Option<Reveal> {
        let closing = self.closing.as_mut()?;
        let started = *closing.started.get_or_insert(now);
        let since = self.pace(now - started);
        match closing_look(self.from, since, reduced_motion) {
            Some(look) => {
                self.drawn = look;
                Some(Reveal::new(look, Way::Closing { since }))
            }
            None => {
                self.closing = None;
                self.drawn = GONE;
                self.grown.iter_mut().for_each(|grown| *grown = 0.0);
                None
            }
        }
    }

    /// The card where it rests, as last revealed.
    pub fn card(&self) -> Rectangle<f64, Logical> {
        self.card
    }

    /// Works out how far each of `rects`, the pieces of the picture `serial`, has grown as
    /// `reveal` says, and returns how far they have grown on the whole. Drawn whole, every piece
    /// has.
    pub fn grow(&mut self, reveal: &Reveal, rects: &[Rectangle<f64, Logical>], serial: u64) -> f32 {
        let count = rects.len();
        if reveal.whole() {
            // Settled, every piece of what is drawn now is whole, however many the picture has
            // come to since it opened, so that a close takes all of them back.
            if reveal.look.lit {
                self.grown.clear();
                self.grown.resize(count, 1.0);
            }
            return 1.0;
        }
        if self.serial != serial {
            self.serial = serial;
            self.order.clear();
        }
        if self.order.len() != count {
            reading_order(rects, &mut self.line, &mut self.order);
        }
        self.grown.resize(count, 0.0);
        self.from_grown.resize(count, 0.0);
        let mut total = 0.0;
        for n in 0..count {
            let order = self.order[n];
            let grown = match reveal.way {
                Way::Opening { since } => {
                    grown_opening(self.from_grown[n], way_in(order, count, since))
                }
                Way::Closing { since } => {
                    grown_closing(self.from_grown[n], way_out(order, count, since))
                }
            };
            self.grown[n] = grown;
            total += grown;
        }
        (total / count.max(1) as f32).clamp(0.0, 1.0)
    }

    /// How far each piece has grown, as last worked out.
    pub fn grown(&self) -> &[f32] {
        &self.grown
    }

    /// How much of a picture on a tube piece `n` still is, as `reveal` says.
    pub fn tube(&self, reveal: &Reveal, n: usize) -> f32 {
        let (order, count) = (self.order[n], self.order.len());
        tube(match reveal.way {
            Way::Opening { since } => way_in(order, count, since),
            Way::Closing { since } => way_out(order, count, since),
        })
    }
}

/// A piece this frame: its box in the picture, how far it has grown, and the picture's corner
/// where it rests.
#[derive(Debug, Clone, Copy)]
pub(super) struct Piece {
    pub rect: Rectangle<f64, Logical>,
    pub grown: f32,
    pub at: Point<f64, Logical>,
}

/// Part of a picture drawn somewhere: its box in the picture, in logical pixels, and where on the
/// screen and how big it is drawn.
#[derive(Debug, Clone, Copy)]
pub(super) struct Crop {
    pub from: Rectangle<f64, Logical>,
    pub at: Point<f64, Logical>,
    pub size: Size<f64, Logical>,
}

impl Crop {
    /// A whole picture `logical` big with its corner at `at`.
    pub fn whole(logical: Size<i32, Logical>, at: Point<f64, Logical>) -> Self {
        let size = Size::<f64, Logical>::from((logical.w as f64, logical.h as f64));
        Self {
            from: Rectangle::from_size(size),
            at,
            size,
        }
    }
}

impl Piece {
    /// The piece at its size, about its middle where it rests.
    pub fn crop(&self) -> Crop {
        let k = GROW_FROM + (1.0 - GROW_FROM) * self.grown as f64;
        let size = Size::<f64, Logical>::from((self.rect.size.w * k, self.rect.size.h * k));
        let middle =
            self.at + self.rect.loc + Point::from((self.rect.size.w / 2.0, self.rect.size.h / 2.0));
        Crop {
            from: self.rect,
            at: middle - Point::from((size.w / 2.0, size.h / 2.0)),
            size,
        }
    }
}

/// The card in a picture `size` big with its corner at `at`: `margin` in from its top and sides,
/// and `margin + below` up from its foot, all in design pixels.
pub fn card_in(
    at: Point<f64, Logical>,
    size: Size<i32, Logical>,
    margin: f32,
    below: f32,
) -> Rectangle<f64, Logical> {
    let px = crate::panel::DESIGN_PX as f64;
    let (margin, below) = (margin as f64 * px, below as f64 * px);
    Rectangle::new(
        (at.x + margin, at.y + margin).into(),
        (
            size.w as f64 - 2.0 * margin,
            size.h as f64 - 2.0 * margin - below,
        )
            .into(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A panel's pieces: two rows of two tiles and a footer.
    fn tiled() -> Vec<Rectangle<f64, Logical>> {
        [
            (20.0, 20.0, 120.0, 80.0),
            (160.0, 20.0, 120.0, 80.0),
            (20.0, 120.0, 120.0, 80.0),
            (160.0, 120.0, 120.0, 80.0),
            (20.0, 320.0, 260.0, 40.0),
        ]
        .map(|(x, y, w, h)| Rectangle::new((x, y).into(), (w, h).into()))
        .to_vec()
    }

    fn card() -> Rectangle<f64, Logical> {
        Rectangle::new((110.0, 50.0).into(), (280.0, 360.0).into())
    }

    /// A frame of `plan` at `time` with `rects` the pieces of picture `serial`, as the drawer
    /// works it out before drawing it.
    fn frame_of(
        plan: &mut Plan,
        rects: &[Rectangle<f64, Logical>],
        serial: u64,
        time: f64,
        reduced_motion: bool,
    ) -> Option<Reveal> {
        let reveal = if plan.closing() {
            plan.closing_reveal(time, reduced_motion)?
        } else {
            plan.reveal(time, reduced_motion, card())
        };
        plan.grow(&reveal, rects, serial);
        Some(reveal)
    }

    /// A frame of the tiled picture.
    fn step(plan: &mut Plan, time: f64, reduced_motion: bool) -> Option<Reveal> {
        frame_of(plan, &tiled(), 1, time, reduced_motion)
    }

    #[test]
    fn the_glass_appears_where_the_card_rests_in_about_an_eighth_of_a_second() {
        let gone = GONE;
        assert_eq!(opening_look(0.0, gone, false).glass, 0.0);
        assert_eq!(opening_look(GLASS, gone, false).glass, 1.0);
        let mut last = -1.0;
        for n in 0..=20 {
            let glass = opening_look(GLASS * n as f64 / 20.0, gone, false).glass;
            assert!(glass >= last, "{glass} after {last}");
            last = glass;
        }
        const {
            assert!(
                GLASS < START + CONTENT * SPAN,
                "the glass is there before the first piece lands"
            )
        };
    }

    #[test]
    fn pieces_come_in_in_reading_order_top_left_first() {
        // Two rows of three, recorded out of order, and a footer.
        let rects = [
            Rectangle::new((120.0, 70.0).into(), (50.0, 40.0).into()),
            Rectangle::new((10.0, 10.0).into(), (50.0, 40.0).into()),
            Rectangle::new((10.0, 140.0).into(), (170.0, 20.0).into()),
            Rectangle::new((65.0, 12.0).into(), (50.0, 40.0).into()),
            Rectangle::new((10.0, 70.0).into(), (50.0, 40.0).into()),
            Rectangle::new((120.0, 8.0).into(), (50.0, 40.0).into()),
        ];
        let (mut line, mut order) = (Vec::new(), Vec::new());
        reading_order(&rects, &mut line, &mut order);
        assert_eq!(order, [4, 0, 5, 1, 3, 2]);
        assert_eq!(line, [1, 3, 5, 4, 0, 2]);
    }

    #[test]
    fn pieces_start_as_the_glass_appears_and_have_all_landed_soon_after() {
        let count = 12;
        let piece = SPAN * CONTENT;
        assert_eq!(way_in(0, count, START), 0.0);
        assert!(way_in(0, count, START + 0.01) > 0.0);
        let last = START + CONTENT * (1.0 - SPAN);
        assert!(way_in(count - 1, count, last) < 1e-9);
        for order in 0..count {
            let start = START + CONTENT * piece_start(order, count);
            assert!(way_in(order, count, start + piece + 1e-9) > 1.0 - 1e-9);
            assert!(way_in(order, count, start + piece * 0.9) < 1.0);
            assert!(way_in(order, count, LANDED) > 1.0 - 1e-9);
        }
        assert_eq!(grown_opening(0.4, 0.0), 0.4);
    }

    #[test]
    fn a_piece_is_a_tube_while_it_powers_up_or_down_and_clean_once_landed() {
        assert_eq!(tube(0.0), 0.0, "not there yet");
        assert_eq!(tube(0.01), 1.0);
        assert_eq!(tube(TUBE_HOLD), 1.0, "held over most of its way");
        assert!(tube((TUBE_HOLD + TUBE_CLEAN) / 2.0) < 1.0);
        assert_eq!(tube(TUBE_CLEAN), 0.0);
        assert_eq!(tube(1.0), 0.0, "pristine at rest");
    }

    #[test]
    fn closing_is_the_opening_run_backwards() {
        let settled = opening_look(LANDED, GONE, false);
        for n in 0..35 {
            let since = CLOSE * n as f64 / 35.0;
            let closing = closing_look(settled, since, false).unwrap();
            let opening = opening_look(CLOSE - since, GONE, false);
            assert!(
                (closing.glass - opening.glass).abs() < 1e-6,
                "glass at {since}"
            );
            for order in 0..5 {
                assert_eq!(way_out(order, 5, since), way_in(order, 5, CLOSE - since));
            }
        }
        assert_eq!(
            closing_look(settled, CLOSE, false),
            None,
            "gone once run back"
        );
        // A piece shrinks on the ease it grew on, run backwards.
        for n in 0..=10 {
            let way = n as f64 / 10.0;
            assert_eq!(grown_closing(1.0, way), grown_opening(0.0, way));
        }
    }

    #[test]
    fn closing_the_pieces_go_last_in_first_out_and_the_glass_goes_last() {
        let mut plan = Plan::default();
        plan.open(0.0);
        let mut t = 0.0;
        while !step(&mut plan, t, false).unwrap().settled() {
            t += 0.017;
        }
        assert!(plan.close(true));
        let mut gone_at = [f64::NAN; 5];
        let mut glass_went = f64::NAN;
        for n in 0..=60 {
            let since = n as f64 * 0.01;
            let Some(reveal) = step(&mut plan, 10.0 + since, false) else {
                break;
            };
            for (piece, grown) in plan.grown().iter().enumerate() {
                if *grown == 0.0 && gone_at[piece].is_nan() {
                    gone_at[piece] = since;
                }
            }
            if reveal.look.glass < 1.0 && glass_went.is_nan() {
                glass_went = since;
            }
        }
        // The footer goes first, then the second row right to left, then the first.
        let mut by_time: Vec<usize> = (0..5).collect();
        by_time.sort_by(|&a, &b| gone_at[a].total_cmp(&gone_at[b]).then(b.cmp(&a)));
        assert_eq!(by_time, [4, 3, 2, 1, 0], "{gone_at:?}");
        assert!(
            glass_went >= gone_at[4],
            "the glass stays until the pieces have started going"
        );
    }

    #[test]
    fn a_closed_panel_lets_go_at_once_and_only_its_picture_goes() {
        let mut plan = Plan::default();
        plan.open(0.0);
        plan.drawn_at(LANDED, false);
        assert_eq!(plan.drawn.glass, 1.0);
        assert!(plan.close(true), "closing waits for nothing");
        assert!(plan.closing());
        assert_eq!(plan.closing_reveal(5.0, false).unwrap().look.glass, 1.0);
        let late = plan
            .closing_reveal(5.0 + CLOSE - GLASS / 2.0, false)
            .unwrap();
        assert_eq!(late.alpha(), 1.0, "the glass goes, the panel never fades");
        assert!(late.look.glass > 0.0 && late.look.glass < 1.0);
        assert_eq!(plan.closing_reveal(5.0 + CLOSE + 0.001, false), None);
        assert!(!plan.closing(), "and then the picture is let go");
    }

    #[test]
    fn a_panel_closed_before_it_was_drawn_has_nothing_to_take_back() {
        let mut plan = Plan::default();
        plan.open(0.0);
        assert!(!plan.close(true));
        assert!(!plan.close(false));
    }

    #[test]
    fn a_panel_opens_closes_and_reopens_mid_close_from_what_was_drawn() {
        let mut plan = Plan::default();
        plan.open(10.0);
        let first = step(&mut plan, 10.0, false).unwrap();
        assert_eq!(first.look.glass, 0.0, "it starts from nothing");
        let mut t = 10.0;
        while !step(&mut plan, t, false).unwrap().settled() {
            t += 0.017;
            assert!(t < 10.5, "it settles");
        }
        assert!(plan.grown.iter().all(|&grown| grown == 1.0));
        // Closed, then reopened most of the way through.
        assert!(plan.close(true));
        let mut drawn = None;
        for n in 0..17 {
            drawn = step(&mut plan, 20.0 + n as f64 * 0.017, false);
        }
        let drawn = drawn.unwrap();
        let shrunk = plan.grown.clone();
        assert!(drawn.look.glass < 1.0 && drawn.look.glass > 0.0);
        assert!(shrunk.iter().any(|&grown| grown < 1.0), "pieces were going");
        plan.open(30.0);
        assert!(!plan.closing());
        let again = step(&mut plan, 30.0, false).unwrap();
        assert_eq!(
            again.look.glass, drawn.look.glass,
            "the glass carries on from where it was"
        );
        assert_eq!(plan.from_grown, shrunk, "and so does each piece");
        let mut t = 30.0;
        while !step(&mut plan, t, false).unwrap().settled() {
            t += 0.017;
            assert!(t < 30.5);
        }
    }

    #[test]
    fn pieces_painted_after_it_settled_go_with_the_rest() {
        let mut plan = Plan::default();
        plan.open(0.0);
        let mut t = 0.0;
        while !step(&mut plan, t, false).unwrap().settled() {
            t += 0.017;
        }
        // Repainted while open, with two more pieces than it opened with.
        let mut more = tiled();
        more.push(Rectangle::new((20.0, 220.0).into(), (120.0, 80.0).into()));
        more.push(Rectangle::new((160.0, 220.0).into(), (120.0, 80.0).into()));
        frame_of(&mut plan, &more, 2, t + 0.5, false).unwrap();
        assert!(plan.close(true));
        let going = frame_of(&mut plan, &more, 2, 5.0, false).unwrap();
        assert!(!going.whole());
        assert_eq!(plan.grown().len(), more.len());
        assert!(
            plan.grown().iter().all(|&grown| grown > 0.9),
            "every piece starts back from whole: {:?}",
            plan.grown()
        );
    }

    #[test]
    fn the_first_slow_frame_holds_the_motion_up_and_the_rest_keep_to_the_clock() {
        let mut plan = Plan::default();
        plan.open(0.0);
        // The first frame took a tenth of a second to paint.
        assert_eq!(plan.pace(0.1), MOST_STEP);
        // After it, a frame moves it on by however long that frame took, even a slow one.
        assert!((plan.pace(0.117) - (MOST_STEP + 0.017)).abs() < 1e-12);
        assert!((plan.pace(0.217) - (MOST_STEP + 0.117)).abs() < 1e-12);
        plan.open(1.0);
        assert_eq!(
            plan.pace(0.005),
            0.005,
            "a fresh opening starts from the start"
        );
    }

    #[test]
    fn a_drawer_never_moves_each_piece_grows_about_its_own_middle_where_it_rests() {
        let at = Point::<f64, Logical>::from((100.0, 40.0));
        let rect = Rectangle::new((20.0, 20.0).into(), (120.0, 80.0).into());
        for grown in [0.0, 0.5, 1.0] {
            let crop = Piece { rect, grown, at }.crop();
            let middle = crop.at + Point::from((crop.size.w / 2.0, crop.size.h / 2.0));
            assert_eq!(middle, Point::from((180.0, 100.0)), "at {grown}");
            assert_eq!(crop.from, rect, "the whole piece, never cut off");
        }
        let whole = Piece {
            rect,
            grown: 1.0,
            at,
        }
        .crop();
        assert_eq!(whole.size, rect.size);
    }

    #[test]
    fn every_drawer_effect_has_a_reduced_motion_version_that_follows_the_setting() {
        // Opening: no glass appearing, no pieces; a fade no longer than the short one.
        let mut plan = Plan::default();
        plan.open(0.0);
        step(&mut plan, 0.0, true);
        let half = step(&mut plan, REDUCED_FADE / 2.0, true).unwrap();
        assert_eq!(
            (half.alpha(), half.look.glass, half.look.lit),
            (0.5, 1.0, false)
        );
        assert!(half.whole(), "drawn as its own picture");
        assert!(step(&mut plan, REDUCED_FADE, true).unwrap().settled());
        // Closing: the same short fade.
        plan.close(true);
        assert_eq!(plan.closing_reveal(0.0, true).unwrap().alpha(), 1.0);
        let going = plan.closing_reveal(REDUCED_FADE / 2.0, true).unwrap();
        assert_eq!((going.alpha(), going.look.lit), (0.5, false));
        assert_eq!(plan.closing_reveal(REDUCED_FADE, true), None);
        // Switched on mid-close, the drawer turns into the short fade at once.
        let mut plan = Plan::default();
        plan.open(0.0);
        plan.drawn_at(LANDED, false);
        plan.close(true);
        assert!(plan.closing_reveal(0.0, false).unwrap().look.lit);
        let now = plan.closing_reveal(REDUCED_FADE / 2.0, true).unwrap();
        assert!(!now.look.lit && now.whole());
        assert_eq!(plan.closing_reveal(REDUCED_FADE, true), None);
    }

    #[test]
    fn a_picture_painted_without_pieces_or_with_too_many_comes_in_as_one() {
        let whole = [Rectangle::new((8.0, 8.0).into(), (40.0, 30.0).into())];
        assert_eq!(pieces(&[], &whole), &whole);
        let many = vec![whole[0]; MOST_PIECES + 1];
        assert_eq!(pieces(&many, &whole), &whole);
        let rects = tiled();
        assert_eq!(pieces(&rects, &whole), rects.as_slice());
    }
}
