//! The current workspace's marker, drawn over the bar's picture rather than into it: a pill in
//! the focus ring's colour, with the numbers under it lit. The lit numbers are painted once with
//! the bar, into a strip as tall as the pill and as long as the workspaces; a shader draws the
//! pill and shows that strip through it wherever the marker is. A slide moves the shader's
//! numbers alone, so the bar's picture is neither repainted nor uploaded while it does.
//!
//! On the tube the marker is on the tube's face too: its scanlines close up where it is bright,
//! and as it slides it leaves an afterglow, the places it has just been fading out, green last, as
//! the tube's phosphor does.

use resvg::tiny_skia::{Pixmap, PixmapPaint, Transform};
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            ImportMem,
            gles::{GlesRenderer, GlesTexture},
        },
    },
    utils::{Logical, Physical, Point, Rectangle},
};

use crate::effects::shader::{self, Shaded, Values};

/// Where the pill is drawn down the bar, and how tall, in the bar's units.
pub const TOP: f32 = 7.0;
pub const TALL: f32 = 26.0;
/// How round its corners are, and how deep the band along its foot, in the bar's units.
const RADIUS: f32 = 6.0;
const BAND: f32 = 2.0;
/// The pill's fill over the ring's colour: stronger on the screen with the keyboard, which alone
/// has the band.
const FILL_HERE: u32 = 0x26;
const FILL_ELSEWHERE: u32 = 0x14;

/// How far apart in time the places the marker leaves its afterglow at are, seconds: four of them.
pub const TRAIL_STEP: f64 = 0.06;

/// The pill over the lit numbers: everything in screen pixels from the strip's corner.
const SHADER: &str = r#"#version 100

//_DEFINES_

#if defined(EXTERNAL)
#extension GL_OES_EGL_image_external : require
#endif

precision highp float;
#if defined(EXTERNAL)
uniform samplerExternalOES tex;
#else
uniform sampler2D tex;
#endif

uniform float alpha;
varying vec2 v_coords;

#if defined(DEBUG_FLAGS)
uniform float tint;
#endif

// The strip's size.
uniform vec2 size;
// The pill's left, right, top and bottom edges.
uniform vec4 pill;
// Its corners' radius, the band's depth, the fill's alpha and the band's.
uniform vec4 look;
uniform vec3 ring;
// On the tube: where its left and right ends were, newest first, a step apart, and whether it is
// on the tube and the strip's top row in the bar's picture, which the scanlines count from.
uniform vec4 trail_a;
uniform vec4 trail_b;
uniform vec2 tube;

// The pill with its left and right ends at `ends`, over the numbers it lights, at `p`.
vec4 pill_at(vec2 p, vec2 ends) {
    vec4 at = vec4(ends, pill.zw);
    vec2 middle = 0.5 * vec2(at.x + at.y, at.z + at.w);
    vec2 half_size = 0.5 * vec2(at.y - at.x, at.w - at.z);
    float radius = min(look.x, min(half_size.x, half_size.y));
    vec2 q = abs(p - middle) - half_size + radius;
    float outside = length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - radius;
    float inside = clamp(0.5 - outside, 0.0, 1.0);
    float band = clamp(p.y - (at.w - look.y) + 0.5, 0.0, 1.0) * look.w;
    float cover = inside * (band + (1.0 - band) * look.z);
    vec4 fill = vec4(ring * cover, cover);

    // The numbers are lit only between the pill's ends.
    float lit = clamp(p.x - at.x + 0.5, 0.0, 1.0) * clamp(at.y - p.x + 0.5, 0.0, 1.0);
    vec4 numbers = texture2D(tex, v_coords);
#if defined(NO_ALPHA)
    numbers = vec4(numbers.rgb, 1.0);
#endif
    numbers *= lit;
    return numbers + fill * (1.0 - numbers.a);
}

