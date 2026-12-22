//! The system bar along the top: the apps button, the workspaces, a mode's label and the focused
//! window's title on the left; the time and date in the middle, with the plugin chip after them,
//! centred as one; the tray and the notifications bell on the right, and before them the slot of a
//! window docked to the bar.
//!
//! It's laid out in design pixels, painted into a pixmap at the screen's own resolution so text
//! stays sharp at fractional scales, and repainted only when what it shows changes. What moves
//! on it is drawn over that picture rather than into it: the workspace marker (`marker`) and the
//! focus bar's breath while you type (`breath`). The tube's bar is that picture drawn on the face
//! of a picture tube, with air flowing through it or troubled by static (`tube`); the wind
//! tunnel's is that picture drawn through glass with air moving in it (`glass`).

pub mod breath;
pub mod glass;
mod marker;
pub mod place;
pub mod tube;

pub use place::Place;

use resvg::tiny_skia::Pixmap;
use slipstream_config::BarStyle;
use smithay::{
    backend::renderer::{
        element::{
            Kind,
            memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
            solid::SolidColorRenderElement,
        },
        gles::GlesRenderer,
    },
    utils::{Buffer, Logical, Point, Rectangle, Size},
};

use crate::{
    anim::{Easing, Tween},
    effects::shader::Shaded,
    icons,
    paint::{self, Painter},
    panel::{self, ink_on},
    plugins::card,
    status::Reading,
    text::{self, Face, Style},
};

/// Height in logical pixels, which its 40 design pixels fill, so everything on it grows with it.
/// Windows tile below it.
pub const HEIGHT: i32 = 33;
/// A knock's shake: how far it moves the bar at its gentlest and its hardest, logical pixels, and
/// how long it rattles, seconds.
const SHAKE_LEAST: f64 = 1.0;
const SHAKE_MOST: f64 = 4.0;
const SHAKE_LONG: f64 = 0.35;
/// The same height in design pixels, which every size below is given in.
const TALL: f32 = 40.0;
/// The line over the number of a workspace arranged otherwise than by tiling: how far down the
/// bar, how thick, and how far past the number either side, in the bar's units.
const OVERLINE_Y: f32 = 9.0;
const OVERLINE_H: f32 = 1.5;
const OVERLINE_REACH: f32 = 1.0;

/// Everything the bar shows. It's repainted when this changes.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Content {
    /// The workspace highlighted (0-based): the one on screen, or in bullet time the one being
    /// looked at.
    pub active: usize,
    /// In bullet time, the workspace it started on while the view is elsewhere: ringed, so the way
    /// back stays in sight.
    pub home: Option<usize>,
    /// One per workspace: whether anything is on it.
    pub occupied: Vec<bool>,
    /// One per workspace: whether another screen is showing it. Those are underlined in grey, so
    /// each bar says what the other screens have.
    pub elsewhere: Vec<bool>,
    /// One per workspace: whether it's arranged otherwise than by tiling, floating or under
    /// gravity. A line over its number says so; the line under one is another screen's.
    pub arranged: Vec<bool>,
    /// The keyboard is on this bar's screen. Its workspace is highlighted fully only then; on the
    /// other screens it's a fainter fill, and the title is dimmed.
    pub keyboard_here: bool,
    /// One per workspace: its name, or its number.
    pub labels: Vec<String>,
    pub title: String,
    /// A mode's label, such as `BULLET TIME`, and the colour of its chip, 0xRRGGBBAA.
    pub mode: Option<(&'static str, u32)>,
    /// The focused window's ring colour, 0xRRGGBBFF: the workspace in front and Awake's pill.
    pub ring: u32,
    /// Bullet time's colour, the secondary: the ring around the workspace it started on, and
    /// what wants attention.
    pub bullet: u32,

    pub status: Shown,
    /// Do not disturb is on, so the bell shows its sign instead.
    pub do_not_disturb: bool,
    /// Notifications since the notification centre was last opened, on the bell's badge.
    pub unread: usize,
    /// Something on the desktop is being captured: the red dot shows, and a click on it stops it.
    pub sharing: bool,
    /// Caps Lock is on: a chip beside the tray says so.
    pub caps_lock: bool,
    /// Awake is on: a chip beside the tray says so, and a click on it turns it off.
    pub awake: bool,
    /// What an app keeping the screen awake is called on its pill, empty when none is; a click
    /// on it opens the notification centre, which says more.
    pub kept_awake: std::rc::Rc<str>,
    /// The keyboard layout in use, such as `GB`, when there are others to switch to. A click on
    /// it switches to the next.
    pub layout: Option<String>,
    /// The plugin chip, when there are plugins.
    pub plugins: Option<crate::plugins::Chip>,
    /// The apps in the background a plugin puts on the bar, beside the tray, at `icon_px`.
    pub tray_apps: std::rc::Rc<[TrayApp]>,
    /// The plugin panel is open from this bar.
    pub plugins_open: bool,
    /// Where the frame of a pane hanging from this bar meets it, when one does: the frame's
    /// left and right edges, in logical pixels from the screen's left. The bar has no lower edge
    /// between them, where it runs on down into the frame, and keeps room for the pane's slot.
    pub dock: Option<(i32, i32)>,
}

/// The part of the status reading the bar draws. The bar is repainted when its content changes,
/// so the volume, brightness, device names and the battery's time left, which only quick settings
/// shows, are left out: a change to one of them has nothing to redraw here.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shown {
    pub time: String,
    pub date: String,
    pub battery: Option<(u8, bool)>,
    pub online: bool,
    pub bluetooth: bool,
    pub muted: bool,
}

impl Shown {
    pub fn of(reading: &Reading) -> Self {
        Self {
            time: reading.time.clone(),
            date: reading.date.clone(),
            battery: reading.battery,
            online: reading.online,
            bluetooth: reading.bluetooth,
            muted: reading.muted,
        }
    }
}

/// An app running in the background, on the bar because a plugin put it there: its tray item's
/// key, and its icon, at `icon_px`.
#[derive(Debug, Clone, PartialEq)]
pub struct TrayApp {
    pub key: String,
    pub name: String,
    pub icon: Option<Pixmap>,
    /// It says something wants the person's attention.
    pub attention: bool,
}

/// The size an icon on the bar is drawn at, in device pixels, at `scale`.
pub fn icon_px(scale: f64) -> u32 {
    let f = device_size(1, scale).1 as f32 / TALL;
    (ICON * f).round().max(1.0) as u32
}

/// An icon on the bar, in the bar's units, and the room on either side of an app's.
const ICON: f32 = 18.0;
const APP_PAD: f32 = 7.0;
/// Between the apps on the bar and what's right of them.
const APPS_GAP: f32 = 12.0;

/// Where each button is, in logical pixels from the screen's top-left corner.
type Targets = Vec<(Target, Rectangle<f64, Logical>)>;

/// Something on the bar that can be clicked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Apps,
    Workspace(usize),
    Clock,
    Tray,
    Bell,
    /// The red dot while something is shared.
    Sharing,
    Awake,
    /// The pill naming an app that keeps the screen awake.
    KeptAwake,
    /// The keyboard layout's code beside the tray.
    Layout,
    /// Beside the workspaces: bullet time, as Windows' Task View button.
    Overview,
    /// The docked window's slot.
    Dock,
    /// The plugin chip beside the clock.
    Plugins,
    /// An app in the background on the bar, by its place among them.
    App(usize),
}

/// The overview button's width, and the gap before it, in the bar's units.
const OVERVIEW_W: f32 = 30.0;
const OVERVIEW_GAP: f32 = 2.0;

/// Whether every workspace can show its name: `label_widths` are the names' text widths, and
/// the chips, their gaps and the overview button beside them have to fit a third of the bar.
fn names_fit(label_widths: &[f32], wide: f32) -> bool {
    let chips: f32 = label_widths
        .iter()
        .map(|width| (width + 16.0).max(30.0) + 6.0)
        .sum();
    chips + OVERVIEW_GAP + OVERVIEW_W <= wide / 3.0
}

/// Where the workspaces start, in the bar's units: after the apps button, 8 in and 34 wide, and
/// a gap of 8.
const WORKSPACES_AT: f32 = 50.0;

/// The marker's slide to another workspace, in wall seconds: its leading edge gets there first,
/// so it stretches on the way and gathers up on arrival.
const MARKER_LEAD: f64 = 0.18;
const MARKER_TRAIL: f64 = 0.26;

/// The current workspace's marker: the workspace it's on or heading for, and its left and right
/// edges in the bar's units, on wall time as the workspaces' own slide is.
#[derive(Debug, Clone, Copy)]
struct Marker {
    to: usize,
    left: Tween<1>,
    right: Tween<1>,
}

impl Marker {
    fn at(to: usize, (left, right): (f32, f32)) -> Self {
        Self {
            to,
            left: Tween::at_rest([left as f64]),
            right: Tween::at_rest([right as f64]),
        }
    }

    /// Its edges at `wall`, sliding or at rest.
    fn edges(&self, wall: f64) -> (f32, f32) {
        (
            self.left.value(wall)[0] as f32,
            self.right.value(wall)[0] as f32,
        )
    }

    /// Where it was a step, two, three and four steps before `wall`, for its afterglow on the
    /// tube. At rest every one is where it is.
    fn trail(&self, wall: f64) -> marker::Trail {
        std::array::from_fn(|n| self.edges(wall - (n + 1) as f64 * marker::TRAIL_STEP))
    }

    /// Its edges at `wall` while it slides; `None` at rest, where it sits on its workspace.
    fn sliding(&self, wall: f64) -> Option<(f32, f32)> {
        (!self.left.done(wall) || !self.right.done(wall)).then(|| self.edges(wall))
    }
}

/// How the bar is drawn this frame.
#[derive(Debug, Clone, Copy)]
pub struct BarDraw {
    /// The screen's width in logical pixels, and its scale.
    pub width: i32,
    pub scale: f64,
    /// Animation and wall seconds.
    pub now: f64,
    pub wall: f64,
    pub alpha: f32,
    pub style: BarStyle,
    pub reduced_motion: bool,
    /// Something is being typed, so the focus bar holds its breath.
    pub typing: bool,
    /// The desktop is fully shown rather than fading to the wallpaper: only then does the
    /// tube's or the wind tunnel's air move.
    pub shown: bool,
    /// The power mode is set to save power, so the air holds still.
    pub power_saver: bool,
    /// Where this screen's view is, in workspaces: it slides between them, and the wind tunnel's
    /// air goes with it.
    pub camera: f64,
}

/// What the bar draws over its picture, handed straight on to the frame, never kept.
#[allow(clippy::large_enum_variant)]
pub enum Over {
    /// The focus bar's breath: its contents dimmed while you type.
    Dim(SolidColorRenderElement),
    /// The workspace marker.
    Shaded(Shaded),
}

/// The bar's picture as drawn: as painted, or through one of the shaders that draw it, the
/// tube's or the wind tunnel's glass.
#[allow(clippy::large_enum_variant)]
pub enum Picture {
    Painted(MemoryRenderBufferRenderElement<GlesRenderer>),
    Shaded(Shaded),
}

/// What the bar's picture is drawn through, for a style.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Drawn {
    Painted,
    Tube(tube::Kind),
    Glass,
}

