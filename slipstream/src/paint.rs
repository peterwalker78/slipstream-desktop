//! Painting Slipstream's own surfaces (the bar, the explorer, the key hint) on the CPU with
//! tiny-skia, laid out in whatever units the caller likes and drawn at the screen's own
//! resolution, so text stays sharp at fractional scales.

use std::path::Path;

use resvg::{
    tiny_skia::{
        self, FillRule, FilterQuality, Mask, Paint, PathBuilder, Pixmap, PixmapPaint, Stroke,
        Transform,
    },
    usvg,
};
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            ImportMem, Renderer,
            element::{
                Kind,
                memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
            },
        },
    },
    utils::{Logical, Point, Rectangle, Size, Transform as OutputTransform},
};

use crate::{
    icons,
    text::{self, Style},
};

/// A buffer the renderer can show, one pixel per screen pixel.
pub fn buffer(pixmap: &Pixmap) -> MemoryRenderBuffer {
    MemoryRenderBuffer::from_slice(
        pixmap.data(),
        Fourcc::Abgr8888,
        (pixmap.width() as i32, pixmap.height() as i32),
        1,
        OutputTransform::Normal,
        None,
    )
}

/// An empty buffer of `size` pixels, one per screen pixel, to be painted with `repaint`.
pub fn blank(size: (i32, i32)) -> MemoryRenderBuffer {
    MemoryRenderBuffer::new(Fourcc::Abgr8888, size, 1, OutputTransform::Normal, None)
}

/// Paints `buffer` in place: `draw` is handed its pixels, and `damage` is the part it changed.
/// The renderer then updates the texture it already holds for the buffer rather than making a
/// new one, so a picture that changes many times a second costs no allocation or new texture.
pub fn repaint(
    buffer: &mut MemoryRenderBuffer,
    damage: Rectangle<i32, smithay::utils::Buffer>,
    draw: impl FnOnce(&mut [u8]),
) {
    let _ = buffer.render().draw(|pixels| {
        draw(pixels);
        Ok::<_, std::convert::Infallible>(vec![damage])
    });
}

fn paint_of(rgba: u32) -> Paint<'static> {
    let [r, g, b, a] = rgba.to_be_bytes();
    let mut paint = Paint::default();
    paint.set_color_rgba8(r, g, b, a);
    paint.anti_alias = true;
    paint
}

fn rounded(x: f32, y: f32, w: f32, h: f32, radius: f32) -> Option<tiny_skia::Path> {
    // Nothing to fill: a shape shrunk to nothing as it animates in or out. tiny-skia would warn
    // about an empty path on every frame it's asked to fill one.
    if !(w > 0.0 && h > 0.0) {
        return None;
    }
    let r = radius.min(w / 2.0).min(h / 2.0);
    if r <= 0.0 {
        return Some(PathBuilder::from_rect(tiny_skia::Rect::from_xywh(
            x, y, w, h,
        )?));
    }
    // Cubic control points this far in from each corner approximate a quarter circle.
    let k = r * (1.0 - 0.552_284_8);
    let mut path = PathBuilder::new();
    path.move_to(x + r, y);
    path.line_to(x + w - r, y);
    path.cubic_to(x + w - k, y, x + w, y + k, x + w, y + r);
    path.line_to(x + w, y + h - r);
    path.cubic_to(x + w, y + h - k, x + w - k, y + h, x + w - r, y + h);
    path.line_to(x + r, y + h);
    path.cubic_to(x + k, y + h, x, y + h - k, x, y + h - r);
    path.line_to(x, y + r);
    path.cubic_to(x, y + k, x + k, y, x + r, y);
    path.close();
    path.finish()
}

/// How a glass card looks: its corners, the shadow it casts, its fill and the faint edge inside it.
#[derive(Debug, Clone, Copy)]
pub struct CardStyle {
    pub radius: f32,
    pub shadow: Shadow,
    pub fill: u32,
    pub edge: u32,
}

/// The shadow something casts, chosen by what it is. Every shadow is made the same way: a tight,
/// darker contact shadow hugging the edge and a wide, faint one around it that falls a little
/// lower, both sized from how far the thing stands off what's behind it. Each fades out along a
/// smooth curve rather than in steps, so nothing bands on a light background, and both are black
/// and faint enough to read the same over white, colour or a picture; over near-black the card's
/// own edge does the separating.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shadow {
    /// How far it stands off, in layout units.
    lift: f32,
    /// How dark, 1 as made.
    strength: f32,
}

/// One part of a shadow: the box moved `down`, grown by `spread` (shrunk when negative), and
/// fading from `alpha` to nothing across `soft` either side of its outline.
#[derive(Debug, Clone, Copy)]
struct ShadowPart {
    down: f32,
    spread: f32,
    soft: f32,
    alpha: f32,
}

impl Shadow {
    /// A knob, chip or key hint, sitting just off what it's on.
    pub const CHIP: Self = Self::standing_off(4.0);
    /// A small card of its own: a notice, a toast, a menu.
    pub const CARD: Self = Self::standing_off(16.0);
    /// A large panel: the explorer, quick settings, the centre, a sheet.
    pub const PANEL: Self = Self::standing_off(24.0);
    /// A floating window, and the docked pane.
    pub const WINDOW: Self = Self::standing_off(28.0);

    const fn standing_off(lift: f32) -> Self {
        Self {
            lift,
            strength: 1.0,
        }
    }

    /// The same shadow for something drawn `by` times its size, as in a miniature.
    pub fn scaled(self, by: f32) -> Self {
        Self {
            lift: self.lift * by,
            ..self
        }
    }

    /// The same shadow at `alpha` of its strength, for something fading in or out.
    pub fn faded(self, alpha: f32) -> Self {
        Self {
            strength: self.strength * alpha.clamp(0.0, 1.0),
            ..self
        }
    }

    /// The contact shadow, then the ambient one.
    fn parts(&self) -> [ShadowPart; 2] {
        let (lift, strength) = (self.lift, self.strength);
        [
            ShadowPart {
                down: 0.1 * lift,
                spread: 0.0,
                soft: (0.25 * lift).max(0.5),
                alpha: (0.38 * strength).min(1.0),
            },
            ShadowPart {
                down: 0.4 * lift,
                spread: -0.05 * lift,
                soft: (1.4 * lift).max(0.5),
                alpha: (0.42 * strength).min(1.0),
            },
        ]
    }