// What the place `ends` the marker was at `steps` ago still shows, at `p`.
vec4 glowing(vec2 p, vec2 ends, float steps, vec4 color) {
    vec3 kept = exp(-steps * TRAIL_STEP / vec3(AFTERGLOW_R, AFTERGLOW_G, AFTERGLOW_B));
    vec4 was = pill_at(p, ends);
    return vec4(max(color.rgb, was.rgb * kept), max(color.a, was.a * kept.g));
}

void main() {
    vec2 p = v_coords * size;
    vec4 color = pill_at(p, pill.xy);
    if (tube.x > 0.0) {
        color = glowing(p, trail_a.xy, 1.0, color);
        color = glowing(p, trail_a.zw, 2.0, color);
        color = glowing(p, trail_b.xy, 3.0, color);
        color = glowing(p, trail_b.zw, 4.0, color);
        float l = dot(color.rgb, vec3(0.2126, 0.7152, 0.0722));
        if (mod(floor(p.y + tube.y), 2.0) > 0.5)
            color.rgb *= 0.5 + 0.5 * min(1.0, l * 1.8);
    }
    color *= alpha;
#if defined(DEBUG_FLAGS)
    if (tint == 1.0)
        color = vec4(0.0, 0.2, 0.0, 0.2) + color * 0.8;
#endif
    gl_FragColor = color;
}
"#;

/// Marks the marker's program in a renderer's keeping.
struct Program;

/// The shader with the numbers it shares with the tube's afterglow.
fn source() -> String {
    let [r, g, b] = super::tube::AFTERGLOW;
    shader::with_constants(
        SHADER,
        &[
            ("TRAIL_STEP", &TRAIL_STEP),
            ("AFTERGLOW_R", &r),
            ("AFTERGLOW_G", &g),
            ("AFTERGLOW_B", &b),
        ],
    )
}

/// The shader's numbers.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Uniforms {
    size: [f32; 2],
    pill: [f32; 4],
    look: [f32; 4],
    ring: [f32; 3],
    trail_a: [f32; 4],
    trail_b: [f32; 4],
    tube: [f32; 2],
}

impl shader::Uniforms for Uniforms {
    fn values(&self) -> Values {
        Values::default()
            .with("size", self.size)
            .with("pill", self.pill)
            .with("look", self.look)
            .with("ring", self.ring)
            .with("trail_a", self.trail_a)
            .with("trail_b", self.trail_b)
            .with("tube", self.tube)
    }
}

/// Where the marker was, its left and right ends in the bar's units, one `TRAIL_STEP` ago and
/// each step before that, newest first, for its afterglow on the tube.
pub type Trail = [(f32, f32); 4];

/// The lit numbers as painted with the bar, for a texture still to be made from them.
pub struct Numbers {
    /// The whole bar's size, with only the lit numbers on it.
    pub pixmap: Pixmap,
    /// The workspaces' left and right ends, in the bar's units.
    pub span: (f32, f32),
    /// Screen pixels to one of the bar's units.
    pub f: f32,
    pub ring: u32,
    pub keyboard_here: bool,
}

/// The strip of lit numbers on the screen, and what the pill over it looks like.
struct Strip {
    texture: GlesTexture,
    place: Place,
}

/// Where the strip is and how the pill on it looks.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Place {
    /// Where the strip is, in logical pixels, and its size in screen pixels.
    area: Rectangle<i32, Logical>,
    size: [f32; 2],
    /// Its corner in the bar picture's pixels.
    corner: (f32, f32),
    /// Screen pixels to one of the bar's units.
    f: f32,
    ring: [f32; 3],
    keyboard_here: bool,
}

/// One bar's marker.
#[derive(Default)]
pub struct Marker {
    strip: Option<Strip>,
    kept: shader::Kept,
}

impl Marker {
    /// Takes the lit numbers of a bar just painted at `bar` (its corner on the screen, logical
    /// pixels) at `scale`, as a strip just big enough for the pill. New numbers are a change to
    /// draw even where the pill's own numbers stay the same.
    pub fn repainted(
        &mut self,
        renderer: &mut GlesRenderer,
        numbers: Numbers,
        bar: Point<i32, Logical>,
        scale: f64,
    ) {
        self.strip = strip(renderer, numbers, bar, scale);
        self.kept.changed();
    }