impl Drawn {
    fn of(style: BarStyle) -> Self {
        match style {
            BarStyle::Tube => Drawn::Tube(tube::Kind::Air),
            BarStyle::GlitchTube => Drawn::Tube(tube::Kind::Glitch),
            BarStyle::WindTunnel => Drawn::Glass,
            BarStyle::Plain | BarStyle::Standard | BarStyle::FloatingStrip | BarStyle::Islands => {
                Drawn::Painted
            }
        }
    }
}

/// What the bar's picture was painted for.
#[derive(Debug, Clone, PartialEq)]
struct Showing {
    content: Content,
    width: i32,
    scale: f64,
    style: BarStyle,
}

#[derive(Default)]
pub struct Bar {
    shown: Option<Showing>,
    buffer: Option<(MemoryRenderBuffer, Size<i32, Buffer>)>,
    targets: Targets,
    marker: Option<Marker>,
    /// The marker as drawn over the picture.
    pill: marker::Marker,
    /// Where the bar was last drawn, in logical pixels from the screen's corner.
    at: Rectangle<f64, Logical>,
    /// What wants attention on it, never dimmed: each one's left and right edges, the same way.
    attention: Vec<(f64, f64)>,
    /// Where its islands are, each its left and right edges the same way, on a bar of islands.
    islands: Vec<(f64, f64)>,
    /// What the tube's air flows round, found in the picture as it was last painted.
    bodies: tube::Bodies,
    /// The clock's block, its ends in the bar's units, which the wind tunnel's lasers stay clear of.
    clock: (f32, f32),
    breath: breath::Breath,
    /// The tube on this screen, with its own air.
    tube: tube::Tube,
    /// The wind tunnel's glass on this screen, with its own air.
    glass: glass::Glass,
    /// A knock's shake: when it started, by the wall clock, and how hard, 0 to 1.
    shake: Option<(f64, f64)>,
}

impl Bar {
    /// Paints its text again next frame: a face for characters it lacked has landed.
    pub fn forget_painted_text(&mut self) {
        self.shown = None;
    }

    /// The bar showing `content` as `draw` says, with its air moving when it moves:
    /// its picture, after handing `over` what goes over it, front to back. A new current
    /// workspace sends the marker sliding over to it from where it's drawn, unless motion is
    /// reduced; the slide moves the marker alone, never the picture.
    pub fn draw(
        &mut self,
        renderer: &mut GlesRenderer,
        content: Content,
        draw: &BarDraw,
        mut over: impl FnMut(Over),
    ) -> Option<Picture> {
        let rect = Place::of(draw.style).rect(draw.width);
        let drawn = Drawn::of(draw.style);
        let tube = matches!(drawn, Drawn::Tube(_));
        if let Some(painted) = self.lay_out(content, draw) {
            let size = Size::from((
                painted.pixmap.width() as i32,
                painted.pixmap.height() as i32,
            ));
            if tube {
                // The old picture fades out under the new one, unless motion is reduced.
                let afterglow = !draw.reduced_motion;
                self.tube
                    .repainted(renderer, &painted.pixmap, draw.now, afterglow);
            } else {
                self.tube.forget(renderer);
            }
            if drawn == Drawn::Glass {
                self.glass.repainted(renderer, &painted.pixmap);
            } else {
                self.glass.forget(renderer);
            }
            self.buffer = Some((paint::buffer(&painted.pixmap), size));
            self.pill.repainted(
                renderer,
                painted.numbers,
                (rect.x, rect.y).into(),
                draw.scale,
            );
        }
        if dims_while_typing(draw.style) {
            let strength =
                self.breath.step(draw.typing, draw.now, draw.reduced_motion) * draw.alpha;
            let fill = Place::of(draw.style).material().fill;
            let dim = self
                .breath
                .elements(self.at, &self.attention, draw.scale, strength, fill);
            dim.into_iter().map(Over::Dim).for_each(&mut over);
        }
        // On the tube or through the glass, or as painted if neither can be drawn; before the
        // marker, which moves with the tube's picture when a glitch moves it.
        let shaded = match drawn {
            Drawn::Tube(kind) => self
                .look(draw, kind)
                .and_then(|look| self.tube.element(renderer, &look)),
            Drawn::Glass => self
                .glass_look(draw)
                .and_then(|look| self.glass.element(renderer, &look)),
            Drawn::Painted => None,
        };
        if let Some(marker) = self.marker {
            let edges = marker.edges(draw.wall);
            let moved = tube.then(|| self.marker_moved(draw, edges));
            if let Some(pill) = self.pill.element(
                renderer,
                edges,
                tube.then(|| marker.trail(draw.wall)),
                draw.alpha,
                self.shaken(draw.wall, draw.reduced_motion),
                moved,
            ) {
                over(Over::Shaded(pill));
            }
        }
        if let Some(shaded) = shaded {
            return Some(Picture::Shaded(shaded));
        }
        let (buffer, size) = self.buffer.as_ref()?;
        // One buffer pixel per screen pixel, however fractional the scale, shaken by a knock as
        // the shaded bars are.
        let shaken = self.shaken(draw.wall, draw.reduced_motion);
        let corner =
            Point::<f64, Logical>::from(((rect.x + shaken.x) as f64, (rect.y + shaken.y) as f64))
                .to_physical(draw.scale)
                .to_i32_round::<i32>()
                .to_f64();
        MemoryRenderBufferRenderElement::from_buffer(
            renderer,
            corner,
            buffer,
            Some(draw.alpha),
            Some(Rectangle::from_size((size.w as f64, size.h as f64).into())),
            Some((rect.w, HEIGHT).into()),
            Kind::Unspecified,
        )
        .ok()
        .map(Picture::Painted)
    }

    /// Lays the bar out for `content` as `draw` says, and sends the marker after a new current
    /// workspace. Returns the picture when it had to be painted again: only when what the bar
    /// shows changes, never for the marker's slide.
    fn lay_out(&mut self, mut content: Content, draw: &BarDraw) -> Option<Painted> {
        let rect = Place::of(draw.style).rect(draw.width);
        self.at = Rectangle::new(
            (rect.x as f64, rect.y as f64).into(),
            (rect.w as f64, rect.h as f64).into(),
        );
        // The bar is painted in its own coordinates, from its left end.
        content.dock = content
            .dock
            .map(|(left, right)| (left - rect.x, right - rect.x));
        self.follow(&content, rect.w, draw);
        let shown = Showing {
            content,
            width: rect.w,
            scale: draw.scale,
            style: draw.style,
        };
        if self.shown.as_ref() == Some(&shown) {
            return None;
        }
        let painted = paint(&shown.content, rect.w, draw.scale, draw.style)?;
        // At rest the marker sits on its workspace however the bar is laid out, so a slide
        // starts from where it's really drawn.
        if self
            .marker
            .is_none_or(|marker| marker.sliding(draw.wall).is_none())
        {
            self.marker = painted
                .marker
                .map(|edges| Marker::at(shown.content.active, edges));
        }
        self.targets = placed(painted.targets.clone(), rect, draw.width);
        let (x, unit) = (rect.x as f64, painted.unit);
        self.bodies = painted.bodies;
        self.clock = painted.clock;
        self.islands = painted
            .glass
            .iter()
            .map(|&(left, right)| {
                let pad = ISLAND_PAD as f64;
                (
                    x + (left as f64 - pad) * unit,
                    x + (right as f64 + pad) * unit,
                )
            })
            .collect();
        self.attention = painted
            .attention
            .iter()
            .map(|&(left, right)| (x + left as f64 * unit, x + right as f64 * unit))
            .collect();
        self.shown = Some(shown);
        Some(painted)
    }

    /// How the glitch the tube was last drawn with moves the marker, its edges at `edges` in the
    /// bar's units, with the picture under it, and the bar it is cut off at.
    fn marker_moved(&self, draw: &BarDraw, (left, right): (f32, f32)) -> marker::Moved {
        let f = ((HEIGHT as f64 * draw.scale).round() / TALL as f64) as f32;
        let (dx, dy) = self
            .tube
            .moved(((left + right) / 2.0, marker::TOP + marker::TALL / 2.0));
        let logical = |units: f32| (f64::from(units * f) / draw.scale).round() as i32;
        let shaken = self.shaken(draw.wall, draw.reduced_motion);
        marker::Moved {
            by: (logical(dx), logical(dy)).into(),
            within: Rectangle::new(
                (
                    self.at.loc.x as i32 + shaken.x,
                    self.at.loc.y as i32 + shaken.y,
                )
                    .into(),
                (self.at.size.w as i32, HEIGHT).into(),
            ),
        }
    }

    /// What the tube is drawn with as `draw` says, its kind `kind`.
    fn look(&self, draw: &BarDraw, kind: tube::Kind) -> Option<tube::Look> {
        let content = &self.shown.as_ref()?.content;
        let f = ((HEIGHT as f64 * draw.scale).round() / TALL as f64) as f32;
        let shaken = self.shaken(draw.wall, draw.reduced_motion);
        Some(tube::Look {
            area: Rectangle::new(
                (
                    self.at.loc.x as i32 + shaken.x,
                    self.at.loc.y as i32 + shaken.y,
                )
                    .into(),
                (self.at.size.w as i32, HEIGHT).into(),
            ),
            f,
            kind,
            bodies: self.bodies,
            strength: if content.keyboard_here { 1.0 } else { 0.6 },
            ring: content.ring,
            alpha: draw.alpha,
            moves: self.moves(draw),
            now: draw.now,
        })
    }

    /// Whether the tube moves as `draw` says, its air or its static: on the screen with the
    /// keyboard while the desktop is fully shown, and never with reduced motion or while the power
    /// mode is set to save power. Otherwise it stands still, and costs nothing.
    fn moves(&self, draw: &BarDraw) -> bool {
        let keyboard_here = self
            .shown
            .as_ref()
            .is_some_and(|shown| shown.content.keyboard_here);
        matches!(Drawn::of(draw.style), Drawn::Tube(_))
            && keyboard_here
            && draw.shown
            && !draw.reduced_motion
            && !draw.power_saver
    }

    /// What the wind tunnel's glass is drawn with as `draw` says.
    fn glass_look(&self, draw: &BarDraw) -> Option<glass::Look> {
        let content = &self.shown.as_ref()?.content;
        let f = ((HEIGHT as f64 * draw.scale).round() / TALL as f64) as f32;
        // Logical pixels across the bar to its units.
        let units = |logical: i32| logical as f32 * draw.scale as f32 / f;
        let shaken = self.shaken(draw.wall, draw.reduced_motion);
        Some(glass::Look {
            area: Rectangle::new(
                (
                    self.at.loc.x as i32 + shaken.x,
                    self.at.loc.y as i32 + shaken.y,
                )
                    .into(),
                (self.at.size.w as i32, HEIGHT).into(),
            ),
            f,
            marker: self.marker.map(|marker| {
                let (left, right) = marker.edges(draw.wall);
                (left + right) / 2.0
            }),
            strength: if content.keyboard_here { 1.0 } else { 0.5 },
            ring: content.ring,
            gap: content
                .dock
                .map(|(left, right)| (units(left), units(right))),
            clock: self.clock,
            alpha: draw.alpha,
            moves: self.glass_moves(draw),
            shown: draw.shown,
            animated: draw.style == BarStyle::WindTunnel
                && !draw.reduced_motion
                && !draw.power_saver,
            lasers: !draw.power_saver,
            camera: draw.camera,
            now: draw.now,
        })
    }

    /// Whether the wind tunnel's air moves as `draw` says: while the desktop is fully shown, and
    /// never with reduced motion or while the power mode is set to save power. Otherwise it
    /// stands still.
    fn glass_moves(&self, draw: &BarDraw) -> bool {
        draw.style == BarStyle::WindTunnel
            && draw.shown
            && !draw.reduced_motion
            && !draw.power_saver
    }