    /// How far it reaches past its box, in layout units: to either side, above and below.
    pub fn reach(&self) -> (f32, f32, f32) {
        self.parts()
            .iter()
            .fold((0.0f32, 0.0f32, 0.0f32), |(side, above, below), part| {
                let out = part.spread + part.soft;
                (
                    side.max(out),
                    above.max(out - part.down),
                    below.max(out + part.down),
                )
            })
    }
}

/// How much of a shadow part shows at signed distance `d` from its outline, 1 well inside to 0
/// at `soft` outside: a smootherstep, which starts and ends flat, so neither end of the falloff
/// shows as a line.
fn falloff(d: f32, soft: f32) -> f32 {
    let t = ((d + soft) / (2.0 * soft)).clamp(0.0, 1.0);
    1.0 - t * t * t * (t * (6.0 * t - 15.0) + 10.0)
}

/// A drop shadow, and the glass card casting it if there is one, in layout units.
struct Layer {
    w: f32,
    h: f32,
    radius: f32,
    shadow: Shadow,
    /// The card's fill and the edge inside it.
    glass: Option<(u32, u32)>,
}

/// A layer's size, shape, shadow, scale and sub-pixel offset as exact bits, and its colours.
#[derive(PartialEq)]
struct LayerKey {
    bits: [u32; 8],
    colours: [u32; 2],
    glass: bool,
}

/// Painted layers are kept up to this many bytes: enough for the panels on screen at once, with
/// room for a large screen at 2×. A panel's is a few megabytes at 1.25×, and panels that grow
/// with their content need one for each height they've been.
const LAYER_CACHE_BYTES: usize = 24 << 20;
/// A painted layer not used for this long is let go, so a quiet desktop gives the memory back.
const LAYER_IDLE: std::time::Duration = std::time::Duration::from_secs(60);

/// A mask, and the pixmap size, radius and scale it was made for.
type Corners = Option<((u32, u32, u32, u32), Mask)>;

thread_local! {
    /// The mask `Painter::round_corners` last used.
    static CORNERS: std::cell::RefCell<Corners> = const { std::cell::RefCell::new(None) };
}