    /// The marker with its edges at `edges` in the bar's units, at `alpha`, on the tube's face
    /// with its afterglow along `trail` if it has one, and `moved` with the tube's picture by a
    /// glitch. `None` without a strip, if the shader didn't compile, or if the glitch has moved
    /// it off the bar altogether.
    pub fn element(
        &mut self,
        renderer: &mut GlesRenderer,
        edges: (f32, f32),
        trail: Option<Trail>,
        alpha: f32,
        shaken: Point<i32, Logical>,
        moved: Option<Moved>,
    ) -> Option<Shaded> {
        let strip = self.strip.as_ref()?;
        let program = shader::program::<Program, _>(
            renderer,
            |renderer| {
                renderer.compile_custom_texture_shader(source(), &shader::names::<Uniforms>())
            },
            "the workspace marker's",
        )?;
        let place = &strip.place;
        let mut area = Rectangle::new(place.area.loc + shaken, place.area.size);
        let mut part = Rectangle::from_size((place.size[0] as f64, place.size[1] as f64).into());
        let mut uniforms = uniforms(place, edges, trail);
        if let Some(Moved { by, within }) = moved {
            // Texels to a logical pixel, across and down.
            let texels = (
                f64::from(place.size[0]) / f64::from(place.area.size.w),
                f64::from(place.size[1]) / f64::from(place.area.size.h),
            );
            area.loc += by;
            // The scanlines stay on the glass while the marker moves over it.
            uniforms.tube[1] += (f64::from(by.y) * texels.1).round() as f32;
            // It is cut off at the bar's edges, as the picture under it is.
            let shown = area.intersection(within)?;
            part = Rectangle::new(
                (
                    f64::from(shown.loc.x - area.loc.x) * texels.0,
                    f64::from(shown.loc.y - area.loc.y) * texels.1,
                )
                    .into(),
                (
                    f64::from(shown.size.w) * texels.0,
                    f64::from(shown.size.h) * texels.1,
                )
                    .into(),
            );
            area = shown;
        }
        Some(self.kept.texture_part(
            (program, strip.texture.clone(), part),
            area,
            alpha,
            &uniforms,
        ))
    }
}

/// How a glitch on the tube moves the marker with the picture under it, in logical pixels, and the
/// bar it is cut off at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Moved {
    pub by: Point<i32, Logical>,
    pub within: Rectangle<i32, Logical>,
}

/// The pill with its edges at `edges` in the bar's units, over the strip at `place`, with its
/// afterglow along `trail` on the tube.
fn uniforms(place: &Place, (left, right): (f32, f32), trail: Option<Trail>) -> Uniforms {
    let ((x, y), f) = (place.corner, place.f);
    let ends = |(left, right): (f32, f32)| [left * f - x, right * f - x];
    let steps = trail.map_or([[0.0; 2]; 4], |trail| trail.map(ends));
    let (fill, band) = if place.keyboard_here {
        (FILL_HERE, 1.0)
    } else {
        (FILL_ELSEWHERE, 0.0)
    };
    Uniforms {
        size: place.size,
        pill: [
            left * f - x,
            right * f - x,
            TOP * f - y,
            (TOP + TALL) * f - y,
        ],
        look: [RADIUS * f, BAND * f, fill as f32 / 255.0, band],
        ring: place.ring,
        trail_a: [steps[0][0], steps[0][1], steps[1][0], steps[1][1]],
        trail_b: [steps[2][0], steps[2][1], steps[3][0], steps[3][1]],
        tube: [f32::from(u8::from(trail.is_some())), y],
    }
}