    /// Shakes the bar a little from `wall`, `share` of the way from barely to a little more, as a
    /// knock on its glass does.
    pub fn shake(&mut self, wall: f64, share: f64) {
        self.shake = Some((wall, share.clamp(0.0, 1.0)));
    }

    /// How far the bar is shaken from its place at `wall`, logical pixels: a quick, dying
    /// rattle. None with reduced motion.
    fn shaken(&self, wall: f64, reduced: bool) -> Point<i32, Logical> {
        let Some((from, share)) = self.shake.filter(|_| !reduced) else {
            return Point::default();
        };
        let t = wall - from;
        if !(0.0..SHAKE_LONG).contains(&t) {
            return Point::default();
        }
        let size = (SHAKE_LEAST + (SHAKE_MOST - SHAKE_LEAST) * share) * (-t / 0.1).exp();
        let turn = std::f64::consts::TAU * t;
        Point::from((
            (size * (turn * 22.0).sin()).round() as i32,
            (0.4 * size * (turn * 17.0 + 1.3).sin()).round() as i32,
        ))
    }

    /// Sends the marker towards the current workspace when that changes.
    fn follow(&mut self, content: &Content, width: i32, draw: &BarDraw) {
        let (scale, wall, reduced) = (draw.scale, draw.wall, draw.reduced_motion);
        if self
            .marker
            .is_some_and(|marker| marker.to == content.active)
        {
            return;
        }
        let chips = workspace_chips(content, design_width(width, scale));
        let Some(&(_, x, w)) = chips.get(content.active) else {
            self.marker = None;
            return;
        };
        let (left, right) = (x as f64, (x + w) as f64);
        match self.marker.as_mut() {
            Some(marker) if !reduced => {
                let rightwards = left > marker.left.value(wall)[0];
                let (left_takes, right_takes) = if rightwards {
                    (MARKER_TRAIL, MARKER_LEAD)
                } else {
                    (MARKER_LEAD, MARKER_TRAIL)
                };
                marker
                    .left
                    .retarget([left], wall, left_takes, Easing::Glide);
                marker
                    .right
                    .retarget([right], wall, right_takes, Easing::Glide);
                marker.to = content.active;
                // The glitching tube degausses where the marker is going.
                if Drawn::of(draw.style) == Drawn::Tube(tube::Kind::Glitch) {
                    self.tube.degauss_now(x + w / 2.0);
                }
            }
            _ => self.marker = Some(Marker::at(content.active, (x, x + w))),
        }
    }

    /// Where the bar was last drawn, in logical pixels from the screen's corner.
    pub fn area(&self) -> Rectangle<f64, Logical> {
        self.at
    }

    /// Whether `at`, in logical pixels from the screen's corner, is on the bar's glass: anywhere
    /// on it, or on a bar of islands, on one of them, not the wallpaper between.
    pub fn on_glass(&self, at: Point<f64, Logical>) -> bool {
        self.at.contains(at)
            && (self.islands.is_empty()
                || self
                    .islands
                    .iter()
                    .any(|&(left, right)| (left..=right).contains(&at.x)))
    }

    /// The clock the wind tunnel's air was last drawn at, seconds, which its lasers and smoke move
    /// by, and the rave's club carries on from.
    pub fn air_clock(&self) -> f64 {
        self.glass.air.drawn_at()
    }

    /// How far below the screen's top the bar was last drawn.
    pub fn top(&self) -> f64 {
        self.at.loc.y
    }

    /// Where the docked window's slot goes, in logical pixels from the screen's left: its left
    /// edge and its width. None when nothing is docked or the bar has no room.
    pub fn dock_slot(&self) -> Option<(f64, f64)> {
        self.targets
            .iter()
            .find(|(target, _)| *target == Target::Dock)
            .map(|(_, area)| (area.loc.x, area.size.w))
    }

    /// Where a button is, in logical pixels from the screen's top-left corner.
    pub fn area_of(&self, wanted: Target) -> Option<Rectangle<f64, Logical>> {
        self.targets
            .iter()
            .find(|(target, _)| *target == wanted)
            .map(|(_, area)| *area)
    }

    /// What's at a point, in logical pixels from the screen's top-left corner.
    pub fn target_at(&self, x: f64, y: f64) -> Option<Target> {
        self.targets
            .iter()
            .find(|(_, area)| area.contains((x, y)))
            .map(|(target, _)| *target)
    }
}

const INK: u32 = panel::PROSE;
/// The dot that says the screen is being shared. Red, and nothing else on the bar is.
const LIVE: u32 = 0xff5a5aff;
/// The alpha of the faint pills that say a state is on: Caps Lock, Awake, sharing.
const PILL: u32 = 0x24;

/// The bar as painted: the picture, the lit numbers the marker shows through it, where its
/// buttons are, and the current workspace's chip, its left and right edges in the bar's units.
struct Painted {
    pixmap: Pixmap,
    numbers: marker::Numbers,
    targets: Targets,
    marker: Option<(f32, f32)>,
    /// What wants attention, its left and right edges in the bar's units.
    attention: Vec<(f32, f32)>,
    /// Where the islands are, their left and right ends in the bar's units, on a bar of islands;
    /// empty when its glass runs all the way across.
    glass: Vec<(f32, f32)>,
    /// Logical pixels to one of the bar's units.
    unit: f64,
    /// What the tube's air flows round.
    bodies: tube::Bodies,
    /// The clock, the date and the chip after them: their left and right ends in the bar's units.
    clock: (f32, f32),
}

/// Whether the bar's contents dim while you type: only the focus bar's do.
fn dims_while_typing(style: BarStyle) -> bool {
    style == BarStyle::Plain
}

/// Whether a power mode, power-profiles-daemon's profile, is set to save power. An unknown mode,
/// or none at all, isn't.
pub fn power_saver(profile: Option<&str>) -> bool {
    profile == Some("power-saver")
}

/// The targets of a bar painted at `rect` on a screen `width` wide, moved from the bar's own
/// coordinates to the screen's. They take clicks from the screen's top edge down to the bar's
/// foot, and those at the bar's ends out to the screen's sides, so a pointer thrown against an
/// edge still lands on what's nearest it.
fn placed(targets: Targets, rect: crate::layout::Rect, width: i32) -> Targets {
    let (x, end) = (rect.x as f64, (rect.x + rect.w) as f64);
    targets
        .into_iter()
        .map(|(target, area)| {
            let mut left = area.loc.x + x;
            let mut right = left + area.size.w;
            if area.loc.x <= 0.0 {
                left = 0.0;
            }
            if right >= end - 0.5 {
                right = right.max(width as f64);
            }
            let area = Rectangle::new(
                (left, 0.0).into(),
                (right - left, (rect.y + rect.h) as f64).into(),
            );
            (target, area)
        })
        .collect()
}

/// The bar's size in device pixels for a screen `width` logical pixels wide at `scale`.
fn device_size(width: i32, scale: f64) -> (u32, u32) {
    (
        (width as f64 * scale).round() as u32,
        (HEIGHT as f64 * scale).round() as u32,
    )
}

/// How wide the bar is in its own units.
fn design_width(width: i32, scale: f64) -> f32 {
    let (device_w, device_h) = device_size(width, scale);
    device_w as f32 / (device_h as f32 / TALL)
}

/// Paints the bar for a screen `width` logical pixels wide, without the marker, and the numbers
/// under it lit, and says where its buttons are.
fn paint(content: &Content, width: i32, scale: f64, style: BarStyle) -> Option<Painted> {
    let (device_w, device_h) = device_size(width, scale);
    let f = device_h as f32 / TALL;
    let mut lit = Painter::new(device_w, device_h, f)?;
    let mut bar = Strip {
        p: Painter::new(device_w, device_h, f)?,
        wide: device_w as f32 / f,
        // Design pixels to logical ones, for the click targets.
        unit: f as f64 / scale,
        targets: Vec::new(),
        attention: Vec::new(),
    };
    // Where a docked pane's frame carries the bar on downwards: its foot has no edge there.
    let span = content.dock.map(|(left, right)| {
        (
            (left as f64 / bar.unit) as f32,
            (right as f64 / bar.unit) as f32,
        )
    });
    let place = Place::of(style);
    // The strip's or the islands' visible edges, in the picture's rows as they land on the screen.
    let picture = (place.rect(width).y as f64 * scale).round();
    let row = |logical: i32| ((logical as f64 * scale).round() - picture) as f32 / f;
    let rows = (row(place.top()), row(place.foot()));
    match style {
        // The islands are painted under what's on them once it's painted, round where it is.
        BarStyle::Islands => {}
        _ if place.floating => paint_strip(&mut bar, place, span, rows),
        _ => paint_band(&mut bar, place, span, style != BarStyle::WindTunnel),
    }
    if style == BarStyle::WindTunnel {
        paint_top_light(&mut bar);
    }
    let (x, at_rest, workspaces) = paint_left(&mut bar, &mut lit, content);
    let right = paint_right(&mut bar, content);
    let (centre_x, block_w) = paint_centre(&mut bar, content);
    let left_end = paint_title(&mut bar, content, x, centre_x);

    // Leftmost of them all: room for the docked window's slot, in the same place whatever size
    // its pane is. The slot is alive, so it is drawn over the bar every frame (`slot.rs`), not
    // painted here. A bar too narrow to keep it clear of the clock goes without.
    if span.is_some() {
        let x = right - 8.0 - DOCK_SLOT;
        if x >= centre_x + block_w + 8.0 {
            bar.target(Target::Dock, x, DOCK_SLOT);
        }
    }
    // Where the bar's glass is, its left and right ends in its units: nowhere but the islands on
    // them, and otherwise all of it.
    let mut glass = Vec::new();
    if style == BarStyle::Islands {
        let islands = [
            (0.0, left_end),
            (centre_x, centre_x + block_w),
            (right, bar.wide - 8.0),
        ];
        paint_islands(&mut bar, place, &islands, rows)?;
        glass = islands.to_vec();
    }
    // Only the tubes' air flows round what's on the bar.
    let bodies = match Drawn::of(style) {
        Drawn::Tube(_) => tube::bodies(&bar.p.pixmap, f),
        _ => tube::NO_BODIES,
    };
    Some(Painted {
        pixmap: bar.p.pixmap,
        numbers: marker::Numbers {
            pixmap: lit.pixmap,
            span: workspaces,
            f,
            ring: content.ring,
            keyboard_here: content.keyboard_here,
        },
        targets: bar.targets,
        marker: at_rest,
        attention: bar.attention,
        glass,
        unit: bar.unit,
        bodies,
        clock: (centre_x, centre_x + block_w),
    })
}

/// The bar along the screen's top edge: its fill, and with `foot` the line along its foot, broken
/// over `span` where a docked pane's frame carries it on downwards.
fn paint_band(bar: &mut Strip, place: Place, span: Option<(f32, f32)>, foot: bool) {
    let (wide, place::Material { fill, edge }) = (bar.wide, place.material());
    bar.p.fill(0.0, 0.0, wide, TALL, 0.0, fill);
    if !foot {
        return;
    }
    match span {
        Some((left, right)) => {
            bar.p.fill(0.0, TALL - 1.0, left.max(0.0), 1.0, 0.0, edge);
            let rest = (wide - right).max(0.0);
            bar.p.fill(right, TALL - 1.0, rest, 1.0, 0.0, edge);
        }
        None => bar.p.fill(0.0, TALL - 1.0, wide, 1.0, 0.0, edge),
    }
}