thread_local! {
    /// Painted layers, the least recently used first, each with when it was last used.
    static LAYERS: std::cell::RefCell<Vec<(LayerKey, Pixmap, std::time::Instant)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

thread_local! {
    /// Whether a timer is trimming the painted layers while no frames are drawn.
    static TRIMMING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Lets go of the painted layers that haven't been used for a while. Returns whether any went,
/// and how long until the next one would, if any are left.
pub fn trim_layers() -> (bool, Option<std::time::Duration>) {
    let now = std::time::Instant::now();
    LAYERS.with_borrow_mut(|cache| {
        let before = cache.len();
        cache.retain(|(_, _, used)| now.duration_since(*used) < LAYER_IDLE);
        let next = cache
            .iter()
            .map(|(_, _, used)| LAYER_IDLE.saturating_sub(now.duration_since(*used)))
            .min();
        (cache.len() < before, next)
    })
}

/// Keeps trimming the painted layers on a timer for as long as there are any, so a screen that
/// stops drawing still lets them go. Frames trim them too; this is for when none come.
fn keep_trimming() {
    use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
    if TRIMMING.get() {
        return;
    }
    crate::heap::with_loop(|handle| {
        let inserted = handle.insert_source(Timer::from_duration(LAYER_IDLE), |_, _, _| {
            let (went, next) = trim_layers();
            if went {
                crate::heap::trim();
            }
            match next {
                // A second's slack, so layers used close together go together.
                Some(next) => TimeoutAction::ToDuration(next + std::time::Duration::from_secs(1)),
                None => {
                    TRIMMING.set(false);
                    TimeoutAction::Drop
                }
            }
        });
        TRIMMING.set(inserted.is_ok());
    });
}

/// Copies `src` onto `dst` with its corner at (`x`, `y`), if everything it lands on is still
/// transparent: drawing over nothing gives the source itself, and a copy is many times faster than
/// blending. Returns false, having changed nothing, if it isn't.
fn copy_onto_empty(dst: &mut Pixmap, src: &Pixmap, x: i32, y: i32) -> bool {
    let (dst_w, dst_h) = (dst.width() as i32, dst.height() as i32);
    let (src_w, src_h) = (src.width() as i32, src.height() as i32);
    let (x0, y0) = (x.max(0), y.max(0));
    let (x1, y1) = ((x + src_w).min(dst_w), (y + src_h).min(dst_h));
    if x0 >= x1 || y0 >= y1 {
        return true;
    }
    let span = |row: i32, x0: i32, x1: i32, width: i32| {
        (row * width * 4 + x0 * 4) as usize..(row * width * 4 + x1 * 4) as usize
    };
    let data = dst.data_mut();
    if (y0..y1).any(|row| data[span(row, x0, x1, dst_w)].iter().any(|&byte| byte != 0)) {
        return false;
    }
    let from = src.data();
    for row in y0..y1 {
        data[span(row, x0, x1, dst_w)].copy_from_slice(&from[span(row - y, x0 - x, x1 - x, src_w)]);
    }
    true
}

/// Paints in layout units onto a pixmap with `f` device pixels to each. Colours are written as
/// in CSS: 0xRRGGBBAA.
pub struct Painter {
    pub pixmap: Pixmap,
    pub f: f32,
    /// Whether shadows and cards painted here are kept for next time. A surface whose shadows
    /// move every frame, as the tour's miniature's do, turns this off: its one-off shadows would
    /// only push out the panels' cards the cache is for.
    pub cache_layers: bool,
    /// The parts a panel comes in as, in device pixels, and its glass card: see `Pieces`.
    pieces: Vec<[f32; 4]>,
    glass: Option<Glass>,
}

impl Painter {
    pub fn new(width: u32, height: u32, f: f32) -> Option<Self> {
        Some(Self {
            pixmap: Pixmap::new(width, height)?,
            f,
            cache_layers: true,
            pieces: Vec::new(),
            glass: None,
        })
    }

    /// Marks the box `w` × `h` at (`x`, `y`) as one piece of what is painted: a tile, a row or a
    /// group of buttons that comes in on its own as the panel opens.
    pub fn piece(&mut self, x: f32, y: f32, w: f32, h: f32) {
        let f = self.f;
        self.pieces.push([x * f, y * f, w * f, h * f]);
    }

    /// Notes the panel's glass card, `w` × `h` at (`x`, `y`), so its bare card can be painted
    /// again on its own. The first one painted is the panel's.
    pub fn note_glass(&mut self, x: f32, y: f32, w: f32, h: f32) {
        self.glass.get_or_insert(Glass {
            x,
            y,
            w,
            h,
            f: self.f,
        });
    }

    fn transform(&self) -> Transform {
        Transform::from_scale(self.f, self.f)
    }

    pub fn fill(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, rgba: u32) {
        if let Some(path) = rounded(x, y, w, h, radius) {
            let transform = self.transform();
            self.pixmap
                .fill_path(&path, &paint_of(rgba), FillRule::Winding, transform, None);
        }
    }

    /// Wipes a box back to nothing, whatever was painted there.
    pub fn clear(&mut self, x: f32, y: f32, w: f32, h: f32) {
        if let Some(rect) = tiny_skia::Rect::from_xywh(x, y, w, h) {
            let paint = tiny_skia::Paint {
                blend_mode: tiny_skia::BlendMode::Clear,
                anti_alias: false,
                ..tiny_skia::Paint::default()
            };
            let transform = self.transform();
            self.pixmap.fill_rect(rect, &paint, transform, None);
        }
    }

    /// A border `width` thick inside the box, as CSS draws one.
    // Box, corner radius, then paint: the order every painting call here takes.
    #[allow(clippy::too_many_arguments)]
    pub fn border(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, width: f32, rgba: u32) {
        let half = width / 2.0;
        if let Some(path) = rounded(x + half, y + half, w - width, h - width, radius - half) {
            let transform = self.transform();
            let stroke = Stroke {
                width,
                ..Stroke::default()
            };
            self.pixmap
                .stroke_path(&path, &paint_of(rgba), &stroke, transform, None);
        }
    }

    /// CSS `box-shadow: inset 0 -2px 0`: a band along the bottom, clipped to the box's corners.
    pub fn inset_bottom(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, rgba: u32) {
        let (Some(shape), Some(band), Some(mut mask)) = (
            rounded(x, y, w, h, radius),
            tiny_skia::Rect::from_xywh(x, y + h - 2.0, w, 2.0),
            Mask::new(self.pixmap.width(), self.pixmap.height()),
        ) else {
            return;
        };
        let transform = self.transform();
        mask.fill_path(&shape, FillRule::Winding, true, transform);
        self.pixmap
            .fill_rect(band, &paint_of(rgba), transform, Some(&mask));
    }

    /// The shadow `shadow` of the box `w` × `h` at (`x`, `y`) with corners of `radius`.
    pub fn shadow(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, shadow: Shadow) {
        self.layer(
            Layer {
                w,
                h,
                radius,
                shadow,
                glass: None,
            },
            x,
            y,
        );
    }

    /// A glass card in `style` with its shadow: the shadow, a fill with a faint edge inside it,
    /// and a dark line just outside.
    pub fn card(&mut self, x: f32, y: f32, w: f32, h: f32, style: &CardStyle) {
        self.layer(
            Layer {
                w,
                h,
                radius: style.radius,
                shadow: style.shadow,
                glass: Some((style.fill, style.edge)),
            },
            x,
            y,
        );
    }

    /// A shadow or a card, with its box's corner at (`x`, `y`). Working out a card's shadow pixel
    /// by pixel is most of a frame's time on the CPU, so each is painted once into a pixmap of its
    /// own and copied in after that: byte for byte where the pixmap underneath is still empty, as
    /// it is when a panel starts with its card.
    fn layer(&mut self, layer: Layer, x: f32, y: f32) {
        let f = self.f;
        // Everything the layer covers, in layout units from the box's corner: the shadow, and a
        // card's line outside its edge.
        let (side, above, below) = layer.shadow.reach();
        let (mut left, mut top) = (-side, -above);
        let (mut right, mut bottom) = (layer.w + side, layer.h + below);
        if layer.glass.is_some() {
            left = left.min(-1.0);
            top = top.min(-1.0);
            right = right.max(layer.w + 1.0);
            bottom = bottom.max(layer.h + 1.0);
        }
        // Its corner in device pixels, split into the whole pixel it's copied to and the fraction
        // it's painted at, so a cached copy lands exactly where painting in place would.
        let (dx, dy) = ((x + left) * f, (y + top) * f);
        let (col, row) = (dx.floor(), dy.floor());
        let offset = (dx - col, dy - row);
        let key = LayerKey {
            bits: [
                layer.w,
                layer.h,
                layer.radius,
                layer.shadow.lift,
                layer.shadow.strength,
                f,
                offset.0,
                offset.1,
            ]
            .map(f32::to_bits),
            colours: [
                layer.glass.map_or(0, |(fill, _)| fill),
                layer.glass.map_or(0, |(_, edge)| edge),
            ],
            glass: layer.glass.is_some(),
        };
        let paint_fresh = || {
            let width = ((right - left) * f + offset.0).ceil() as u32 + 1;
            let height = ((bottom - top) * f + offset.1).ceil() as u32 + 1;
            let mut painter = Painter::new(width, height, f)?;
            painter.paint_layer(&layer, offset, (-left, -top));
            Some(painter.pixmap)
        };
        let place = |target: &mut Pixmap, pixmap: &Pixmap| {
            if !copy_onto_empty(target, pixmap, col as i32, row as i32) {
                target.draw_pixmap(
                    col as i32,
                    row as i32,
                    pixmap.as_ref(),
                    &PixmapPaint::default(),
                    Transform::identity(),
                    None,
                );
            }
        };
        if !self.cache_layers {
            let found = LAYERS.with_borrow(|cache| {
                cache
                    .iter()
                    .find(|(k, ..)| *k == key)
                    .map(|(_, pixmap, _)| pixmap.clone())
            });
            if let Some(pixmap) = found.or_else(paint_fresh) {
                place(&mut self.pixmap, &pixmap);
            }
            return;
        }
        LAYERS.with_borrow_mut(|cache| {
            let now = std::time::Instant::now();
            if let Some(at) = cache.iter().position(|(k, ..)| *k == key) {
                // The most recently used goes last, and the oldest first out.
                let (key, pixmap, _) = cache.remove(at);
                cache.push((key, pixmap, now));
            } else {
                let Some(pixmap) = paint_fresh() else {
                    return;
                };
                cache.push((key, pixmap, now));
                keep_trimming();
                while cache.len() > 1
                    && cache
                        .iter()
                        .map(|(_, pixmap, _)| pixmap.data().len())
                        .sum::<usize>()
                        > LAYER_CACHE_BYTES
                {
                    cache.remove(0);
                }
            }
            let (_, pixmap, _) = cache.last().expect("found or just added");
            place(&mut self.pixmap, pixmap);
        });
    }

    /// Paints a layer with its box's corner at (`x`, `y`) in layout units, shifted by a fraction
    /// of a device pixel. Each part of the shadow is the box moved down and grown or shrunk, with
    /// its corner radius grown or shrunk to match, and each pixel takes its share of it from its
    /// distance to that outline, in one pass. The card's fill and its two edge lines come from
    /// the distance to the box itself.
    fn paint_layer(&mut self, layer: &Layer, offset: (f32, f32), (x, y): (f32, f32)) {
        let f = self.f;
        let colour = |rgba: u32| {
            let [r, g, b, a] = rgba.to_be_bytes().map(|c| c as f32 / 255.0);
            [r * a, g * a, b * a, a]
        };
        // The shadow's parts in device pixels.
        let parts = layer.shadow.parts().map(|part| ShadowPart {
            down: part.down * f,
            spread: part.spread * f,
            soft: part.soft * f,
            alpha: part.alpha,
        });
        let (half_w, half_h, radius) = (layer.w * f / 2.0, layer.h * f / 2.0, layer.radius * f);
        let centre = (x * f + offset.0 + half_w, y * f + offset.1 + half_h);
        let glass = layer
            .glass
            .map(|(fill, edge)| (colour(fill), colour(edge), colour(0x000000ff)));
        // The box grown by `t` (shrunk when negative): its half width, half height and corner
        // radius.
        let grown = |t: f32| {
            let (w, h) = ((half_w + t).max(0.0), (half_h + t).max(0.0));
            (w, h, (radius + t).clamp(0.0, w.min(h)))
        };
        // Signed distance from a pixel's centre to the outline of the box grown by `t`, in device
        // pixels, with the box's centre `down` pixels lower.
        let distance = |px: f32, py: f32, down: f32, t: f32| {
            let (w, h, r) = grown(t);
            let qx = (px - centre.0).abs() - (w - r);
            let qy = (py - centre.1 - down).abs() - (h - r);
            let (ox, oy) = (qx.max(0.0), qy.max(0.0));
            (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
        };
        // How far either side of the centre a row `py` is inside the box grown by `t`.
        let reach = |py: f32, down: f32, t: f32| -> Option<f32> {
            let (w, h, r) = grown(t);
            let v = (py - centre.1 - down).abs();
            if w <= 0.0 || v > h {
                return None;
            }
            let straight = h - r;
            Some(if v <= straight {
                w
            } else {
                w - r + (r * r - (v - straight).powi(2)).max(0.0).sqrt()
            })
        };
        // How much of the pixel around distance `d` lies in [from, to].
        let overlap =
            |d: f32, from: f32, to: f32| ((d + 0.5).min(to) - (d - 0.5).max(from)).clamp(0.0, 1.0);
        let over = |dst: [f32; 4], src: [f32; 4], amount: f32| {
            let keep = 1.0 - src[3] * amount;
            [0, 1, 2, 3].map(|i| src[i] * amount + dst[i] * keep)
        };
        let pixel_at = |px: f32, py: f32| {
            // The parts laid one over the other: what each leaves of what's below, multiplied.
            let clear = parts.iter().fold(1.0, |clear, part| {
                let d = distance(px, py, part.down, part.spread);
                clear * (1.0 - part.alpha * falloff(d, part.soft))
            });
            // Black, premultiplied.
            let mut out = [0.0, 0.0, 0.0, 1.0 - clear];
            if let Some((fill, edge, line)) = glass {
                let d = distance(px, py, 0.0, 0.0);
                out = over(out, fill, overlap(d, f32::NEG_INFINITY, 0.0));
                out = over(out, edge, overlap(d, -f, 0.0));
                out = over(out, line, overlap(d, 0.0, f));
            }
            // Premultiplied, as tiny-skia keeps its pixels.
            let alpha = out[3].clamp(0.0, 1.0);
            out.map(|c| (c.clamp(0.0, alpha) * 255.0 + 0.5) as u8)
        };
        let (width, height) = (self.pixmap.width() as i32, self.pixmap.height() as i32);
        let data = self.pixmap.data_mut();
        // Well inside the card every pixel is the same: under the whole of every part, and under
        // the fill only. Well outside everything the pixmap stays empty. Only the bands between
        // are worked out pixel by pixel.
        let column = |at: f32| (at - 0.5).clamp(0.0, width as f32);
        for row in 0..height {
            let py = row as f32 + 0.5;
            let outer = parts
                .iter()
                .map(|part| reach(py, part.down, part.spread + part.soft + 0.5))
                .chain([glass.and_then(|_| reach(py, 0.0, f + 0.5))])
                .flatten()
                .reduce(f32::max);
            let Some(outer) = outer else {
                continue;
            };
            let inner = parts
                .iter()
                .map(|part| reach(py, part.down, part.spread - part.soft - 0.5))
                .chain(glass.map(|_| reach(py, 0.0, -(f + 0.5))))
                .try_fold(f32::INFINITY, |narrowest, r| r.map(|r| narrowest.min(r)));
            let (from, to) = (
                column(centre.0 - outer).floor() as i32,
                column(centre.0 + outer).ceil() as i32,
            );
            let (solid_from, solid_to) = match inner {
                Some(inner) => (
                    column(centre.0 - inner).ceil() as i32 + 1,
                    column(centre.0 + inner).floor() as i32 - 1,
                ),
                None => (to, to),
            };
            let line = &mut data[(row * width * 4) as usize..((row + 1) * width * 4) as usize];
            if solid_from < solid_to {
                let solid = pixel_at(solid_from as f32 + 0.5, py);
                for x in from..solid_from {
                    let at = (x * 4) as usize;
                    line[at..at + 4].copy_from_slice(&pixel_at(x as f32 + 0.5, py));
                }
                for pixel in line[(solid_from * 4) as usize..(solid_to * 4) as usize]
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                {
                    pixel.copy_from_slice(&solid);
                }
                for x in solid_to..to {
                    let at = (x * 4) as usize;
                    line[at..at + 4].copy_from_slice(&pixel_at(x as f32 + 0.5, py));
                }
            } else {
                for x in from..to {
                    let at = (x * 4) as usize;
                    line[at..at + 4].copy_from_slice(&pixel_at(x as f32 + 0.5, py));
                }
            }
        }
    }

    /// Text on a line centred at `centre`. Returns its width.
    pub fn text(&mut self, s: &str, x: f32, centre: f32, style: &Style) -> f32 {
        let baseline = text::baseline(style, centre);
        self.text_on(s, x, baseline, style)
    }

    /// A key as a keycap, its left edge at `x` and centred on `centre`: Mono 12 in capitals on a
    /// faint rounded fill with a 1 px edge. Every surface that names a key draws it this way.
    /// Returns its width.
    pub fn keycap(&mut self, key: &str, x: f32, centre: f32) -> f32 {
        let style = text::Style::new(text::Face::Mono, 12.0, crate::panel::PROSE);
        let label = key.to_uppercase();
        let (w, h) = (keycap_width(key), KEYCAP_H);
        crate::panel::quiet_button(self, x, centre - h / 2.0, w, h, 5.0, false);
        self.text(&label, x + 7.0, centre, &style);
        w
    }

    /// A corner folded down over a box's top right, as a page's corner is turned: the mark of a
    /// key the person changed. Follows a keycap's rounded corner.
    pub fn corner_fold(&mut self, right: f32, top: f32, size: f32, rgba: u32) {
        let mut path = PathBuilder::new();
        path.move_to(right - size, top + 0.5);
        path.line_to(right - 3.0, top + 0.5);
        path.quad_to(right - 0.5, top + 0.5, right - 0.5, top + 3.0);
        path.line_to(right - 0.5, top + size);
        path.close();
        if let Some(path) = path.finish() {
            let transform = self.transform();
            self.pixmap
                .fill_path(&path, &paint_of(rgba), FillRule::Winding, transform, None);
        }
    }

    /// Text with its baseline at `baseline`. Returns its width.
    pub fn text_on(&mut self, s: &str, x: f32, baseline: f32, style: &Style) -> f32 {
        text::draw(
            &mut self.pixmap,
            s,
            x * self.f,
            baseline * self.f,
            &style.scaled(self.f),
        ) / self.f
    }

    pub fn icon(&mut self, body: &str, x: f32, y: f32, size: f32, ink: Option<u32>) {
        icons::draw(
            &mut self.pixmap,
            body,
            x * self.f,
            y * self.f,
            size * self.f,
            ink,
        );
    }

    /// Clears everything outside a rounded rectangle as big as the whole pixmap, as CSS
    /// `overflow: hidden` does inside a `border-radius`.
    pub fn round_corners(&mut self, radius: f32) {
        let (w, h) = (self.pixmap.width(), self.pixmap.height());
        let key = (w, h, radius.to_bits(), self.f.to_bits());
        // A surface repainted every frame at one size uses the same mask each time.
        CORNERS.with_borrow_mut(|kept| {
            if kept.as_ref().is_none_or(|(k, _)| *k != key) {
                let (Some(shape), Some(mut mask)) = (
                    rounded(0.0, 0.0, w as f32 / self.f, h as f32 / self.f, radius),
                    Mask::new(w, h),
                ) else {
                    return;
                };
                mask.fill_path(&shape, FillRule::Winding, true, self.transform());
                *kept = Some((key, mask));
            }
            if let Some((_, mask)) = kept.as_ref() {
                self.pixmap.apply_mask(mask);
            }
        });
    }

    /// An image already rasterised at device pixels, with its corner at (`x`, `y`).
    pub fn image(&mut self, image: &Pixmap, x: f32, y: f32) {
        self.pixmap.draw_pixmap(
            (x * self.f).round() as i32,
            (y * self.f).round() as i32,
            image.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        );
    }
}

/// A keycap's height, in the units it's painted in.
pub const KEYCAP_H: f32 = 20.0;

/// How wide `Painter::keycap` draws `key`, padding included.
pub fn keycap_width(key: &str) -> f32 {
    let style = text::Style::new(text::Face::Mono, 12.0, 0);
    text::width(&key.to_uppercase(), &style) + 14.0
}

/// A painted surface ready to show: its buffer, its size in logical and buffer pixels, and the
/// pieces a panel comes in as.
pub struct Painted {
    pub buffer: MemoryRenderBuffer,
    pub logical: Size<i32, Logical>,
    pub device: (i32, i32),
    pub scale: f64,
    pub pieces: Pieces,
}

/// A panel's glass card as painted: its corner and size in layout units, and the painter's
/// layout units to device pixels then.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glass {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub f: f32,
}

/// The parts of a panel's picture that come in one by one as it opens: each a box in logical
/// pixels from the picture's corner, on whole device pixels. None means the picture comes in
/// whole. Also the glass card the parts sit on, and a number told to no other picture, which
/// tells a repaint from the picture it replaced.
#[derive(Debug, Clone, Default)]
pub struct Pieces {
    pub rects: Vec<Rectangle<f64, Logical>>,
    pub glass: Option<Glass>,
    pub serial: u64,
}

/// A picture's red and its blue, each as light added to what's behind, for the split of a piece
/// powering up or down. They are faint and only show for a moment, so they are made at a
/// fraction of its size each way: `scale` of their pixels to a logical one.
#[derive(Debug, Clone)]
pub struct Split {
    pub red: MemoryRenderBuffer,
    pub blue: MemoryRenderBuffer,
    pub scale: f64,
}

/// The split colours are made at one in `SPLIT_STEP` of a picture's pixels each way.
const SPLIT_STEP: usize = 2;

impl Split {
    /// The split colours of `painted`, read back from its buffer.
    pub fn of(painted: &Painted) -> Option<Self> {
        let (wide, tall) = (painted.device.0 as usize, painted.device.1 as usize);
        let mut split = None;
        // Read through the buffer's own drawing access, reporting nothing drawn, so the buffer
        // counts as unchanged and is not uploaded again.
        let _ = painted.buffer.clone().render().draw(|pixels| {
            if pixels.len() >= wide * tall * 4 {
                split = Some(Self::from_pixels(pixels, wide, tall, painted.scale));
            }
            Ok::<_, std::convert::Infallible>(Vec::new())
        });
        split
    }

    /// The split colours of `pixels`, `wide` by `tall` and four bytes each, red first, at `scale`
    /// of them to a logical pixel.
    fn from_pixels(pixels: &[u8], wide: usize, tall: usize, scale: f64) -> Self {
        let small = (wide.div_ceil(SPLIT_STEP), tall.div_ceil(SPLIT_STEP));
        let mut red = Vec::with_capacity(small.0 * small.1 * 4);
        let mut blue = Vec::with_capacity(small.0 * small.1 * 4);
        for y in (0..tall).step_by(SPLIT_STEP) {
            for x in (0..wide).step_by(SPLIT_STEP) {
                let pixel = &pixels[(y * wide + x) * 4..][..4];
                red.extend_from_slice(&[pixel[0], 0, 0, 0]);
                blue.extend_from_slice(&[0, 0, pixel[2], 0]);
            }
        }
        let made = |pixels: &[u8]| {
            MemoryRenderBuffer::from_slice(
                pixels,
                Fourcc::Abgr8888,
                (small.0 as i32, small.1 as i32),
                1,
                OutputTransform::Normal,
                None,
            )
        };
        Self {
            red: made(&red),
            blue: made(&blue),
            scale: scale / SPLIT_STEP as f64,
        }
    }
}

impl Pieces {
    fn of(painter: &mut Painter, scale: f64) -> Self {
        static SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let rects = painter
            .pieces
            .drain(..)
            .map(|[x, y, w, h]| {
                let (left, top) = (x.floor() as f64, y.floor() as f64);
                let (right, bottom) = ((x + w).ceil() as f64, (y + h).ceil() as f64);
                Rectangle::new(
                    (left / scale, top / scale).into(),
                    ((right - left) / scale, (bottom - top) / scale).into(),
                )
            })
            .collect::<Vec<_>>();
        Self {
            rects,
            glass: painter.glass,
            serial: SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        }
    }
}

impl Painted {
    /// Paints a surface `logical` pixels big at `scale`, laid out in logical pixels.
    pub fn new(
        logical: Size<i32, Logical>,
        scale: f64,
        draw: impl FnOnce(&mut Painter),
    ) -> Option<Self> {
        let device = (
            (logical.w as f64 * scale).round().max(1.0) as i32,
            (logical.h as f64 * scale).round().max(1.0) as i32,
        );
        let mut painter = Painter::new(device.0 as u32, device.1 as u32, scale as f32)?;
        draw(&mut painter);
        Some(Self::from_painter(painter, logical, scale))
    }

    /// What `painter` painted, `logical` pixels big at `scale`.
    pub fn from_painter(mut painter: Painter, logical: Size<i32, Logical>, scale: f64) -> Self {
        Self {
            buffer: buffer(&painter.pixmap),
            logical,
            device: (
                painter.pixmap.width() as i32,
                painter.pixmap.height() as i32,
            ),
            scale,
            pieces: Pieces::of(&mut painter, scale),
        }
    }

    /// The surface with its corner at `at`, on whole screen pixels so text stays sharp.
    pub fn element<R>(
        &self,
        renderer: &mut R,
        at: Point<f64, Logical>,
        alpha: f32,
    ) -> Option<MemoryRenderBufferRenderElement<R>>
    where
        R: Renderer + ImportMem,
        R::TextureId: Send + Clone + 'static,
    {
        self.element_sized(renderer, at, self.logical, alpha)
    }

    /// The surface stretched to `size` logical pixels, with its corner at `at`.
    pub fn element_sized<R>(
        &self,
        renderer: &mut R,
        at: Point<f64, Logical>,
        size: Size<i32, Logical>,
        alpha: f32,
    ) -> Option<MemoryRenderBufferRenderElement<R>>
    where
        R: Renderer + ImportMem,
        R::TextureId: Send + Clone + 'static,
    {
        let location = at.to_physical(self.scale).to_i32_round::<i32>().to_f64();
        MemoryRenderBufferRenderElement::from_buffer(
            renderer,
            location,
            &self.buffer,
            Some(alpha),
            Some(Rectangle::from_size(
                (self.device.0 as f64, self.device.1 as f64).into(),
            )),
            Some(size),
            Kind::Unspecified,
        )
        .ok()
    }
}

/// An SVG or PNG file drawn into a `px`-pixel square, keeping its proportions.
pub fn load_image(path: &Path, px: u32) -> Option<Pixmap> {
    // The path comes from an app or a desktop entry, so it may name anything at all.
    let data =
        slipstream_config::files::read_small(path, slipstream_config::files::IMAGE_LIMIT).ok()?;
    if path.extension().is_some_and(|ext| ext == "svg") {
        let mut out = Pixmap::new(px, px)?;
        let side = px as f32;
        // An `<image>` naming a file would be read whole, however big, and a FIFO would never
        // finish, so only images embedded in the SVG itself are drawn.
        let options = usvg::Options {
            image_href_resolver: usvg::ImageHrefResolver {
                resolve_data: usvg::ImageHrefResolver::default_data_resolver(),
                resolve_string: Box::new(|_, _| None),
            },
            ..usvg::Options::default()
        };
        let tree = usvg::Tree::from_data(&data, &options).ok()?;
        let size = tree.size();
        let k = side / size.width().max(size.height());
        let transform = Transform::from_row(
            k,
            0.0,
            0.0,
            k,
            (side - size.width() * k) / 2.0,
            (side - size.height() * k) / 2.0,
        );
        resvg::render(&tree, transform, &mut out.as_mut());
        Some(out)
    } else {
        fit(&decode_png(&data)?, px)
    }
}

/// A picture drawn into a `px`-pixel square, keeping its proportions.
pub fn fit(source: &Pixmap, px: u32) -> Option<Pixmap> {
    let mut out = Pixmap::new(px, px)?;
    let side = px as f32;
    let (w, h) = (source.width() as f32, source.height() as f32);
    let k = side / w.max(h);
    let paint = PixmapPaint {
        quality: FilterQuality::Bicubic,
        ..PixmapPaint::default()
    };
    let transform = Transform::from_row(k, 0.0, 0.0, k, (side - w * k) / 2.0, (side - h * k) / 2.0);
    out.draw_pixmap(0, 0, source.as_ref(), &paint, transform, None);
    Some(out)
}

/// Any PNG as premultiplied RGBA.
pub(crate) fn decode_png(data: &[u8]) -> Option<Pixmap> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(data));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    // A small file can claim an enormous picture; nothing shown needs more than 32 megapixels.
    let (width, height) = reader.info().size();
    if u64::from(width) * u64::from(height) > 1 << 25 {
        return None;
    }
    let mut pixels = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut pixels).ok()?;
    let channels = info.color_type.samples();
    let mut pixmap = Pixmap::new(info.width, info.height)?;
    for (dst, src) in pixmap
        .data_mut()
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(pixels.chunks_exact(channels))
    {
        let (r, g, b, a) = match *src {
            [r, g, b, a] => (r, g, b, a),
            [r, g, b] => (r, g, b, 255),
            [grey, a] => (grey, grey, grey, a),
            [grey] => (grey, grey, grey, 255),
            _ => return None,
        };
        let premultiply = |channel: u8| ((channel as u16 * a as u16 + 127) / 255) as u8;
        dst.copy_from_slice(&[premultiply(r), premultiply(g), premultiply(b), a]);
    }
    Some(pixmap)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_png_loads_scaled_into_its_square() {
        let dir = slipstream_config::scratch::Scratch::new("paint");
        let path = dir.join("red.png");
        let file = std::fs::File::create(&path).unwrap();
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), 4, 2);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&[255, 0, 0].repeat(8))
            .unwrap();
        let image = load_image(&path, 16).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!((image.width(), image.height()), (16, 16));
        let centre = image.pixel(8, 8).unwrap();
        assert_eq!((centre.red(), centre.alpha()), (255, 255));
        assert_eq!(
            image.pixel(8, 0).unwrap().alpha(),
            0,
            "letterboxed, not stretched"
        );
    }
}