/// The strip of `numbers` for a bar at `bar` at `scale`, uploaded: the logical pixels round the
/// workspaces and the pill's rows, one texel for each screen pixel they cover.
fn strip(
    renderer: &mut GlesRenderer,
    numbers: Numbers,
    bar: Point<i32, Logical>,
    scale: f64,
) -> Option<Strip> {
    let Numbers {
        pixmap,
        span: (left, right),
        f,
        ring,
        keyboard_here,
    } = numbers;
    let picture = bar.to_f64().to_physical(scale).to_i32_round::<i32>();
    // Logical pixels round the pill's reach, a unit spare at each end.
    let to_logical = |units: f32, physical: i32| (physical as f64 + (units * f) as f64) / scale;
    let x0 = to_logical(left - 1.0, picture.x).floor() as i32;
    let x1 = to_logical(right + 1.0, picture.x).ceil() as i32;
    let y0 = to_logical(TOP - 1.0, picture.y).floor() as i32;
    let y1 = to_logical(TOP + TALL + 1.0, picture.y).ceil() as i32;
    let area = Rectangle::<i32, Logical>::new((x0, y0).into(), (x1 - x0, y1 - y0).into());
    let screen: Rectangle<i32, Physical> = area.to_physical_precise_round(scale);
    let mut crop = Pixmap::new(screen.size.w as u32, screen.size.h as u32)?;
    let (dx, dy) = (screen.loc.x - picture.x, screen.loc.y - picture.y);
    crop.draw_pixmap(
        -dx,
        -dy,
        pixmap.as_ref(),
        &PixmapPaint::default(),
        Transform::identity(),
        None,
    );
    let texture = renderer
        .import_memory(
            crop.data(),
            Fourcc::Abgr8888,
            (screen.size.w, screen.size.h).into(),
            false,
        )
        .map_err(|err| tracing::warn!("couldn't upload the marker's numbers: {err}"))
        .ok()?;
    let rgb = |c: u32| {
        [
            (c >> 24) as f32 / 255.0,
            ((c >> 16) & 0xff) as f32 / 255.0,
            ((c >> 8) & 0xff) as f32 / 255.0,
        ]
    };
    Some(Strip {
        texture,
        place: Place {
            area,
            size: [screen.size.w as f32, screen.size.h as f32],
            corner: (dx as f32, dy as f32),
            f,
            ring: rgb(ring),
            keyboard_here,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(keyboard_here: bool) -> Place {
        Place {
            area: Rectangle::new((40, 5).into(), (160, 22).into()),
            size: [200.0, 28.0],
            corner: (50.0, 6.0),
            f: 1.0,
            ring: [0.0, 0.8, 1.0],
            keyboard_here,
        }
    }

    #[test]
    fn only_the_screen_with_the_keyboard_has_the_band_and_the_stronger_fill() {
        let here = uniforms(&place(true), (60.0, 90.0), None);
        let elsewhere = uniforms(&place(false), (60.0, 90.0), None);
        assert_eq!(here.look[3], 1.0);
        assert_eq!(elsewhere.look[3], 0.0);
        assert!(here.look[2] > elsewhere.look[2]);
    }

    #[test]
    fn the_pill_is_placed_from_the_strips_corner_and_a_slide_moves_only_its_ends() {
        let u = uniforms(&place(true), (60.0, 90.0), None);
        assert_eq!(u.pill, [10.0, 40.0, 1.0, 27.0]);
        let moved = uniforms(&place(true), (70.0, 110.0), None);
        assert_eq!(
            (moved.size, moved.look, moved.ring),
            (u.size, u.look, u.ring)
        );
        assert_ne!(moved.pill, u.pill);
    }

    #[test]
    fn on_the_tube_the_places_it_has_just_been_are_handed_on_newest_first() {
        let trail = [(50.0, 80.0), (40.0, 70.0), (30.0, 60.0), (20.0, 50.0)];
        let u = uniforms(&place(true), (60.0, 90.0), Some(trail));
        assert_eq!(
            u.tube,
            [1.0, 6.0],
            "on the tube, rows counted from the picture's"
        );
        assert_eq!(u.trail_a, [0.0, 30.0, -10.0, 20.0]);
        assert_eq!(u.trail_b, [-20.0, 10.0, -30.0, 0.0]);
        assert_eq!(uniforms(&place(true), (60.0, 90.0), None).tube[0], 0.0);
    }
}