/// A floating strip: the panels' glass and edge with rounded corners. Over `span` its foot opens
/// into a docked pane's frame, and a corner the frame reaches is squared off, its side running
/// straight on down into the frame's.
fn paint_strip(bar: &mut Strip, place: Place, span: Option<(f32, f32)>, (top, foot): (f32, f32)) {
    let (wide, place::Material { fill, edge }) = (bar.wide, place.material());
    let radius = (place::STRIP_RADIUS as f64 / bar.unit) as f32;
    let tall = foot - top;
    let p = &mut bar.p;
    p.fill(0.0, top, wide, tall, radius, fill);
    p.border(0.0, top, wide, tall, radius, 1.0, edge);
    let Some((left, right)) = span else {
        return;
    };
    let (left, right) = (left.max(0.0), right.min(wide));
    p.clear(left, foot - 1.0, right - left, 1.0);
    p.fill(left, foot - 1.0, right - left, 1.0, 0.0, fill);
    for (reaches, x) in [
        (left <= radius, 0.0),
        (right >= wide - radius, wide - radius),
    ] {
        if reaches {
            p.clear(x, foot - radius, radius, radius);
            p.fill(x, foot - radius, radius, radius, 0.0, fill);
            let side = if x == 0.0 { 0.0 } else { wide - 1.0 };
            p.fill(side, foot - radius, 1.0, radius, 0.0, edge);
        }
    }
}

/// Islands of the panels' glass, each round one group of what's painted on the bar, its ends at
/// `islands` in the bar's units, between `top` and `foot`: painted under what's already there, so
/// they can be fitted round it once it is painted.
fn paint_islands(
    bar: &mut Strip,
    place: Place,
    islands: &[(f32, f32)],
    (top, foot): (f32, f32),
) -> Option<()> {
    let place::Material { fill, edge } = place.material();
    let radius = (place::STRIP_RADIUS as f64 / bar.unit) as f32;
    let (w, h) = (bar.p.pixmap.width(), bar.p.pixmap.height());
    let mut under = Painter::new(w, h, bar.p.f)?;
    for &(left, right) in islands {
        let (left, right) = (
            (left - ISLAND_PAD).max(0.0),
            (right + ISLAND_PAD).min(bar.wide),
        );
        if right - left > 2.0 * radius {
            under.fill(left, top, right - left, foot - top, radius, fill);
            under.border(left, top, right - left, foot - top, radius, 1.0, edge);
        }
    }
    under.pixmap.draw_pixmap(
        0,
        0,
        bar.p.pixmap.as_ref(),
        &resvg::tiny_skia::PixmapPaint::default(),
        resvg::tiny_skia::Transform::identity(),
        None,
    );
    bar.p.pixmap = under.pixmap;
    Some(())
}

/// How far an island reaches past what's on it, either side, in the bar's units.
const ISLAND_PAD: f32 = 8.0;

/// The wind tunnel's picture: a faint light along the bar's top. The line along its foot is the
/// glass's own polished edge (`glass.rs`), drawn with the picture each frame, so the picture
/// leaves it out.
fn paint_top_light(bar: &mut Strip) {
    let wide = bar.wide;
    bar.p.fill(0.0, 0.0, wide, 1.0, 0.0, TOP_LIGHT);
    bar.p
        .fill(0.0, 1.0, wide, 1.0, 0.0, (TOP_LIGHT & 0xffffff00) | 0x06);
}

/// The wind tunnel's light along the bar's top: the brightest ink, faintly.
const TOP_LIGHT: u32 = (panel::BRIGHT & 0xffffff00) | 0x0c;

/// The bar as it is painted, in design pixels `wide`, where its buttons are, and what on it
/// wants attention.
struct Strip {
    p: Painter,
    wide: f32,
    /// Logical pixels to a design pixel.
    unit: f64,
    targets: Targets,
    attention: Vec<(f32, f32)>,
}

impl Strip {
    /// A button from `x`, `w` wide. Each takes clicks the bar's whole height, up to the screen's
    /// top edge, so a pointer thrown against the edge still lands on what's under it.
    fn target(&mut self, target: Target, x: f32, w: f32) {
        self.targets.push((
            target,
            Rectangle::new(
                (x as f64 * self.unit, 0.0).into(),
                (w as f64 * self.unit, HEIGHT as f64).into(),
            ),
        ));
    }
}

/// Each workspace's chip: its label, and its left edge and width in the bar's units. Names take
/// room the clock needs: when they would run past a third of the bar, only the workspace in front
/// shows its name and the rest go by their numbers.
fn workspace_chips(content: &Content, wide: f32) -> Vec<(String, f32, f32)> {
    let style = Style::new(Face::Mono, 15.0, 0);
    let widths: Vec<f32> = content
        .labels
        .iter()
        .map(|label| text::width(label, &style))
        .collect();
    let names_fit = names_fit(&widths, wide);
    let mut x = WORKSPACES_AT;
    let mut chips = Vec::with_capacity(content.labels.len());
    for (index, name) in content.labels.iter().enumerate() {
        let label = if names_fit || index == content.active {
            name.clone()
        } else {
            (index + 1).to_string()
        };
        let w = (text::width(&label, &style) + 16.0).max(30.0);
        chips.push((label, x, w));
        x += w + 6.0;
    }
    chips
}

/// Left: the apps button, the workspaces, the overview's and the mode's chip, with each number
/// painted lit on `lit` too, for the marker to show. Returns where the window's title can start,
/// the current workspace's chip's edges, and where the workspaces start and end.
fn paint_left(
    bar: &mut Strip,
    lit: &mut Painter,
    content: &Content,
) -> (f32, Option<(f32, f32)>, (f32, f32)) {
    bar.p.icon(icons::LOGO, 8.0 + 6.5, 9.5, 21.0, None);
    // The buttons in the corners reach out to the screen's side edges as well.
    bar.target(Target::Apps, 0.0, 8.0 + 34.0);
    let chips = workspace_chips(content, bar.wide);
    let at_rest = chips.get(content.active).map(|&(_, x, w)| (x, x + w));
    let span = (
        WORKSPACES_AT,
        chips.last().map_or(WORKSPACES_AT, |&(_, x, w)| x + w),
    );
    let lit_style = Style::new(Face::Mono, 15.0, panel::lighter(content.ring, 1.0 / 3.0));
    for (index, (label, x, w)) in chips.iter().enumerate() {
        let (x, w) = (*x, *w);
        let color = if content.occupied.get(index).copied().unwrap_or(false) {
            panel::PROSE
        } else {
            panel::PLACEHOLDER
        };
        if index != content.active && content.elsewhere.get(index).copied().unwrap_or(false) {
            bar.p
                .inset_bottom(x, 7.0, w, 26.0, 6.0, (panel::HINT & 0xffffff00) | 0xb0);
        }
        if content.home == Some(index) {
            let home = (content.bullet & 0xffffff00) | 0x99;
            bar.p.border(x, 7.0, w, 26.0, 6.0, 1.0, home);
        }
        // A number is in the highlight colour where the marker covers it, and only there: the
        // marker shows the lit one through it.
        let style = Style::new(Face::Mono, 15.0, color);
        let tw = text::width(label, &style);
        let tx = x + (w - tw) / 2.0;
        bar.p.text(label, tx, 20.0, &style);
        lit.text(label, tx, 20.0, &lit_style);
        if content.arranged.get(index).copied().unwrap_or(false) {
            let (lx, lw) = (tx - OVERLINE_REACH, tw + 2.0 * OVERLINE_REACH);
            bar.p
                .fill(lx, OVERLINE_Y, lw, OVERLINE_H, OVERLINE_H / 2.0, color);
            lit.fill(
                lx,
                OVERLINE_Y,
                lw,
                OVERLINE_H,
                OVERLINE_H / 2.0,
                u32::from_be_bytes(lit_style.color),
            );
        }
        bar.target(Target::Workspace(index), x, w);
    }
    let mut x = chips.last().map_or(WORKSPACES_AT, |&(_, x, w)| x + w + 6.0);
    x += OVERVIEW_GAP;
    bar.p
        .icon(icons::OVERVIEW, x + 4.0, 9.0, 22.0, Some(panel::TERTIARY));
    bar.target(Target::Overview, x, OVERVIEW_W);
    x += OVERVIEW_W + 8.0;

    if let Some((mode, chip)) = content.mode {
        let style = Style {
            tracking: 0.08,
            ..Style::new(Face::MonoBold, 15.0, ink_on(chip))
        };
        let w = text::width(mode, &style) + 20.0;
        bar.p.fill(x, 7.0, w, 26.0, 6.0, chip);
        bar.attention.push((x, x + w));
        bar.p.text(mode, x + 10.0, 20.0, &style);
        x += w + 8.0;
    }

    (x, at_rest, span)
}

fn clock_styles() -> (Style, Style) {
    let clock = Style {
        tabular: true,
        ..Style::new(Face::Body, 16.0, panel::BRIGHT)
    };
    (clock, Style::new(Face::Body, 14.0, panel::TERTIARY))
}

/// The time and date's width, padding included.
fn clock_width(status: &Shown) -> f32 {
    let (clock, date) = clock_styles();
    14.0 + text::width(&status.time, &clock) + 10.0 + text::width(&status.date, &date) + 14.0
}

/// The chip's place on the bar, the same as the workspaces' buttons: 26 tall on the bar's middle.
const CHIP_Y: f32 = 7.0;
const CHIP_H: f32 = 26.0;
/// The gap between the date and the chip, and the chip's padding.
const CHIP_GAP: f32 = 4.0;
const CHIP_PAD: f32 = 10.0;
/// The chip's squares: two by two, one for each of the first four plugins, lit for each one on.
const SQUARE: f32 = 7.0;
const SQUARE_GAP: f32 = 2.0;
/// A square for a plugin that's off, and the chip's own fill and edge at rest.
const SQUARE_OFF: u32 = 0xffffff29;
const CHIP_FILL: u32 = 0xffffff0a;
const CHIP_EDGE: u32 = 0xffffff1c;

/// The headline on the chip: its gauges and its text, and their style, warming to `attention`
/// as a gauge runs out.
fn chip_glance(
    chip: &crate::plugins::Chip,
    attention: u32,
) -> Option<(&crate::plugins::Glance, Style)> {
    let glance = chip.glance.as_ref()?;
    let ink = glance
        .gauges
        .iter()
        .max()
        .map_or(INK, |percent| match percent {
            75.. => card::ink(*percent, attention),
            _ => INK,
        });
    let style = Style {
        tabular: true,
        ..Style::new(Face::Body, 14.0, ink)
    };
    Some((glance, style))
}

/// The chip's width in the bar's units: its squares, and its headline when it has one.
fn chip_width(chip: &crate::plugins::Chip) -> f32 {
    let squares = 2.0 * SQUARE + SQUARE_GAP;
    // The colour makes no difference to the width.
    let glance = chip_glance(chip, INK).map_or(0.0, |(glance, style)| {
        let gauges = if glance.gauges.is_empty() {
            0.0
        } else {
            GAUGE_W + 6.0
        };
        8.0 + 1.0 + 8.0 + gauges + text::width(&glance.text, &style)
    });
    CHIP_PAD + squares + glance + CHIP_PAD
}