#[cfg(test)]
mod layer_tests {
    use super::*;

    const FILL: u32 = 0x10131af8;
    const EDGE: u32 = 0xffffff1c;
    const STYLE: CardStyle = CardStyle {
        radius: 18.0,
        shadow: Shadow::PANEL,
        fill: FILL,
        edge: EDGE,
    };

    /// `shadow` worked out the slow way, every pixel of the pixmap from its own distance to each
    /// part's box, and laid over what's there.
    fn shadow_in_place(
        p: &mut Painter,
        (x, y, w, h): (f32, f32, f32, f32),
        r: f32,
        shadow: Shadow,
    ) {
        let f = p.f;
        let width = p.pixmap.width() as usize;
        for (i, pixel) in p
            .pixmap
            .data_mut()
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .enumerate()
        {
            let (px, py) = ((i % width) as f32 + 0.5, (i / width) as f32 + 0.5);
            let mut clear = 1.0;
            for part in shadow.parts() {
                let s = part.spread;
                let (hw, hh) = ((w / 2.0 + s) * f, (h / 2.0 + s) * f);
                let (cx, cy) = ((x + w / 2.0) * f, (y + h / 2.0 + part.down) * f);
                let br = ((r + s) * f).clamp(0.0, hw.min(hh));
                // The usual signed distance to a rounded box.
                let qx = (px - cx).abs() - (hw - br);
                let qy = (py - cy).abs() - (hh - br);
                let d = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - br;
                clear *= 1.0 - part.alpha * falloff(d, part.soft * f);
            }
            let alpha = 1.0 - clear;
            for channel in pixel.iter_mut() {
                *channel = (*channel as f32 * clear).round() as u8;
            }
            pixel[3] = (pixel[3] as f32 + alpha * 255.0).round().min(255.0) as u8;
        }
    }