/// Centre: the time and date, sharing a baseline, then the plugin chip, all centred together.
/// Returns where the block starts and how wide it is.
fn paint_centre(bar: &mut Strip, content: &Content) -> (f32, f32) {
    let (wide, status) = (bar.wide, &content.status);
    let (clock, date) = clock_styles();
    let time_w = text::width(&status.time, &clock);
    let centre_w = clock_width(status);
    let chip_w = content.plugins.as_ref().map_or(0.0, chip_width);
    let block_w = if chip_w > 0.0 {
        centre_w + CHIP_GAP + chip_w
    } else {
        centre_w
    };
    let centre_x = ((wide - block_w) / 2.0).round();
    let baseline = text::baseline(&clock, 20.0);
    bar.p
        .text_on(&status.time, centre_x + 14.0, baseline, &clock);
    bar.p.text_on(
        &status.date,
        centre_x + 14.0 + time_w + 10.0,
        baseline,
        &date,
    );
    bar.target(Target::Clock, centre_x, centre_w);
    if let Some(chip) = &content.plugins {
        paint_chip(bar, chip, content, centre_x + centre_w + CHIP_GAP, chip_w);
    }
    (centre_x, block_w)
}

/// The plugin chip from `x`, `w` wide, on the bar's middle: a square for each plugin, lit for each
/// one on, then the chosen plugin's headline. In the secondary colour while a plugin wants
/// looking at, the primary while its panel is open.
fn paint_chip(bar: &mut Strip, chip: &crate::plugins::Chip, content: &Content, x: f32, w: f32) {
    let (ring, attention) = (content.ring & 0xffffff00, content.bullet & 0xffffff00);
    let (fill, edge) = if content.plugins_open {
        (ring | 0x1f, ring | 0xff)
    } else if chip.attention {
        (attention | 0x1a, attention | 0xbf)
    } else {
        (CHIP_FILL, CHIP_EDGE)
    };
    bar.p.fill(x, CHIP_Y, w, CHIP_H, 6.0, fill);
    bar.p.border(x, CHIP_Y, w, CHIP_H, 6.0, 1.0, edge);
    let squares = 2.0 * SQUARE + SQUARE_GAP;
    let top = CHIP_Y + (CHIP_H - squares) / 2.0;
    let shown = chip.installed.min(4);
    let lit = chip.on.min(shown);
    for index in 0..4 {
        let (column, row) = ((index % 2) as f32, (index / 2) as f32);
        let colour = if index >= shown {
            (SQUARE_OFF & 0xffffff00) | 0x10
        } else if index < lit {
            // The last lit square carries the secondary colour, so the chip says which way to
            // look.
            if chip.attention && index + 1 == lit {
                content.bullet
            } else {
                content.ring
            }
        } else {
            SQUARE_OFF
        };
        bar.p.fill(
            x + CHIP_PAD + column * (SQUARE + SQUARE_GAP),
            top + row * (SQUARE + SQUARE_GAP),
            SQUARE,
            SQUARE,
            2.0,
            colour,
        );
    }
    if let Some((glance, style)) = chip_glance(chip, content.bullet) {
        let mut at = x + CHIP_PAD + squares + 8.0;
        bar.p.fill(at, 13.0, 1.0, 14.0, 0.0, panel::EDGE);
        at += 1.0 + 8.0;
        if !glance.gauges.is_empty() {
            let mut gauge = |y: f32, h: f32, percent: u8| {
                bar.p.fill(at, y, GAUGE_W, h, h / 2.0, 0xffffff26);
                let filled = GAUGE_W * percent as f32 / 100.0;
                if filled > 0.0 {
                    bar.p.fill(
                        at,
                        y,
                        filled.max(h),
                        h,
                        h / 2.0,
                        card::ink(percent, content.bullet),
                    );
                }
            };
            gauge(14.0, 6.0, glance.gauges[0]);
            if let Some(second) = glance.gauges.get(1) {
                gauge(23.0, 3.0, *second);
            }
            at += GAUGE_W + 6.0;
        }
        bar.p.text(&glance.text, at, 20.0, &style);
    }
    bar.target(Target::Plugins, x, w);
}

/// The title of this screen's window fills what's left of the left column, from `x` to the
/// clock, dimmed where the keyboard isn't.
/// The focused window's title's size on every bar, in design pixels: a step above the bar's
/// other small text, so it reads easily through the tube's scanlines too.
const TITLE_SIZE: f32 = 15.0;

/// The focused window's title from `x`, kept clear of the clock's block at `centre_x`. Returns where
/// it ends, or `x` without one.
fn paint_title(bar: &mut Strip, content: &Content, x: f32, centre_x: f32) -> f32 {
    let title_ink = if content.keyboard_here {
        panel::TERTIARY
    } else {
        0x626b7cff
    };
    let title = Style::new(Face::Body, TITLE_SIZE, title_ink);
    let room = centre_x - 16.0 - x;
    if room <= 24.0 || content.title.is_empty() {
        return x;
    }
    let shown = text::ellipsize(&content.title, &title, room);
    bar.p.text(&shown, x, 20.0, &title);
    x + text::width(&shown, &title)
}

/// Right, from the edge inwards: the bell, the tray, the keyboard layout, and the pills that say a
/// state is on. Returns where they end on the left.
fn paint_right(bar: &mut Strip, content: &Content) -> f32 {
    let (wide, status) = (bar.wide, &content.status);
    let mut right = wide - 8.0 - 36.0;
    let bell = if content.do_not_disturb {
        icons::DND
    } else {
        icons::BELL
    };
    bar.p.icon(bell, right + 9.0, 11.0, 18.0, Some(INK));
    bar.target(Target::Bell, right, wide - right);
    // The unread badge, over the bell's top right corner.
    if content.unread > 0 {
        let count = if content.unread > 99 {
            "99+".to_string()
        } else {
            content.unread.to_string()
        };
        let style = Style::new(Face::MonoBold, 10.0, ink_on(content.bullet));
        let count_w = text::width(&count, &style);
        let badge_w = (count_w + 8.0).max(16.0);
        let badge_x = right + 36.0 - 2.0 - badge_w;
        bar.p.fill(badge_x, 6.0, badge_w, 16.0, 8.0, content.bullet);
        bar.attention.push((badge_x, badge_x + badge_w));
        bar.p
            .text(&count, badge_x + (badge_w - count_w) / 2.0, 14.0, &style);
    }

    let battery = status.battery.map(|(percent, charging)| {
        let ink = match (percent, charging) {
            (_, true) => content.ring,
            (..=15, false) => content.bullet,
            _ => INK,
        };
        (
            icons::battery(percent, charging.then_some(content.ring)),
            format!("{percent}%"),
            Style::new(Face::Body, 14.0, ink),
        )
    });
    let mut tray: Vec<(String, u32)> = vec![(
        if status.online {
            icons::WIFI
        } else {
            icons::WIFI_OFF
        }
        .to_string(),
        INK,
    )];
    if status.bluetooth {
        tray.push((icons::BLUETOOTH.to_string(), INK));
    }
    let volume = if status.muted {
        icons::VOLUME_MUTED
    } else {
        icons::VOLUME
    };
    tray.push((volume.to_string(), INK));
    let mut percent_w = 0.0;
    if let Some((icon, percent, style)) = &battery {
        tray.push((icon.clone(), u32::from_be_bytes(style.color)));
        percent_w = text::width(percent, style) + 11.0;
    }
    let tray_w = 22.0 + tray.len() as f32 * 18.0 + (tray.len() - 1) as f32 * 11.0 + percent_w;
    right -= 8.0 + tray_w;
    bar.target(Target::Tray, right, tray_w);
    let mut item_x = right + 11.0;
    for (icon, ink) in &tray {
        bar.p.icon(icon, item_x, 11.0, 18.0, Some(*ink));
        item_x += 18.0 + 11.0;
    }
    if let Some((_, percent, style)) = &battery {
        bar.p.text(percent, item_x, 20.0, style);
    }

    // Right beside the tray, while there are layouts to switch between: the one in use, as
    // Windows shows it beside its tray.
    if let Some(layout) = &content.layout {
        let style = Style {
            tracking: 0.06,
            ..Style::new(Face::MonoBold, 12.0, INK)
        };
        let w = 8.0 + text::width(layout, &style) + 8.0;
        right -= 4.0 + w;
        bar.p.text(layout, right + 8.0, 20.0, &style);
        bar.target(Target::Layout, right, w);
    }

    // Left of those, the apps a plugin puts on the bar, in its order from left to right, as
    // other desktops show apps' icons beside the system's. An app with no icon to show has the plain
    // placeholder its chip in Background Apps has.
    if !content.tray_apps.is_empty() {
        let w = APP_PAD + ICON + APP_PAD;
        // A wider gap than between the system's icons, so the apps read as a group of their own.
        right -= APPS_GAP + w * content.tray_apps.len() as f32;
        for (index, app) in content.tray_apps.iter().enumerate() {
            let x = right + w * index as f32;
            let icon_x = x + APP_PAD;
            match &app.icon {
                Some(icon) => bar.p.image(icon, icon_x, 11.0),
                None => crate::panel::app_placeholder(
                    &mut bar.p, &app.name, icon_x, 11.0, ICON, 5.0, 11.0,
                ),
            }
            // A dot on its corner, as its chip in Background Apps has, that glows as the bell's
            // badge does.
            if app.attention {
                let (dx, dy) = (icon_x + ICON - 3.0, 9.0);
                bar.p.fill(dx, dy, 5.0, 5.0, 2.5, content.bullet);
                bar.attention.push((dx, dx + 5.0));
            }
            bar.target(Target::App(index), x, w);
        }
    }

    // Left of the tray while Caps Lock is on: the key's arrow and the word, on a faint amber pill,
    // the way the red one says something is shared.
    if content.caps_lock {
        right = pill(
            bar,
            right,
            "CAPS",
            content.bullet,
            Mark::Icon(icons::CAPS_LOCK),
        )
        .0;
    }
    // While Awake is on: an open eye and the word, on a faint pill in the ring's colour, which
    // turns it off when clicked.
    if content.awake {
        let awake = content.ring | 0xff;
        let (x, w) = pill(bar, right, "AWAKE", awake, Mark::Icon(icons::EYE));
        bar.target(Target::Awake, x, w);
        right = x;
    }
    // While an app keeps the screen awake: Awake's eye again, with the app's name instead of the
    // word, so the bar says who is holding the wallpaper and the lock off.
    if !content.kept_awake.is_empty() {
        let colour = content.ring | 0xff;
        let (x, w) = pill(
            bar,
            right,
            &content.kept_awake,
            colour,
            Mark::Icon(icons::EYE),
        );
        bar.target(Target::KeptAwake, x, w);
        right = x;
    }
    // While anything is shared: a red dot and the word, on a faint red pill, which stops every
    // share when clicked.
    if content.sharing {
        let (x, w) = pill(bar, right, "SHARING", LIVE, Mark::Dot);
        bar.attention.push((x, x + w));
        bar.target(Target::Sharing, x, w);
        right = x;
    }
    right
}

/// What goes before a pill's word: an icon, or a dot.
enum Mark {
    Icon(&'static str),
    Dot,
}

/// A faint pill in `colour` saying a state is on, ending 8 short of `right`. Returns where it
/// starts and how wide it is.
fn pill(bar: &mut Strip, right: f32, word: &str, colour: u32, mark: Mark) -> (f32, f32) {
    let style = Style {
        tracking: 0.06,
        ..Style::new(Face::MonoBold, 12.0, colour)
    };
    let (lead, mark_w, gap, edge) = match mark {
        Mark::Icon(_) => (10.0, 14.0, 6.0, 0x70),
        Mark::Dot => (12.0, 8.0, 8.0, 0x80),
    };
    let w = lead + mark_w + gap + text::width(word, &style) + 12.0;
    let x = right - (8.0 + w);
    let p = &mut bar.p;
    p.fill(x, 8.0, w, 24.0, 12.0, (colour & 0xffffff00) | PILL);
    p.border(x, 8.0, w, 24.0, 12.0, 1.0, (colour & 0xffffff00) | edge);
    match mark {
        Mark::Icon(icon) => p.icon(icon, x + lead, 13.0, 14.0, Some(colour)),
        Mark::Dot => p.fill(x + lead, 16.0, 8.0, 8.0, 4.0, colour),
    }
    p.text(word, x + lead + mark_w + gap, 20.0, &style);
    (x, w)
}

/// How wide the docked window's slot is, in the bar's units.
const DOCK_SLOT: f32 = 132.0;

/// A gauge's width on the chip, in the bar's units.
const GAUGE_W: f32 = 18.0;

#[cfg(test)]
mod tests {
    use super::*;

    fn paint_plain(content: &Content, width: i32, scale: f64) -> Option<(Pixmap, Targets)> {
        paint(content, width, scale, BarStyle::Plain)
            .map(|painted| (painted.pixmap, painted.targets))
    }

    #[test]
    fn the_marker_slides_leading_edge_first_and_gathers_up_on_arrival() {
        let mut bar = Bar::default();
        let at = |active: usize, labels: &[&str]| Content {
            active,
            labels: labels.iter().map(|label| label.to_string()).collect(),
            ..content()
        };
        let numbers = ["1", "2", "3", "4", "5"];
        bar.follow(
            &at(0, &numbers),
            1536,
            &BarDraw {
                scale: 1.25,
                wall: 10.0,
                reduced_motion: false,
                ..draw(1536, BarStyle::Plain)
            },
        );
        assert_eq!(
            bar.marker.unwrap().sliding(10.0),
            None,
            "a new bar starts at rest"
        );
        let chips = workspace_chips(&at(2, &numbers), design_width(1536, 1.25));
        let (from, to) = (
            (chips[0].1, chips[0].1 + chips[0].2),
            (chips[2].1, chips[2].1 + chips[2].2),
        );
        bar.follow(
            &at(2, &numbers),
            1536,
            &BarDraw {
                scale: 1.25,
                wall: 10.0,
                reduced_motion: false,
                ..draw(1536, BarStyle::Plain)
            },
        );
        let marker = bar.marker.unwrap();
        let (left, right) = marker.sliding(10.15).unwrap();
        assert!(right - left > from.1 - from.0, "stretched on the way");
        assert!((right - from.1) / (to.1 - from.1) > (left - from.0) / (to.0 - from.0));
        assert_eq!(marker.sliding(10.0 + MARKER_TRAIL), None);
        assert_eq!(marker.left.value(10.0 + MARKER_TRAIL)[0] as f32, to.0);
        assert_eq!(marker.right.value(10.0 + MARKER_TRAIL)[0] as f32, to.1);
        // Sent back mid-slide, it sets off from where it's drawn.
        bar.follow(
            &at(0, &numbers),
            1536,
            &BarDraw {
                scale: 1.25,
                wall: 10.15,
                reduced_motion: false,
                ..draw(1536, BarStyle::Plain)
            },
        );
        let (l, r) = bar.marker.unwrap().sliding(10.15).unwrap();
        assert!((l - left).abs() < 1e-3 && (r - right).abs() < 1e-3);
        // With reduced motion it jumps.
        bar.follow(
            &at(4, &numbers),
            1536,
            &BarDraw {
                scale: 1.25,
                wall: 10.2,
                reduced_motion: true,
                ..draw(1536, BarStyle::Plain)
            },
        );
        assert_eq!(bar.marker.unwrap().sliding(10.2), None);
        // On a narrow bar, where only the one in front shows its name, it heads for that name.
        let long = ["Messages", "Browsing", "Documents", "Music", "Terminal"];
        bar.follow(
            &at(1, &long),
            400,
            &BarDraw {
                scale: 1.0,
                wall: 11.0,
                ..draw(400, BarStyle::Plain)
            },
        );
        let chips = workspace_chips(&at(1, &long), design_width(400, 1.0));
        assert_eq!(chips[0].0, "1");
        assert_eq!(
            bar.marker.unwrap().right.to[0] as f32,
            chips[1].1 + chips[1].2
        );
        // A workspace the bar has no chip for has no marker.
        bar.follow(
            &at(7, &numbers),
            1536,
            &BarDraw {
                scale: 1.25,
                wall: 12.0,
                reduced_motion: false,
                ..draw(1536, BarStyle::Plain)
            },
        );
        assert!(bar.marker.is_none());
    }

    #[test]
    fn the_picture_has_no_marker_and_every_number_is_painted_lit_apart_for_it() {
        let quiet = Content {
            active: 0,
            ..content()
        };
        let chips = workspace_chips(&quiet, design_width(1536, 1.0));
        let painted = paint(&quiet, 1536, 1.0, BarStyle::Plain).unwrap();
        // Design pixels to device ones.
        let f = device_size(1536, 1.0).1 as f32 / TALL;
        let lit = panel::lighter(quiet.ring, 1.0 / 3.0);
        let near = |pixel: resvg::tiny_skia::PremultipliedColorU8, colour: u32| {
            let rgb = [
                (colour >> 24) as u8,
                (colour >> 16) as u8,
                (colour >> 8) as u8,
            ];
            pixel.alpha() > 200
                && [pixel.red(), pixel.green(), pixel.blue()]
                    .iter()
                    .zip(rgb)
                    .all(|(a, b)| a.abs_diff(b) < 30)
        };
        let lit_in = |pixmap: &Pixmap, from: f32, to: f32| {
            ((from * f) as u32..(to * f) as u32)
                .any(|px| (8..32).any(|py| near(pixmap.pixel(px, py).unwrap(), lit)))
        };
        let numbers = &painted.numbers;
        for &(_, x, w) in &chips {
            assert!(
                !lit_in(&painted.pixmap, x, x + w),
                "nothing lit in the picture"
            );
            assert!(
                lit_in(&numbers.pixmap, x, x + w),
                "each number lit for the marker"
            );
        }
        let last = chips.last().unwrap();
        assert_eq!(numbers.span, (WORKSPACES_AT, last.1 + last.2));
        assert!(!lit_in(&numbers.pixmap, last.1 + last.2, 1500.0));
        assert_eq!(painted.marker, Some((chips[0].1, chips[0].1 + chips[0].2)));
    }

    fn draw(width: i32, style: BarStyle) -> BarDraw {
        BarDraw {
            width,
            scale: 1.25,
            now: 10.0,
            wall: 10.0,
            alpha: 1.0,
            style,
            reduced_motion: false,
            typing: false,
            shown: true,
            power_saver: false,
            camera: 0.0,
        }
    }

    #[test]
    fn the_marker_slides_without_the_bar_being_painted_again() {
        let mut bar = Bar::default();
        let on = |active| Content {
            active,
            ..content()
        };
        let at = |wall: f64| BarDraw {
            wall,
            ..draw(1536, BarStyle::Plain)
        };
        assert!(bar.lay_out(on(0), &at(10.0)).is_some(), "painted at first");
        // Going to workspace 3 changes what the bar says once.
        assert!(bar.lay_out(on(2), &at(10.0)).is_some());
        let mut seen = Vec::new();
        for frame in 1..=30 {
            let wall = 10.0 + frame as f64 / 60.0;
            assert!(bar.lay_out(on(2), &at(wall)).is_none(), "not painted again");
            seen.push(bar.marker.unwrap().edges(wall));
        }
        seen.dedup();
        assert!(seen.len() > 10, "while the marker moves: {}", seen.len());
        assert_eq!(bar.marker.unwrap().sliding(10.0 + MARKER_TRAIL), None);
    }

    #[test]
    fn the_tubes_air_moves_only_on_the_keyboards_screen_and_stands_still_elsewhere() {
        let mut here = Bar::default();
        let mut elsewhere = Bar::default();
        let lit = draw(1536, BarStyle::Tube);
        here.lay_out(content(), &lit);
        elsewhere.lay_out(
            Content {
                keyboard_here: false,
                ..content()
            },
            &lit,
        );
        assert!(here.moves(&lit) && !elsewhere.moves(&lit));
        let (here, elsewhere) = (
            here.look(&lit, tube::Kind::Air).unwrap(),
            elsewhere.look(&lit, tube::Kind::Air).unwrap(),
        );
        assert!(here.moves && !elsewhere.moves);
        assert!(here.strength > elsewhere.strength);
        // Fading to the wallpaper, it stands still too.
        assert!(!Bar::default().moves(&BarDraw {
            shown: false,
            ..lit
        }));
    }

    #[test]
    fn in_power_saver_the_tubes_air_stands_still_and_moves_again_when_the_mode_changes() {
        let lit = draw(1536, BarStyle::Tube);
        let mut bar = Bar::default();
        bar.lay_out(content(), &lit);
        let saving = BarDraw {
            power_saver: power_saver(Some("power-saver")),
            ..lit
        };
        assert!(!bar.moves(&saving));
        for profile in [Some("balanced"), Some("performance"), Some("unknown"), None] {
            let draw = BarDraw {
                power_saver: power_saver(profile),
                ..lit
            };
            assert!(bar.moves(&draw), "it moves with {profile:?}");
        }
    }

    #[test]
    fn with_reduced_motion_the_tubes_air_and_the_marker_stand_still() {
        let mut bar = Bar::default();
        let reduced = BarDraw {
            reduced_motion: true,
            ..draw(1536, BarStyle::Tube)
        };
        bar.lay_out(content(), &reduced);
        assert!(!bar.moves(&reduced), "the air holds still");
        // The marker jumps to a new workspace rather than sliding.
        bar.lay_out(
            Content {
                active: 3,
                ..content()
            },
            &reduced,
        );
        assert_eq!(bar.marker.unwrap().sliding(reduced.wall), None);
    }

    fn content() -> Content {
        Content {
            active: 1,
            home: None,
            occupied: vec![true, true, false, false, false],
            elsewhere: vec![false; 5],
            arranged: vec![false, false, true, false, false],
            keyboard_here: true,
            labels: (1..=5).map(|n| n.to_string()).collect(),
            title: "Firefox".into(),
            mode: Some(("BULLET TIME", panel::AMBER)),
            ring: 0x42d3ffff,
            bullet: panel::AMBER,
            status: Shown {
                time: "17:24".into(),
                date: "Fri 11 Sep".into(),
                battery: Some((93, false)),
                bluetooth: true,
                ..Shown::default()
            },
            do_not_disturb: false,
            unread: 0,
            sharing: false,
            caps_lock: false,
            awake: false,
            kept_awake: Default::default(),
            layout: None,
            plugins: None,
            tray_apps: Default::default(),
            plugins_open: false,
            dock: None,
        }
    }