    /// The card painted the slow way, straight onto the pixmap: its shadow, a fill and two
    /// strokes.
    fn in_place(p: &mut Painter, x: f32, y: f32, w: f32, h: f32) {
        shadow_in_place(p, (x, y, w, h), 18.0, STYLE.shadow);
        p.fill(x, y, w, h, 18.0, FILL);
        p.border(x, y, w, h, 18.0, 1.0, EDGE);
        p.border(x - 1.0, y - 1.0, w + 2.0, h + 2.0, 19.0, 1.0, 0x000000ff);
    }

    /// The largest difference in any channel between two paintings, leaving out the pixels
    /// within a line's width and a pixel of the card's outline, where tiny-skia's stroked lines and exact
    /// coverage round differently.
    fn difference_off_the_outline(
        a: &Painter,
        b: &Painter,
        (x, y, w, h): (f32, f32, f32, f32),
    ) -> u8 {
        let mut outline = Painter::new(a.pixmap.width(), a.pixmap.height(), a.f).unwrap();
        // Each line is a layout unit wide, anti-aliased half a device pixel either side.
        let band = 1.0 + 1.0 / a.f;
        outline.border(
            x - band,
            y - band,
            w + 2.0 * band,
            h + 2.0 * band,
            18.0 + band,
            2.0 * band,
            0xffffffff,
        );
        a.pixmap
            .data()
            .chunks(4)
            .zip(b.pixmap.data().chunks(4))
            .zip(outline.pixmap.data().chunks(4))
            .filter(|(_, mask)| mask[3] == 0)
            .map(|((a, b), _)| {
                a.iter()
                    .zip(b)
                    .map(|(a, b)| a.abs_diff(*b))
                    .max()
                    .unwrap_or(0)
            })
            .max()
            .unwrap_or(0)
    }