    #[test]
    fn the_tubes_air_flows_round_whats_on_the_bar_found_as_it_is_painted() {
        let tube = draw(1536, BarStyle::Tube);
        let mut bar = Bar::default();
        bar.lay_out(content(), &tube);
        let look = bar.look(&tube, tube::Kind::Air).unwrap();
        let found: Vec<(f32, f32)> = look
            .bodies
            .iter()
            .copied()
            .filter(|body| body.0 >= 0.0)
            .collect();
        assert!(found.len() >= 3, "{found:?}");
        // The apps button and the workspaces are one, at the left; the icons are at the right.
        let marker = bar.marker.unwrap().edges(tube.wall);
        assert!(found[0].0 < 20.0 && found[0].1 > marker.1, "{found:?}");
        assert!(found.last().unwrap().1 > design_width(1536, tube.scale) - 40.0);
        assert!(found.windows(2).all(|pair| pair[0].1 < pair[1].0));
    }

    #[test]
    fn on_the_tube_the_marker_leaves_an_afterglow_only_while_it_slides() {
        let tube = draw(1536, BarStyle::Tube);
        let mut bar = Bar::default();
        bar.lay_out(content(), &tube);
        let marker = bar.marker.unwrap();
        let rest = marker.edges(tube.wall);
        assert_eq!(
            marker.trail(tube.wall),
            [rest; 4],
            "at rest, nothing trails"
        );
        bar.lay_out(
            Content {
                active: 3,
                ..content()
            },
            &tube,
        );
        let marker = bar.marker.unwrap();
        let trail = marker.trail(tube.wall + 0.12);
        assert!(trail[0].0 > trail[3].0, "newest first: {trail:?}");
        // Once it has stopped and its afterglow has had time to fade, the trail is still again.
        let settled = tube.wall + MARKER_TRAIL + 4.0 * marker::TRAIL_STEP;
        assert_eq!(marker.trail(settled), [marker.edges(settled); 4]);
    }

    #[test]
    fn the_overview_button_fits_the_name_budget() {
        let (_, targets) = paint_plain(&content(), 1536, 1.25).unwrap();
        let area = |wanted: Target| area(&targets, wanted).unwrap();
        let (last, overview) = (area(Target::Workspace(4)), area(Target::Overview));
        assert!(
            overview.loc.x >= last.loc.x + last.size.w,
            "after the workspaces"
        );
        assert!(overview.loc.x + overview.size.w < area(Target::Clock).loc.x);
        // Names that fit only without the button go by their numbers.
        let wide = 1200.0;
        let chips_only = (wide / 3.0 - 8.0) / 5.0 - 6.0 - 16.0;
        assert!(!names_fit(&[chips_only; 5], wide));
        assert!(names_fit(&[chips_only - 10.0; 5], wide));
    }

    #[test]
    fn the_status_chips_show_only_while_on_and_line_up_left_of_the_tray() {
        let (_, quiet) = paint_plain(&content(), 1536, 1.25).unwrap();
        for chip in [Target::Sharing, Target::Awake, Target::Layout] {
            assert_eq!(area(&quiet, chip), None, "{chip:?} while off");
        }
        let all = Content {
            sharing: true,
            awake: true,
            caps_lock: true,
            layout: Some("GB".into()),
            ..content()
        };
        let (_, targets) = paint_plain(&all, 1536, 1.25).unwrap();
        // The red dot, Awake and the layout, left to right, none over the next or the tray.
        let order = [Target::Sharing, Target::Awake, Target::Layout, Target::Tray]
            .map(|target| area(&targets, target).unwrap_or_else(|| panic!("{target:?} shows")));
        for pair in order.windows(2) {
            assert!(
                pair[0].loc.x + pair[0].size.w <= pair[1].loc.x,
                "{:?} {:?}",
                pair[0],
                pair[1]
            );
        }
    }

    /// The promise in the guide: the apps a plugin puts on the bar sit left of the tray and the
    /// layout, in its order from left to right, with the pills further left, each a button of its
    /// own.
    #[test]
    fn apps_on_the_bar_sit_beside_the_tray_each_a_button() {
        let (_, none) = paint_plain(&content(), 1536, 1.25).unwrap();
        assert!(!none.iter().any(|(t, _)| matches!(t, Target::App(_))));
        let app = |name: &str, attention| TrayApp {
            key: format!(":1.{name}/StatusNotifierItem"),
            name: name.into(),
            icon: None,
            attention,
        };
        let shown = Content {
            awake: true,
            layout: Some("GB".into()),
            tray_apps: vec![app("Network", false), app("Chat", true)].into(),
            ..content()
        };
        let (_, targets) = paint_plain(&shown, 1536, 1.25).unwrap();
        let order = [
            Target::Awake,
            Target::App(0),
            Target::App(1),
            Target::Layout,
            Target::Tray,
        ]
        .map(|target| area(&targets, target).unwrap_or_else(|| panic!("{target:?} shows")));
        for pair in order.windows(2) {
            assert!(
                pair[0].loc.x + pair[0].size.w <= pair[1].loc.x,
                "{:?} {:?}",
                pair[0],
                pair[1]
            );
        }
        // As wide as the bell's button, near enough: big enough to hit.
        assert!(order[2].size.w >= 24.0, "{:?}", order[2]);
    }

    #[test]
    fn a_docked_window_has_a_slot_over_its_pane_and_the_bar_runs_on_into_the_frame() {
        let (plain, quiet) = paint_plain(&content(), 1536, 1.25).unwrap();
        assert!(!quiet.iter().any(|(target, _)| *target == Target::Dock));
        let docked = |span| Content {
            dock: Some(span),
            ..content()
        };
        let area = |targets: &Targets, wanted: Target| area(targets, wanted).unwrap();
        // The slot stands just left of the tray, and stays there whatever size the pane is.
        let (pixmap, targets) = paint_plain(&docked((1000, 1536)), 1536, 1.25).unwrap();
        let (slot, tray) = (area(&targets, Target::Dock), area(&targets, Target::Tray));
        assert!(slot.loc.x + slot.size.w <= tray.loc.x, "{slot:?} {tray:?}");
        assert!(
            tray.loc.x - (slot.loc.x + slot.size.w) < 12.0,
            "{slot:?} {tray:?}"
        );
        for span in [(760, 1536), (1300, 1536), (1500, 1536)] {
            let (_, targets) = paint_plain(&docked(span), 1536, 1.25).unwrap();
            assert_eq!(area(&targets, Target::Dock), slot, "{span:?}");
        }
        // The line along the bar's foot stops where the frame takes over.
        let foot = |pixmap: &Pixmap, x: u32| pixmap.pixel(x, pixmap.height() - 1).unwrap();
        assert_ne!(foot(&pixmap, 400), foot(&pixmap, 1400));
        assert_eq!(foot(&pixmap, 400), foot(&plain, 400));
        assert_ne!(foot(&pixmap, 1400), foot(&plain, 1400));
    }

    #[test]
    fn the_tubes_picture_is_the_focus_bars_with_its_foot_line() {
        let content = content();
        let tube = paint(&content, 1536, 1.0, BarStyle::Tube).unwrap();
        let plain = paint(&content, 1536, 1.0, BarStyle::Plain).unwrap();
        assert_eq!(tube.pixmap.data(), plain.pixmap.data());
        // Only the tube looks for what its air flows round; the focus bar skips the work.
        assert!(tube.bodies.iter().any(|body| body.0 >= 0.0));
        assert_eq!(plain.bodies, tube::NO_BODIES);
    }

    #[test]
    fn islands_sit_round_whats_on_the_bar_with_clear_gaps_between() {
        let rect = Place::of(BarStyle::Islands).rect(1536);
        let islands = paint(&content(), rect.w, 1.0, BarStyle::Islands).unwrap();
        let strip = paint(&content(), rect.w, 1.0, BarStyle::FloatingStrip).unwrap();
        // Positions in the bar's units, read off the picture's screen pixels.
        let f = islands.pixmap.height() as f32 / TALL;
        let alpha = |pixmap: &Pixmap, x: f32| pixmap.pixel((x * f) as u32, 16).unwrap().alpha();
        // Under the workspaces, the clock and the bell there is glass, as on the strip.
        let middle = (islands.clock.0 + islands.clock.1) / 2.0;
        let wide = islands.pixmap.width() as f32 / f;
        for x in [60.0, middle, wide - 30.0] {
            assert!(alpha(&islands.pixmap, x) > 0xf0, "glass at {x}");
        }
        // Between them, where the strip has glass, the islands leave the screen clear.
        let gap = islands.clock.0 / 2.0 + 200.0;
        assert!(alpha(&strip.pixmap, gap) > 0xf0);
        assert_eq!(alpha(&islands.pixmap, gap), 0, "clear at {gap}");
        // It sits where the strip does, so windows tile below it the same way.
        assert_eq!(rect, Place::of(BarStyle::FloatingStrip).rect(1536));
    }

    #[test]
    fn on_islands_only_the_islands_are_glass_to_knock_on() {
        let islands = draw(1536, BarStyle::Islands);
        let mut bar = Bar::default();
        bar.lay_out(content(), &islands);
        let y = bar.area().loc.y + 10.0;
        let clock = bar.area_of(Target::Clock).unwrap();
        let middle = clock.loc.x + clock.size.w / 2.0;
        assert!(bar.on_glass((middle, y).into()), "on the clock's island");
        assert!(
            !bar.on_glass((middle / 2.0 + 100.0, y).into()),
            "not between the islands"
        );
        // Any other bar is glass all the way across.
        let strip = draw(1536, BarStyle::FloatingStrip);
        let mut whole = Bar::default();
        whole.lay_out(content(), &strip);
        assert!(whole.on_glass((middle / 2.0 + 100.0, y).into()));
    }

    #[test]
    fn the_wind_tunnels_air_moves_unless_motion_is_reduced() {
        for reduced_motion in [false, true] {
            let tunnel = BarDraw {
                reduced_motion,
                ..draw(1536, BarStyle::WindTunnel)
            };
            let mut bar = Bar::default();
            bar.lay_out(content(), &tunnel);
            assert_eq!(bar.glass_moves(&tunnel), !reduced_motion);
            let look = bar.glass_look(&tunnel).unwrap();
            assert_eq!(look.camera, tunnel.camera, "it follows this screen's view");
        }
    }

    #[test]
    fn a_change_of_workspace_degausses_the_tube_where_the_marker_goes_unless_motion_is_reduced() {
        // Only the glitching tube degausses, so no other style leaves one waiting for it.
        for style in BarStyle::ALL {
            let other = draw(1536, style);
            let mut bar = Bar::default();
            bar.lay_out(content(), &other);
            bar.lay_out(
                Content {
                    active: 3,
                    ..content()
                },
                &other,
            );
            assert_eq!(
                bar.tube.degauss_asked(),
                style == BarStyle::GlitchTube,
                "{style:?}"
            );
        }
        for reduced_motion in [false, true] {
            let tube = BarDraw {
                reduced_motion,
                ..draw(1536, BarStyle::GlitchTube)
            };
            let mut bar = Bar::default();
            bar.lay_out(content(), &tube);
            assert!(!bar.tube.degauss_asked(), "not on first showing");
            bar.lay_out(
                Content {
                    active: 3,
                    ..content()
                },
                &tube,
            );
            assert_eq!(bar.tube.degauss_asked(), !reduced_motion);
        }
    }

    #[test]
    fn the_standard_bar_is_the_focus_bar_without_the_dim() {
        assert!(dims_while_typing(BarStyle::Plain));
        for style in BarStyle::ALL
            .into_iter()
            .filter(|style| *style != BarStyle::Plain)
        {
            assert!(!dims_while_typing(style), "{style:?}");
        }
        let standard = paint(&content(), 1536, 1.25, BarStyle::Standard).unwrap();
        let focus = paint(&content(), 1536, 1.25, BarStyle::Plain).unwrap();
        assert_eq!(
            standard.pixmap.data(),
            focus.pixmap.data(),
            "the same picture"
        );
        assert_eq!(
            Place::of(BarStyle::Standard).rect(1536),
            Place::of(BarStyle::Plain).rect(1536)
        );
    }