    #[test]
    fn a_cached_card_matches_one_painted_in_place() {
        // A fractional scale and corners off the pixel grid, as panels at 1.25× have.
        for (f, x, y) in [
            (1.0, 64.0, 64.0),
            (1.25 * 0.8, 64.3, 70.6),
            (1.5, 20.0, 30.2),
        ] {
            let mut slow = Painter::new(900, 700, f).unwrap();
            in_place(&mut slow, x, y, 400.0, 250.0);
            // Painted fresh, then copied from the cache.
            for _ in 0..2 {
                let mut fast = Painter::new(900, 700, f).unwrap();
                fast.card(x, y, 400.0, 250.0, &STYLE);
                let worst = difference_off_the_outline(&slow, &fast, (x, y, 400.0, 250.0));
                assert!(worst <= 4, "at {f}×, ({x}, {y}): {worst}");
            }
        }
    }

    #[test]
    fn a_card_over_something_drawn_blends_instead_of_copying() {
        let mut slow = Painter::new(600, 500, 1.0).unwrap();
        slow.fill(0.0, 0.0, 600.0, 40.0, 0.0, 0x3cf0c0ff);
        in_place(&mut slow, 60.0, 30.0, 300.0, 200.0);
        let mut fast = Painter::new(600, 500, 1.0).unwrap();
        fast.fill(0.0, 0.0, 600.0, 40.0, 0.0, 0x3cf0c0ff);
        fast.card(60.0, 30.0, 300.0, 200.0, &STYLE);
        assert!(difference_off_the_outline(&slow, &fast, (60.0, 30.0, 300.0, 200.0)) <= 4);
        // The green band still shows beside the card.
        assert_eq!(&fast.pixmap.data()[..4], &[0x3c, 0xf0, 0xc0, 0xff]);
    }

    #[test]
    fn a_plain_shadow_matches_one_painted_in_place() {
        for shadow in [Shadow::CHIP, Shadow::CARD, Shadow::WINDOW.faded(0.5)] {
            let mut slow = Painter::new(300, 200, 1.25).unwrap();
            shadow_in_place(&mut slow, (40.3, 30.0, 120.0, 60.0), 10.0, shadow);
            let mut fast = Painter::new(300, 200, 1.25).unwrap();
            fast.shadow(40.3, 30.0, 120.0, 60.0, 10.0, shadow);
            let worst = slow
                .pixmap
                .data()
                .iter()
                .zip(fast.pixmap.data())
                .map(|(a, b)| a.abs_diff(*b))
                .max()
                .unwrap_or(0);
            assert!(worst <= 1, "{shadow:?}: {worst}");
        }
    }

    #[test]
    fn a_layer_hanging_off_the_pixmap_is_clipped() {
        let mut p = Painter::new(100, 80, 1.0).unwrap();
        p.card(-50.0, 40.0, 300.0, 200.0, &STYLE);
        p.shadow(80.0, -30.0, 60.0, 60.0, 10.0, Shadow::CARD);
    }

    /// How dark the shadow is at each pixel along a row or column, 0 to 255.
    fn shadow_alphas(p: &Painter, pixels: impl Iterator<Item = (u32, u32)>) -> Vec<u8> {
        pixels
            .map(|(x, y)| p.pixmap.pixel(x, y).unwrap().alpha())
            .collect()
    }