    #[test]
    fn the_glitch_tube_holds_still_wherever_the_tube_does() {
        for style in [BarStyle::Tube, BarStyle::GlitchTube] {
            let mut bar = Bar::default();
            let here = draw(1536, style);
            bar.lay_out(content(), &here);
            assert!(bar.moves(&here), "{style:?}");
            for still in [
                BarDraw {
                    reduced_motion: true,
                    ..here
                },
                BarDraw {
                    power_saver: true,
                    ..here
                },
                BarDraw {
                    shown: false,
                    ..here
                },
            ] {
                assert!(!bar.moves(&still), "{style:?}");
            }
        }
        assert_eq!(
            Drawn::of(BarStyle::GlitchTube),
            Drawn::Tube(tube::Kind::Glitch)
        );
        assert_eq!(Drawn::of(BarStyle::WindTunnel), Drawn::Glass);
        assert_eq!(Drawn::of(BarStyle::Islands), Drawn::Painted);
    }

    #[test]
    fn a_floating_strip_has_round_corners_and_clicks_reach_the_edges() {
        let rect = Place::of(BarStyle::FloatingStrip).rect(1536);
        let strip = paint(&content(), rect.w, 1.0, BarStyle::FloatingStrip).unwrap();
        assert_eq!(
            strip.pixmap.pixel(0, 0).unwrap().alpha(),
            0,
            "a rounded corner"
        );
        assert!(
            strip.pixmap.pixel(756, 16).unwrap().alpha() > 0xf0,
            "the panels' glass"
        );
        let targets = placed(strip.targets, rect, 1536);
        let apps = targets.iter().find(|(t, _)| *t == Target::Apps).unwrap().1;
        let bell = targets.iter().find(|(t, _)| *t == Target::Bell).unwrap().1;
        assert_eq!(
            (apps.loc.x, apps.loc.y),
            (0.0, 0.0),
            "from the screen's corner"
        );
        assert_eq!(bell.loc.x + bell.size.w, 1536.0, "to the screen's side");
        assert_eq!(
            apps.size.h,
            (rect.y + rect.h) as f64,
            "down to the strip's foot"
        );
    }

    #[test]
    fn names_show_while_they_fit_and_only_the_one_in_front_when_they_dont() {
        let wide_names = |labels: Vec<String>| {
            let content = Content {
                occupied: vec![false; labels.len()],
                labels,
                ..content()
            };
            let (_, targets) = paint_plain(&content, 1536, 1.25).unwrap();
            targets
                .iter()
                .filter(|(target, _)| matches!(target, Target::Workspace(_)))
                .map(|(_, area)| area.size.w)
                .collect::<Vec<_>>()
        };
        let short = wide_names(vec!["Mail".into(), "Web".into(), "3".into()]);
        assert!(short[0] > short[2], "a name is wider than a number");
        let long: Vec<String> = (0..12)
            .map(|n| format!("A long workspace name {n}"))
            .collect();
        let widths = wide_names(long);
        assert_eq!(widths.len(), 12);
        assert!(
            widths[1] > widths[0],
            "only the one in front keeps its name"
        );
    }

    /// The pixel at a point in logical pixels, as red, green and blue.
    fn pixel(pixmap: &Pixmap, x: f64, y: f64, scale: f64) -> [u8; 3] {
        let at = pixmap
            .pixel((x * scale) as u32, (y * scale) as u32)
            .unwrap()
            .demultiply();
        [at.red(), at.green(), at.blue()]
    }

    #[test]
    fn the_home_ring_and_the_grey_underline_mark_their_workspaces() {
        let scale = 1.25;
        let looking = Content {
            active: 3,
            home: Some(0),
            ..content()
        };
        let (pixmap, targets) = paint_plain(&looking, 1536, scale).unwrap();
        let button = |index| area(&targets, Target::Workspace(index)).unwrap();
        let cyan = |[r, g, b]: [u8; 3]| b > 120 && g > 90 && r < 100;
        let amber = |[r, g, b]: [u8; 3]| r > 120 && g > 80 && b < 100;
        // Clicks take the bar's whole height, but the buttons are drawn 7 to 33 of its 40 units
        // down.
        let unit = HEIGHT as f64 / TALL as f64;
        let (top, bottom) = (7.0 * unit, 33.0 * unit);
        // The ring down the left edge of home's button, in bullet time's colour, and not of any
        // other.
        let edge = |pixmap: &Pixmap, index| {
            let area = button(index);
            pixel(pixmap, area.loc.x + 0.4, (top + bottom) / 2.0, scale)
        };
        assert!(amber(edge(&pixmap, 0)));
        assert!(!amber(edge(&pixmap, 2)));
        let (unringed, _) = paint_plain(
            &Content {
                home: None,
                ..looking.clone()
            },
            1536,
            scale,
        )
        .unwrap();
        assert!(!amber(edge(&unringed, 0)));

        // One another screen shows is underlined in grey. The highlight's band is the marker's,
        // drawn over the picture.
        let (other, _) = paint_plain(
            &Content {
                keyboard_here: false,
                elsewhere: vec![false, true, false, false, false],
                ..looking
            },
            1536,
            scale,
        )
        .unwrap();
        let band = |pixmap: &Pixmap, index| {
            let area = button(index);
            // The middle of the underline, the button's last two units, 31 to 33 of 40, on the
            // picture's own rows.
            let row = 32.0 * pixmap.height() as f64 / TALL as f64 / scale;
            pixel(pixmap, area.loc.x + area.size.w / 2.0, row, scale)
        };
        assert!(!cyan(band(&other, 3)));
        assert!(
            !cyan(band(&pixmap, 3)),
            "no highlight painted into the picture"
        );
        let [r, g, b] = band(&other, 1);
        assert!(
            r > 80 && g > 80 && b > 80 && !cyan([r, g, b]),
            "grey: {r} {g} {b}"
        );
        assert!(
            band(&pixmap, 1).iter().all(|channel| *channel < 80),
            "no underline while it's on no other screen"
        );
    }

    fn area(targets: &Targets, wanted: Target) -> Option<Rectangle<f64, Logical>> {
        targets
            .iter()
            .find(|(target, _)| *target == wanted)
            .map(|(_, area)| *area)
    }

    fn chip(on: usize, glance: Option<(&str, Vec<u8>)>) -> crate::plugins::Chip {
        crate::plugins::Chip {
            installed: 3,
            on,
            glance: glance.map(|(text, gauges)| crate::plugins::Glance {
                text: text.into(),
                gauges,
            }),
            attention: false,
        }
    }

    #[test]
    fn the_chip_follows_the_date_and_the_block_stays_centred() {
        let (_, plain) = paint_plain(&content(), 1536, 1.25).unwrap();
        assert_eq!(area(&plain, Target::Plugins), None, "no plugins, no chip");
        let with = Content {
            plugins: Some(chip(2, Some(("81%", vec![62, 81])))),
            ..content()
        };
        let (_, targets) = paint_plain(&with, 1536, 1.25).unwrap();
        let (clock, chip) = (
            area(&targets, Target::Clock).unwrap(),
            area(&targets, Target::Plugins).unwrap(),
        );
        assert!(chip.loc.x > clock.loc.x + clock.size.w, "after the date");
        let left = clock.loc.x;
        let right = chip.loc.x + chip.size.w;
        assert!(((left + right) / 2.0 - 768.0).abs() < 1.0, "{left} {right}");
        assert!(clock.loc.x < area(&plain, Target::Clock).unwrap().loc.x);
    }

    /// The chip sits on the bar's middle, as the workspaces' buttons do: as much bar shows above
    /// its edge as below it.
    #[test]
    fn the_chip_is_centred_on_the_bar_from_top_to_bottom() {
        for scale in [1.0, 1.25, 2.0] {
            let open = Content {
                plugins: Some(chip(1, Some(("3", Vec::new())))),
                plugins_open: true,
                ..content()
            };
            let (pixmap, targets) = paint_plain(&open, 1536, scale).unwrap();
            let chip = area(&targets, Target::Plugins).unwrap();
            let x = ((chip.loc.x + chip.size.w / 2.0) * scale) as u32;
            let edge: Vec<u32> = (0..pixmap.height())
                .filter(|y| {
                    let pixel = pixmap.pixel(x, *y).unwrap().demultiply();
                    // The cyan edge, however softly a fractional scale draws it.
                    pixel.blue() >= 100 && u16::from(pixel.blue()) > 3 * u16::from(pixel.red())
                })
                .collect();
            let (top, bottom) = (edge[0], *edge.last().unwrap());
            let above = top;
            let below = pixmap.height() - 1 - bottom;
            assert!(
                above.abs_diff(below) <= 1 + (scale as u32),
                "scale {scale}: {above} above, {below} below"
            );
        }
    }

    #[test]
    fn the_chip_is_as_wide_as_its_headline_needs() {
        let squares = chip_width(&chip(1, None));
        let text = chip_width(&chip(1, Some(("18:42", Vec::new()))));
        let gauges = chip_width(&chip(1, Some(("18:42", vec![40]))));
        assert!(squares < text && text < gauges);
    }

    #[test]
    fn the_bar_is_painted_one_pixel_per_screen_pixel() {
        let tall = |scale: f64| (HEIGHT as f64 * scale).round() as u32;
        let (pixmap, _) = paint_plain(&content(), 1536, 1.25).unwrap();
        assert_eq!((pixmap.width(), pixmap.height()), (1920, tall(1.25)));
        let (pixmap, _) = paint_plain(&content(), 1280, 2.0).unwrap();
        assert_eq!((pixmap.width(), pixmap.height()), (2560, tall(2.0)));
    }

    #[test]
    fn clicks_find_the_workspaces_clock_and_bell() {
        let (_, targets) = paint_plain(&content(), 1536, 1.25).unwrap();
        let workspaces: Vec<_> = targets
            .iter()
            .filter(|(target, _)| matches!(target, Target::Workspace(_)))
            .map(|(_, area)| *area)
            .collect();
        assert_eq!(workspaces.len(), 5);
        assert!(
            workspaces
                .windows(2)
                .all(|pair| pair[0].loc.x + pair[0].size.w <= pair[1].loc.x),
            "left to right, without overlapping"
        );

        let bar = Bar {
            targets,
            ..Bar::default()
        };
        let third = workspaces[2];
        assert_eq!(
            bar.target_at(third.loc.x + 2.0, third.loc.y + 2.0),
            Some(Target::Workspace(2))
        );
        assert_eq!(bar.target_at(768.0, 16.0), Some(Target::Clock));
        assert_eq!(bar.target_at(1525.0, 16.0), Some(Target::Bell));
        assert_eq!(bar.target_at(768.0, 60.0), None, "below the bar");
        assert_eq!(
            bar.target_at(third.loc.x + 2.0, 0.0),
            Some(Target::Workspace(2)),
            "the top edge of the screen"
        );
        assert_eq!(bar.target_at(768.0, 0.0), Some(Target::Clock));
        assert_eq!(
            bar.target_at(0.0, 0.0),
            Some(Target::Apps),
            "the top left corner"
        );
        assert_eq!(
            bar.target_at(1535.9, 0.0),
            Some(Target::Bell),
            "the top right corner"
        );
    }
}