    #[test]
    fn every_shadow_fades_smoothly_without_bands() {
        for shadow in [Shadow::CARD, Shadow::PANEL, Shadow::WINDOW] {
            let mut p = Painter::new(500, 500, 1.25).unwrap();
            p.shadow(100.0, 100.0, 200.0, 200.0, 12.0, shadow);
            // Out from the middle of the right side, and down from the middle of the foot.
            let right = shadow_alphas(&p, (376..500).map(|x| (x, 250)));
            let below = shadow_alphas(&p, (376..500).map(|y| (250, y)));
            for fade in [right, below] {
                assert!(
                    fade.windows(2).all(|w| w[1] <= w[0]),
                    "{shadow:?}: {fade:?}"
                );
                // No step stands out from the slope either side of it: a band is a step between
                // two flats.
                let drops: Vec<i32> = fade.windows(2).map(|w| (w[0] - w[1]) as i32).collect();
                let jolt = drops
                    .windows(3)
                    .map(|d| d[1] - d[0].max(d[2]))
                    .max()
                    .unwrap();
                assert!(jolt <= 2, "{shadow:?}: {fade:?}");
                assert_eq!(*fade.last().unwrap(), 0);
            }
        }
    }

    #[test]
    fn a_shadow_stays_light_at_its_darkest_and_falls_short() {
        for shadow in [Shadow::CHIP, Shadow::CARD, Shadow::PANEL, Shadow::WINDOW] {
            let (side, above, below) = shadow.reach();
            // It falls further below than to the side, and further to the side than above.
            assert!(below > side && side > above && above > 0.0, "{shadow:?}");
            let mut p = Painter::new(600, 600, 1.0).unwrap();
            p.shadow(100.0, 100.0, 300.0, 300.0, 12.0, shadow);
            // Just outside the card it is at most half black, even under its foot.
            let under = p.pixmap.pixel(250, 401).unwrap().alpha();
            assert!(under <= 128, "{shadow:?}: {under}");
            // And nothing is painted past its reach.
            let past = 400 + below.ceil() as u32 + 1;
            assert_eq!(p.pixmap.pixel(250, past).unwrap().alpha(), 0, "{shadow:?}");
            let past = 400 + side.ceil() as u32 + 1;
            assert_eq!(p.pixmap.pixel(past, 250).unwrap().alpha(), 0, "{shadow:?}");
        }
    }

    #[test]
    fn a_device_that_never_ends_is_no_image() {
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = sender.send(load_image(std::path::Path::new("/dev/zero"), 16).is_some());
        });
        let image = receiver
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("the read should return at once");
        assert!(!image);
    }
}
