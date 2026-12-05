//! The lit edge's bar: a pane of frosted glass with air moving through it. The bar's own picture
//! is drawn through one shader that bends it where the air does and lights what the air carries,
//! so the effect is the bar itself rather than a layer laid over it.
//!
//! The wind comes down the tunnel towards you from the bar's middle, and through the glass it shows
//! the way a wind tunnel's schlieren photographs do: as soft light and shade where it gathers and
//! thins, with faint rims in the primary colour. It carries smooth, soft billows of smoke, which
//! come from far off at the middle, small and faint, and grow and speed up as they stream out to
//! either end towards you, gathering, swelling, thinning and clearing over tens of seconds at any
//! height in the glass. The workspace marker stands in the stream and sheds a curl of smoke every
//! few seconds, alternately above and below it; each comes towards you, swelling, drifts outwards,
//! rises, turns and breathes, and fades on its own clock. A laser projector at the bar's very
//! middle, behind the clock, throws sharp, vivid beams in the primary colour out both ways, as at
//! a show, in a pattern symmetrical left to right and top to bottom: two pairs each way that open
//! and close against each other like scissors, never turning faster than ten degrees a minute. The
//! pairs swell and fade in turn, so most of the time one pair shows clearly each way while the
//! other rests faint. Each beam is widest at the projector and thins with distance, and where a lit
//! beam meets the glass's top edge or its foot it catches the glass in a glint. The air bends the
//! bar's picture behind it, more in the lower glass than over the text, with a hint of colour split
//! clear of the text, and round the text and icons its light is held back so they stay easy to
//! read: a beam nearing text fades gradually. The pane's edges, its foot, its top and both ends,
//! are polished, each a bright face with an inner reflection across the glass's thickness, always
//! faintly there and lit up where smoke sits against it, as a pane carries light out to its edges.
//! The glass is kept dark, and in the power saver mode the projector is off.
//!
//! It is drawn in two passes. The smoke, which takes the noise, is worked out into a small field
//! once a frame, a cell for every eight pixels, in rows of the same texture under the bar's
//! picture, beside an ink map of how near each spot is to text, worked out only when the picture
//! is painted; the bar's own shader then reads the smoke and the air's gradient from that field, and
//! adds the lasers, their glints and the edge, each of which gives up early where it has nothing to
//! draw. Nothing moves faster than a few pixels a second, so it is drawn about
//! fifteen times a second.
//! When the view slides to another workspace the air goes with it, at the display's own rate: it
//! runs faster the faster the view slides, up to five times as fast, and the smoke drifts sideways
//! the way the windows go, slower than they do, as something deeper behind the glass would; it
//! settles the moment the view lands. It holds still while the desktop
//! is fading, with reduced motion, and while the power mode is set to save power, so then it
//! never wakes the screen. Every screen has its own air.

use std::sync::atomic::{AtomicU64, Ordering};

use resvg::tiny_skia::Pixmap;
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            Bind, Color32F, Frame, ImportMem, Offscreen, Renderer,
            gles::{GlesError, GlesPixelProgram, GlesRenderer, GlesTexProgram, GlesTexture},
        },
    },
    utils::{Logical, Physical, Rectangle, Size, Transform},
};

use crate::effects::shader::{self, Shaded, Values};

/// How often the air is drawn, a second, while the view stands still.
pub const STEPS: f64 = 15.0;
/// Seconds between one curl leaving the marker and the next.
const SHED: f64 = 12.0;
/// How many curls are drawn: the newest, and those before it still alive.
const CURLS: usize = 7;
/// The air's own clock starts again from zero after this many seconds: a whole number of curls,
/// so they carry on across it, and short enough that the shader's numbers stay exact.
const WRAP: f64 = 1200.0 * SHED;
/// How the air follows a workspace slide: it runs faster by `RUSH_GAIN` for every workspace a
/// second the view slides at, up to `RUSH_PEAK` times as fast, and the smoke drifts sideways by
/// `DRIFT` of its flow for every workspace the view slides. Slower than `STILL` workspaces a
/// second, the view isn't sliding.
const RUSH_GAIN: f64 = 1.0;
const RUSH_PEAK: f64 = 5.0;
const DRIFT: f64 = 2.5;
const STILL: f64 = 0.01;
/// How long the projector takes to power up as the desktop comes back, and to go down as it
/// fades, seconds.
const POWER_UP: f64 = 0.5;
const POWER_DOWN: f64 = 0.3;
/// The longest step the air takes between two frames, so a stall doesn't throw it forward.
const STEP_MOST: f64 = 0.25;
/// Where a curl is said to have left from when the marker is nowhere: off the bar, unseen.
const NOWHERE: f32 = -1e4;

/// The smoke's field: the smoke's density, worked out once a frame at a quarter of the picture's
/// width and half its height into rows of the same texture under the picture, so the noise is
/// worked out once for every eight pixels and the bar's own shader only reads it, taking the
/// air's gradient from neighbouring cells. Its numbers are in the bar's units unless they say
/// otherwise.
const FIELD: &str = r#"
precision highp float;
varying vec2 v_coords;
uniform float alpha;
#if defined(DEBUG_FLAGS)
uniform float tint;
#endif

// The picture's width and height in screen pixels, and screen pixels to one of the bar's units.
uniform vec3 frame;
// The air's clock in seconds, the newest curl's number, the marker's middle (far off the bar for
// none), and how strongly the marker glows.
uniform vec4 air;
// Where each curl left from, the newest first: across the bar, in its units.
uniform vec4 origins;
uniform vec3 origins_more;
// How far the smoke has drifted sideways with the workspace slides, in its flow: towards the
// middle on one side and away from it on the other, so it all goes one way.
uniform float drift;

const float PI = 3.14159265;
// The thin haze everywhere, as a share of the thickest smoke.
const float HAZE = 0.12;
// How fast the smoke comes down the tunnel towards you, in its depth a second, and how fast the
// curls drift outwards, units a second.
const float TOWARDS = 0.22;
const float OUTWARDS = 1.5;
// The height of the marker's line, which the curls leave from.
const float WAKE_Y = 31.5;

vec3 mod289(vec3 x) { return x - floor(x * (1.0 / 289.0)) * 289.0; }
vec4 mod289(vec4 x) { return x - floor(x * (1.0 / 289.0)) * 289.0; }
vec4 permute(vec4 x) { return mod289(((x * 34.0) + 1.0) * x); }
vec4 taylorInvSqrt(vec4 r) { return 1.79284291400159 - 0.85373472095314 * r; }

// Simplex noise in three dimensions, from webgl-noise by Ian McEwan and Stefan Gustavson.
// Copyright (C) 2011 Ashima Arts, (C) 2011-2016 Stefan Gustavson. Distributed under the MIT
// License.
float snoise(vec3 v) {
    const vec2 C = vec2(1.0 / 6.0, 1.0 / 3.0);
    const vec4 D = vec4(0.0, 0.5, 1.0, 2.0);
    vec3 i = floor(v + dot(v, C.yyy));
    vec3 x0 = v - i + dot(i, C.xxx);
    vec3 g = step(x0.yzx, x0.xyz);
    vec3 l = 1.0 - g;
    vec3 i1 = min(g.xyz, l.zxy);
    vec3 i2 = max(g.xyz, l.zxy);
    vec3 x1 = x0 - i1 + C.xxx;
    vec3 x2 = x0 - i2 + C.yyy;
    vec3 x3 = x0 - D.yyy;
    i = mod289(i);
    vec4 p = permute(permute(permute(i.z + vec4(0.0, i1.z, i2.z, 1.0))
        + i.y + vec4(0.0, i1.y, i2.y, 1.0)) + i.x + vec4(0.0, i1.x, i2.x, 1.0));
    float n_ = 0.142857142857;
    vec3 ns = n_ * D.wyz - D.xzx;
    vec4 j = p - 49.0 * floor(p * ns.z * ns.z);
    vec4 x_ = floor(j * ns.z);
    vec4 y_ = floor(j - 7.0 * x_);
    vec4 x = x_ * ns.x + ns.yyyy;
    vec4 y = y_ * ns.x + ns.yyyy;
    vec4 h = 1.0 - abs(x) - abs(y);
    vec4 b0 = vec4(x.xy, y.xy);
    vec4 b1 = vec4(x.zw, y.zw);
    vec4 s0 = floor(b0) * 2.0 + 1.0;
    vec4 s1 = floor(b1) * 2.0 + 1.0;
    vec4 sh = -step(h, vec4(0.0));
    vec4 a0 = b0.xzyw + s0.xzyw * sh.xxyy;
    vec4 a1 = b1.xzyw + s1.xzyw * sh.zzww;
    vec3 p0 = vec3(a0.xy, h.x);
    vec3 p1 = vec3(a0.zw, h.y);
    vec3 p2 = vec3(a1.xy, h.z);
    vec3 p3 = vec3(a1.zw, h.w);
    vec4 norm = taylorInvSqrt(vec4(dot(p0, p0), dot(p1, p1), dot(p2, p2), dot(p3, p3)));
    p0 *= norm.x;
    p1 *= norm.y;
    p2 *= norm.z;
    p3 *= norm.w;
    vec4 m = max(0.6 - vec4(dot(x0, x0), dot(x1, x1), dot(x2, x2), dot(x3, x3)), 0.0);
    m = m * m;
    return 42.0 * dot(m * m, vec4(dot(p0, x0), dot(p1, x1), dot(p2, x2), dot(p3, x3)));
}

float fbm(vec3 q) {
    return 0.6 * snoise(q) + 0.28 * snoise(q * 2.03 + 7.1) + 0.12 * snoise(q * 4.1 + 3.3);
}

float hash(float n) {
    return fract(sin(n * 12.9898) * 43758.5453);
}

// Where `p` lies in the tunnel, the wind coming down it towards you from the bar's middle: how
// deep it is (far at the middle, near at the ends, as in perspective), how high, and which side of
// the middle. The smoke is drawn in these, so it comes from far off at the middle, small, and grows
// and speeds up as it streams out to either end towards you.
vec3 tunnel(vec2 p) {
    float centre = 0.5 * frame.x / frame.z;
    float out_from = max(abs(p.x - centre), 40.0);
    float depth = 1000.0 / out_from;
    return vec3(depth, (p.y - 20.0) * depth / 40.0, sign(p.x - centre));
}

// The fog at `p`, given where it lies in the tunnel: smooth, soft billows coming towards you,
// curled by the air, gathering here and clearing there over tens of seconds, at any height in the
// glass. It thins softly at its edges, and far off down the tunnel it is fainter.
float fog(vec2 p, vec3 at, float t) {
    float flow = at.x * 5.4 + TOWARDS * t - at.z * drift;
    vec3 q = vec3(flow * 0.5, at.y * 1.6, at.z * 5.0);
    // The billows change only slowly as they come, so the eye can follow one past.
    vec2 w = vec2(snoise(q * 0.6 + vec3(0.0, 0.0, t * 0.007)),
                  snoise(q * 0.6 + vec3(5.2, 0.0, t * 0.007 + 3.0)));
    float body = 0.5 + 0.5 * fbm(q + vec3(1.2 * w, t * 0.01));
    float life = snoise(vec3(flow * 0.12, at.z * 3.0, t * 0.012));
    float d = smoothstep(0.25, 0.9, body + 0.55 * life);
    // Nearer smoke, on the near side of the tunnel, streaks past twice as fast towards the ends,
    // fainter, so you feel yourself moving through it.
    // Near the middle they are too far off to show, so their noise is skipped there.
    float near = smoothstep(150.0, 600.0, 1000.0 / at.x);
    if (near > 0.0) {
        float near_n = (0.5 * flow) * 1.2;
        float wisps = 0.5 + 0.5 * fbm(vec3(near_n, at.y * 0.4, at.z * 9.0 + t * 0.004));
        d = max(d, 0.6 * smoothstep(0.55, 0.9, wisps) * near);
    }
    // A thin haze fills the whole glass between the billows, as in a club, so the beams always
    // have something to light.
    d = HAZE + (1.0 - HAZE) * d;
    float far = mix(0.5, 1.0, smoothstep(1.5, 8.0, 1000.0 / max(at.x, 0.1) / 40.0));
    return d * far * smoothstep(0.0, 7.0, p.y) * (0.75 + 0.25 * smoothstep(10.0, 39.0, p.y));
}

float origin(int k) {
    if (k == 0) return origins.x;
    if (k == 1) return origins.y;
    if (k == 2) return origins.z;
    if (k == 3) return origins.w;
    if (k == 4) return origins_more.x;
    if (k == 5) return origins_more.y;
    return origins_more.z;
}

// The marker's curls as smoke: each one comes towards you, swelling as it does, drifts outwards
// from the middle and rises from where it left, breathes, turns and fades on its own clock.
float curls(vec2 p, float t) {
    float acc = 0.0;
    for (int k = 0; k < 7; k++) {
        float from = origin(k);
        if (from < -1000.0) continue;
        float n = air.y - float(k);
        float a = t - n * SHED;
        float life = 45.0 + 30.0 * hash(n);
        float side = mod(n, 2.0) < 0.5 ? 1.0 : -1.0;
        float away = from < 0.5 * frame.x / frame.z ? -1.0 : 1.0;
        float across = from + away * (12.0 + OUTWARDS * a);
        // Too far along the bar to reach here at its widest breath: skip its noise.
        if (abs(p.x - across) > 5.2 * (4.0 + 0.22 * a)) continue;
        float lift = -0.22 * a + 10.0 * snoise(vec3(n * 1.7, a * 0.03, 5.0));
        vec2 c = vec2(across, clamp(WAKE_Y + side * 3.0 + lift, 7.0, 35.0));
        float breathe = 1.0 + 0.3 * snoise(vec3(n * 3.1, a * 0.12, 0.0));
        float r0 = (4.0 + 0.22 * a) * breathe;
        float fade = smoothstep(0.0, 6.0, a) * smoothstep(life, life * 0.45, a);
        vec2 d = p - c;
        float r = length(d);
        float arm = 0.5 + 0.5 * sin(atan(d.y, d.x) + side * 1.6 * r / r0 - side * 0.3 * a);
        acc += fade * exp(-r * r / (1.8 * r0 * r0)) * (0.55 + 0.45 * arm);
    }
    return acc;
}

// All the smoke at `p`: the fog, and the curls.
float smoke(vec2 p, float t) {
    return fog(p, tunnel(p), t) + 0.96 * curls(p, t);
}

// The smoke here, for the picture's pixels under this one of the field's.
void main() {
    float here = clamp(smoke(v_coords * frame.xy / frame.z, air.x), 0.0, 1.0);
    gl_FragColor = vec4(here, here, here, 1.0) * alpha;
#if defined(DEBUG_FLAGS)
    if (tint == 1.0)
        gl_FragColor = vec4(0.0, 0.2, 0.0, 0.2) + gl_FragColor * 0.8;
#endif
}
"#;

/// The ink map: how near each spot of the bar is to its text and icons, worked out from the
/// picture once each time it is painted, at the field's resolution, into rows of the same texture
/// under the field. Red is how near a bright pixel is, a few pixels round, and green how near one is
/// along a stretch of its line, which is what a beam has to stay clear of not to strike text
/// through; both fade smoothly with distance. Its numbers
/// are in the bar's units unless they say otherwise.
const INK: &str = r#"#version 100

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

// The picture's width and height in screen pixels, and screen pixels to one of the bar's units.
uniform vec3 frame;

void main() {
    vec2 px = v_coords * frame.xy;
    float near = 0.0;
    float along = 0.0;
    // Each bright pixel counts for less the further off it is, so both fade smoothly with
    // distance rather than stopping at an edge.
    for (int j = -3; j <= 3; j++) {
        for (int i = -14; i <= 14; i++) {
            vec2 off = vec2(float(i) * 2.0, float(j) * 1.5);
            float ink = dot(texture2D(tex, (px + off * frame.z) / frame.xy).rgb, vec3(0.33));
            along = max(along, ink * exp(-off.x * off.x / 256.0 - off.y * off.y / 16.0));
            near = max(near, ink * exp(-dot(off, off) / 9.0));
        }
    }
    gl_FragColor = vec4(near, along, 0.0, 1.0) * alpha;
#if defined(DEBUG_FLAGS)
    if (tint == 1.0)
        gl_FragColor = vec4(0.0, 0.2, 0.0, 0.2) + gl_FragColor * 0.8;
#endif
}
"#;

/// The bar's shader: the picture bent by the air, with the light the smoke, the lasers and the
/// edge add to it. Its colours are premultiplied, and the light is added to them without
/// changing their alpha.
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

// The picture's width and height in screen pixels, screen pixels to one of the bar's units, and
// the height of the texture holding the picture with the smoke's field under it.
uniform vec4 frame;
// The air's clock in seconds, the newest curl's number, the marker's middle (far off the bar for
// none), and how strongly the marker glows.
uniform vec4 air;
uniform vec3 ring;
// Where a docked pane's frame carries the bar on down, so its foot has no edge: left and right.
uniform vec2 gap;
// The clock, the date and the chip after them, which the lasers stay clear of: left and right.
uniform vec2 clock;
// How far the projector has powered up, 0 to 1.
uniform float stage;
// The laser show at this moment, the same for every pixel: the cosine and sine of the inner
// pair's tilt and the outer pair's, and how brightly each pair is lit and how strongly the
// projector flares where the scissors meet.
uniform vec4 scissors;
uniform vec3 show;

// How far a beam reaches once the projector has fully powered up, units: past either end.
const float POWER_REACH = 1400.0;
// How wide the pane's bevelled edge is, in the bar's units, and the glass's own green in it.
const float BEVEL = 4.0;
const vec3 GLASS_GREEN = vec3(0.5, 0.9, 0.78);

const vec3 PALE = vec3(0.86, 0.97, 1.0);

// The smoke at the picture's pixel `px`, from the field in the texture's rows under the picture.
float field(vec2 px) {
    vec2 cells = ceil(frame.xy / vec2(FIELD_X, FIELD_Y));
    vec2 at = clamp(px / vec2(FIELD_X, FIELD_Y), vec2(0.5), cells - 0.5);
    return texture2D(tex, vec2(at.x, frame.y + at.y) / frame.xw).r;
}

// How near the picture's pixel `px` is to text and icons, from the ink map under the field: a few
// pixels round, and along its line.
vec2 inked(vec2 px) {
    vec2 cells = ceil(frame.xy / vec2(FIELD_X, FIELD_Y));
    vec2 at = clamp(px / vec2(FIELD_X, FIELD_Y), vec2(0.5), cells - 0.5);
    return texture2D(tex, vec2(at.x, frame.y + cells.y + at.y) / frame.xw).rg;
}

// `c` with its colour pushed further from grey, as laser light is.
vec3 vivid(vec3 c) {
    float grey = dot(c, vec3(0.3, 0.59, 0.11));
    return clamp(mix(vec3(grey), c, 1.6), 0.0, 1.0);
}

// How far either way from the bar's `middle` the clock, the date and the chip after them reach,
// whichever side is the longer, so what is done round them is the same on both sides.
float clock_half(float middle) {
    return max(middle - clock.x, clock.y - middle);
}

// How much of a beam's light shows `x` units along the bar, its projector at `middle`: the
// projector sits behind the clock, so from just clear of the clock, the date and the chip, a beam
// fades steadily the nearer it is to the middle, and is gone there.
float clear_of_clock(float x, float middle) {
    return smoothstep(0.0, clock_half(middle) + 30.0, abs(x - middle));
}

// One laser beam from `from` along `dir`, of colour `hue`, through smoke `through`: a straight
// line with a sharp edge, in a vivid colour, with a thin white-hot line down its middle and only
// a breath of glow round it, the same brightness all along. In perspective it is widest at its
// projector and thins as it goes away. Smoke it crosses lights up a little more.
vec3 beam(vec2 p, vec2 from, vec2 dir, vec3 hue, float f, float through) {
    vec2 rel = p - from;
    float along = dot(rel, dir);
    float width = max(1.6 * f * (1.0 - along / 2600.0), 0.8);
    float off = (rel.x * dir.y - rel.y * dir.x) * f;
    if (along < 0.0 || abs(off) > 8.0 * width) return vec3(0.0);
    // The edge falls off over well under a pixel, so it is sharp without stepping.
    float body = 1.0 - smoothstep(0.5 * width - 0.35, 0.5 * width + 0.35, abs(off));
    float hot = exp(-off * off / (0.06 * width * width + 0.04));
    float glow = exp(-off * off / (6.0 * width * width));
    // In thick smoke the beam's light spreads a little into the haze round it.
    float bloom = exp(-off * off / (40.0 * width * width)) * through;
    // Seen mostly for its own light, smoke or not, and a little more where smoke is thick.
    float seen = 0.6 + 0.5 * through;
    float clear = clear_of_clock(from.x + dir.x * along, from.x);
    // Powering up, the beam draws out from the projector.
    float front = stage * POWER_REACH;
    float drawn_out = 1.0 - smoothstep(front - 40.0, front, along);
    vec3 colour = vivid(hue);
    return (colour * body + vec3(0.75) * hot * body + 0.05 * colour * glow + 0.025 * colour * bloom)
        * exp(-along / 1800.0) * seen * clear * drawn_out;
}

// The laser projector at the bar's very middle, half-way up, behind the clock, as at a show. Its
// pattern is symmetrical, left to right and top to bottom: four beams each way in the primary
// colour, an inner pair and an outer pair, which open and close against each other like scissors,
// crossing in a diamond behind the clock. The pairs swell and fade in turn, so most of the time one
// pair is lit each way and the other has sunk low, and the whole show breathes; how is worked out
// once a frame, in `scissors` and `show`.
const vec2 PROJECTOR_Y = vec2(0.5, 20.0);

// Beam `i` of the four on the `side` of the projector a pixel is on (each beam only reaches its
// own side): which way it goes, and how brightly it is lit.
void beam_of(int i, float side, out vec2 dir, out float lit) {
    bool inner = i < 2;
    float up = i == 0 || i == 2 ? 1.0 : -1.0;
    vec2 tilt = inner ? scissors.xy : scissors.zw;
    lit = inner ? show.x : show.y;
    dir = vec2(side * tilt.x, -up * tilt.y);
}

vec3 lasers(vec2 p, float wide, float f, float through) {
    vec3 acc = vec3(0.0);
    vec2 from = vec2(wide * PROJECTOR_Y.x, PROJECTOR_Y.y);
    float side = p.x < from.x ? -1.0 : 1.0;
    for (int i = 0; i < 4; i++) {
        vec2 dir;
        float lit;
        beam_of(i, side, dir, lit);
        acc += beam(p, from, dir, ring, f, through) * lit;
    }
    return acc;
}

// Light catching the glass where a beam meets it: at the top edge or the polished foot, each
// lit beam lights a point in its colour, white at the middle, drawn out a little along the edge
// with a soft bloom. A pair that has faded catches nothing, and one swelling catches the glass
// only as it nears its full brightness.
vec3 glints(vec2 px, vec2 p, float f, float wide) {
    vec3 acc = vec3(0.0);
    vec2 from = vec2(wide * PROJECTOR_Y.x, PROJECTOR_Y.y);
    float side = p.x < from.x ? -1.0 : 1.0;
    vec3 hue = ring;
    for (int i = 0; i < 4; i++) {
        vec2 dir;
        float lit;
        beam_of(i, side, dir, lit);
        float catching = smoothstep(0.5, 0.8, lit);
        if (catching <= 0.0) continue;
        // Up to the top edge, or down to the foot's middle.
        float to = dir.y < 0.0 ? 0.5 * f : frame.y - 0.5 * f;
        float along = abs((to / f - from.y) / dir.y);
        vec2 hit = from + dir * along;
        if (hit.x < 0.0 || hit.x > wide) continue;
        // Powering up, a beam catches the glass only once it has reached it, and flashes as it
        // arrives.
        float front = stage * POWER_REACH;
        if (along > front) continue;
        float arrives = 1.0 + 1.5 * exp(-pow((front - along) / 50.0, 2.0)) * (1.0 - step(0.999, stage));
        // Where a docked pane's frame carries the bar on down, the foot has no edge to catch.
        if (dir.y > 0.0 && hit.x > gap.x && hit.x < gap.y) continue;
        vec2 d = vec2((p.x - hit.x) * f, px.y - to);
        if (abs(d.x) > 60.0 * f || abs(d.y) > 8.0 * f) continue;
        float point = exp(-dot(d, d) / (1.2 * f * f));
        float drawn = exp(-abs(d.x) / (14.0 * f)) * exp(-d.y * d.y / (0.35 * f * f));
        float bloom = exp(-dot(d, d) / (30.0 * f * f));
        vec3 colour = vivid(hue);
        acc += (mix(colour, vec3(1.0), 0.6) * 0.7 * point + colour * (0.32 * drawn + 0.085 * bloom))
            * lit * catching * exp(-along / 1800.0) * arrives * clear_of_clock(hit.x, from.x);
    }
    return acc;
}

void main() {
    float f = frame.z;
    vec2 px = v_coords * frame.xw;
    // The pane's edges are bevelled: over the last few units to each edge its face curves away
    // and catches the light in the glass, so the smoke and the lasers brighten as they reach an
    // edge. Nothing behind it is bent, so no light folds back on itself there.
    // At a corner the two faces meet in a mitre, a clean diagonal seam: the way the surface
    // turns there swings from one face's to the other's over about a pixel, so each keeps its
    // own light up to the seam. Where a docked pane's frame carries the bar on down, the foot's
    // bevel tapers away into it.
    float bevel_w = BEVEL * f;
    float into_dock = min(px.x - gap.x * f, gap.y * f - px.x);
    float to_foot = frame.y - px.y + 4.0 * max(into_dock, 0.0);
    float across_y = min(px.y, to_foot);
    vec2 way_y = px.y < to_foot ? vec2(0.0, -1.0) : vec2(0.0, 1.0);
    float across_x = min(px.x, frame.x - px.x);
    vec2 way_x = px.x < frame.x - px.x ? vec2(-1.0, 0.0) : vec2(1.0, 0.0);
    float edge_d = min(across_x, across_y);
    float end_share = smoothstep(-0.75, 0.75, across_y - across_x);
    vec2 out_way = normalize(mix(way_y, way_x, end_share));
    float bevelled = clamp(edge_d / bevel_w, 0.0, 1.0);
    vec2 uv = v_coords;
    vec2 p = px / f;
    float wide = frame.x / f;

    // The smoke, worked out at a lower resolution once a frame, and the air's gradient across
    // the field's neighbouring cells, as a schlieren photograph reads it.
    float here = field(px);
    vec2 step_px = vec2(FIELD_X, FIELD_Y);
    vec2 g = vec2(field(px + vec2(step_px.x, 0.0)) - field(px - vec2(step_px.x, 0.0)),
                  field(px + vec2(0.0, step_px.y)) - field(px - vec2(0.0, step_px.y)))
        * f / (2.0 * step_px);
    g = clamp(g * vec2(26.0, 7.0), -GRADIENT, GRADIENT);
    float strength = length(g);
    float glass = step(p.y, 39.0);
    vec2 ink = inked(px);

    // The picture behind, bent by the air: a little over the text, more in the lower glass. Clear
    // of the text and icons the bend splits its colours a hint, as a prism does; along their line
    // it doesn't, so their edges stay clean.
    float bending = glass * smoothstep(8.0, 30.0, p.y) * mix(0.45, 1.0, smoothstep(24.0, 32.0, p.y));
    // Unbent, it takes a single read.
    vec4 behind = texture2D(tex, uv);
    if (bending > 0.0) {
        vec2 bend = clamp(g, -1.5, 1.5) * bending * f / frame.xw;
        // Never into the field's rows under the picture.
        float floor_y = (frame.y - 0.5) / frame.w;
        behind = texture2D(tex, vec2(uv.x + bend.x, min(uv.y + bend.y, floor_y)));
        float split = 0.45 * (1.0 - smoothstep(0.03, 0.2, ink.y));
        if (split > 0.0) {
            vec2 r_at = uv + (1.0 + split) * bend;
            vec2 b_at = uv + (1.0 - split) * bend;
            behind.r = texture2D(tex, vec2(r_at.x, min(r_at.y, floor_y))).r;
            behind.b = texture2D(tex, vec2(b_at.x, min(b_at.y, floor_y))).b;
        }
    }
#if defined(NO_ALPHA)
    behind = vec4(behind.rgb, 1.0);
#endif

    // The pane: a tint deepening towards the foot.
    float body = smoothstep(14.0, 39.0, p.y);
    vec3 light = ring * 0.016 * body * glass;

    // The lasers cross the smoke, which catches the light, as edge-lit glass does, nearly white
    // with a touch of the ring, and its rims show faintly in the ring's colour. Right beside a
    // beam the smoke's own glow is a little darker, so the beam stands out.
    vec3 beams = lasers(p, wide, f, smoothstep(0.05, 0.9, here)) * 0.42 * glass;
    float beside = smoothstep(0.0, 0.1, dot(beams, vec3(0.33)));
    light += mix(PALE, ring, 0.25) * smoothstep(0.0, 1.0, here) * (0.053 + 0.039 * body) * glass
        * (1.0 - 0.5 * beside);
    light += mix(PALE, ring, 0.4) * smoothstep(0.08, 0.8, strength) * 0.03 * glass * smoothstep(16.0, 39.0, p.y);

    // Text and icons stay easy to read: round anything bright in the picture, the smoke's light
    // is held back, so a glyph keeps a dark margin; and a beam through a line of text would
    // strike it through, so beams are held back along the whole line, passing over or under the
    // numbers and icons, never through them.
    light *= 1.0 - 0.8 * smoothstep(0.15, 0.4, ink.x);
    // Behind the clock, the date and the chip, where the projector is, the glass is darker all
    // the way across, the chip as much as the clock, so neither sits on a bright patch: the smoke
    // and the beams are held back evenly, and the beams a little more along the text.
    float half_block = clock_half(wide * 0.5);
    float behind_clock = 1.0 - smoothstep(half_block - 12.0, half_block + 24.0, abs(p.x - wide * 0.5));
    light *= 1.0 - 0.7 * behind_clock;
    beams *= 1.0 - 0.6 * behind_clock;
    beams *= 1.0 - mix(0.92, 0.54, behind_clock) * smoothstep(0.05, 0.5, ink.y);

    // Where the scissor pairs meet, about every half a minute, the projector flares softly
    // behind the clock, held back round its text, and the beams brighten near it.
    float meet = show.z;
    vec2 to_projector = (p - vec2(wide * PROJECTOR_Y.x, PROJECTOR_Y.y)) * vec2(0.35, 1.0);
    light += ring * meet * 0.12 * exp(-dot(to_projector, to_projector) / 300.0) * glass
        * (1.0 - 0.8 * smoothstep(0.15, 0.4, ink.x));
    beams *= 1.0 + 0.5 * meet * exp(-abs(p.x - wide * PROJECTOR_Y.x) / 250.0);

    // Where the beams catch the glass, after that: on its edges, never on the text.
    beams += glints(px, p, f, wide);

    // The polished edge along the foot, wavering with the air: a bright outer face and an inner
    // reflection, lit only where fog sits against it, so it comes and goes with the smoke. None
    // where a docked pane's frame carries the bar on down.
    float foot = frame.y - 0.5 * f;
    float waver = clamp(g.y * 5.0 / 7.0, -0.8, 0.8) * f;
    float d1 = (px.y - (foot + waver)) / f;
    float d2 = (px.y - (foot - 2.2 * f + 0.6 * waver)) / f;
    float near = exp(-pow((p.x - air.z) / 300.0, 2.0)) * air.w;
    // Only the rows round the foot have an edge to light.
    float lit = 0.0;
    if (p.y > 35.0) {
        lit = 0.32 * smoothstep(0.0, 0.8, field(vec2(px.x, 38.0 * f)));
    }
    float in_gap = clamp(min(px.x + 0.5, gap.y * f) - max(px.x - 0.5, gap.x * f), 0.0, 1.0);
    float edge = (exp(-d1 * d1 / 0.38) + 0.34 * glass * exp(-d2 * d2 / 0.5)) * lit * (1.0 - in_gap);
    light += mix(ring, PALE, 0.18 + 0.2 * near) * edge;

    // The bevel reflects the room, as glass does at a glancing angle, holding faint streaks of
    // light and dark. It catches more from above: most on the top, less on the ends, little on the foot, which faces
    // away and shades the picture a little. A fine line runs where it meets the flat face and
    // another at the very edge, and through it shows the glass's own cool green. The smoke's
    // light and the beams brighten across the bevel, most at the very edge.
    vec3 bevel_colour = vec3(0.0);
    float catches = 0.0;
    if (edge_d < bevel_w + 2.0 * f) {
        float lit_from = 0.5 - 0.5 * out_way.y;
        float run = mix(p.x, p.y * 4.0, end_share);
        float streaks = 0.5 + 0.5 * sin(run * 0.023 + 1.3) * sin(run * 0.0071 + 0.4);
        float reflects = 0.4 + 0.6 * streaks * streaks;
        float slope = (1.0 - bevelled) * (1.0 - bevelled);
        float ridge = exp(-pow(edge_d - bevel_w, 2.0) / (0.5 * f * f));
        float outer = exp(-pow(edge_d - 0.5, 2.0) / 0.45);
        float caught = (slope * 0.15 + ridge * 0.085 + outer * 0.15) * mix(0.3, 1.0, lit_from) * reflects;
        behind.rgb *= 1.0 - 0.4 * slope * (1.0 - lit_from);
        bevel_colour = mix(PALE, GLASS_GREEN, 0.35 + 0.3 * (1.0 - bevelled)) * caught;
        catches = 0.9 * slope + 0.42 * outer;
    }

    // The beams go over the ceiling the rest of the light keeps to, so their colours stay vivid.
    // The glass's own light is kept low, so the bar reads dark.
    vec3 glow = min(0.64 * light, vec3(0.7, 0.9, 1.0)) + beams;
    vec3 added = min(glow * (1.0 + catches) + bevel_colour, vec3(1.0));
    vec4 color = vec4(behind.rgb + added * behind.a, behind.a) * alpha;
#if defined(DEBUG_FLAGS)
    if (tint == 1.0)
        color = vec4(0.0, 0.2, 0.0, 0.2) + color * 0.8;
#endif
    gl_FragColor = color;
}
"#;

/// Mark the glass's programs in a renderer's keeping.
struct Program;
struct FieldProgram;
struct InkProgram;

/// The smoke's field has one cell for this many screen pixels across, and this many down.
const FIELD_X: f32 = 4.0;
const FIELD_Y: f32 = 2.0;
/// The largest gradient of the air the bar's shader takes, either way.
const GRADIENT: f32 = 2.0;
/// The lasers' scissors: how far the pairs open and close either way, in radians, and how long
/// they take to open and close again, in seconds. It keeps the fastest beam under ten degrees a
/// minute: a beam's far end moves a few pixels a second, which shows if you watch it for a few
/// seconds and stays out of the way if you don't.
pub(crate) const SCISSOR: f32 = 0.014;
pub(crate) const SCISSOR_PERIOD: f32 = 31.0;
/// How brightly the resting pair of beams is lit, a share of the pair at its height.
const RESTING: f64 = 0.15;

/// The shaders with the numbers they share with the clock and the field here.
fn source() -> String {
    shader::with_constants(
        SHADER,
        &[
            ("FIELD_X", &FIELD_X),
            ("FIELD_Y", &FIELD_Y),
            ("GRADIENT", &GRADIENT),
        ],
    )
}

fn field_source() -> String {
    shader::with_constants(FIELD, &[("SHED", &SHED)])
}

/// The bar's shader's numbers, all plain values.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Uniforms {
    frame: [f32; 4],
    air: [f32; 4],
    ring: [f32; 3],
    gap: [f32; 2],
    clock: [f32; 2],
    stage: [f32; 1],
    scissors: [f32; 4],
    show: [f32; 3],
}

impl shader::Uniforms for Uniforms {
    fn values(&self) -> Values {
        Values::default()
            .with("frame", self.frame)
            .with("air", self.air)
            .with("ring", self.ring)
            .with("gap", self.gap)
            .with("clock", self.clock)
            .with("stage", self.stage)
            .with("scissors", self.scissors)
            .with("show", self.show)
    }
}

/// The ink map's shader's numbers: the picture's size and screen pixels to a unit.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct InkUniforms {
    frame: [f32; 3],
}

impl shader::Uniforms for InkUniforms {
    fn values(&self) -> Values {
        Values::default().with("frame", self.frame)
    }
}

/// The field's shader's numbers.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct FieldUniforms {
    frame: [f32; 3],
    air: [f32; 4],
    origins: [f32; 4],
    origins_more: [f32; 3],
    drift: [f32; 1],
}

impl shader::Uniforms for FieldUniforms {
    fn values(&self) -> Values {
        Values::default()
            .with("frame", self.frame)
            .with("air", self.air)
            .with("origins", self.origins)
            .with("origins_more", self.origins_more)
            .with("drift", self.drift)
    }
}

/// GLSL's smoothstep.
fn smoothstep(from: f64, to: f64, x: f64) -> f64 {
    let x = ((x - from) / (to - from)).clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// The laser show at the air's time `t` with the projector's power at `power`, the same for every
/// pixel of the bar, for its shader: the cosine and sine of the inner pair's tilt and of the outer
/// pair's; and how brightly each pair is lit and how strongly the projector flares where the
/// scissors meet.
fn show(t: f64, power: f32) -> ([f32; 4], [f32; 3]) {
    use std::f64::consts::TAU;
    let power = power as f64;
    let (reach, period) = (SCISSOR as f64, SCISSOR_PERIOD as f64);
    let scissor = reach * (TAU * t / period).sin();
    // The scissors open and close against each other.
    let tilt = |angle: f64| [angle.cos() as f32, angle.sin() as f32];
    let [inner_cos, inner_sin] = tilt(0.022 + scissor);
    let [outer_cos, outer_sin] = tilt(0.05 - scissor);
    // The pairs swell and fade in turn, handing over in a few seconds, so most of the time one
    // pair is lit each way and the other rests at a faint share of it; the whole show breathes.
    let swell = (TAU * t / 23.0).sin();
    let lit = |swell: f64| {
        (0.85 + 0.15 * (TAU * t / 41.0).sin())
            * (RESTING + (1.0 - RESTING) * smoothstep(-0.4, 0.4, swell))
    };
    let meet = (-((2.0 * reach - 2.0 * scissor) / 0.0025).powi(2)).exp() * power;
    (
        [inner_cos, inner_sin, outer_cos, outer_sin],
        [lit(swell) as f32, lit(-swell) as f32, meet as f32],
    )
}

/// How many screens' air has been started, so each one's starts somewhere else.
static AIRS: AtomicU64 = AtomicU64::new(0);

/// One screen's air: its own clock, which a workspace slide runs faster, how far its smoke has
/// drifted with the slides, and where its curls left from.
#[derive(Debug)]
pub struct Air {
    /// The air's clock, in seconds.
    t: f64,
    /// When it was last moved on, by the wall clock.
    last: Option<f64>,
    /// Where the view was, in workspaces, when the air was last moved on, and whether it was
    /// sliding then.
    camera: Option<f64>,
    sliding: bool,
    /// How far the smoke has drifted sideways with the slides, in its flow.
    drift: f64,
    /// The step of a fifteenth of a second last drawn, and the clock and the drift as they were
    /// drawn then.
    held: (i64, f64, f64),
    /// How far the projector has powered up, 0 to 1, and when that was last moved on.
    power: f64,
    power_last: Option<f64>,
    /// Each curl's number and where it left from, by its number's place in the ring.
    origins: [(i64, f32); CURLS + 1],
}

impl Default for Air {
    fn default() -> Self {
        let n = AIRS.fetch_add(1, Ordering::Relaxed);
        Self::starting_at((n as f64 * 1777.0) % WRAP)
    }
}

impl Air {
    fn starting_at(t: f64) -> Self {
        Self {
            t,
            last: None,
            camera: None,
            sliding: false,
            drift: 0.0,
            held: (i64::MIN, t, 0.0),
            power: 0.0,
            power_last: None,
            origins: [(i64::MIN, NOWHERE); CURLS + 1],
        }
    }

    /// The clock as it was last drawn, seconds.
    pub fn drawn_at(&self) -> f64 {
        self.held.1
    }

    /// How far the smoke had drifted sideways with the slides as it was last drawn.
    fn drawn_drift(&self) -> f64 {
        self.held.2
    }

    /// Moves the clock on to `now`, if it `moves`, with the marker's middle at `marker` in the
    /// bar's units and the view at `camera`, in workspaces. While the view slides, the air runs
    /// faster the faster it goes and the smoke drifts the way it goes, at the display's own rate;
    /// otherwise it is drawn as it was at the last fifteenth of a second, so the screen is woken
    /// only that often. Standing still, the time holds. Says the time to draw at.
    fn advance(&mut self, now: f64, moves: bool, marker: Option<f32>, camera: f64) -> f64 {
        // After a pause (the bar hidden, or another style), what the view did meanwhile isn't a
        // slide to follow.
        let fresh = self.last.is_some_and(|last| now - last <= STEP_MOST);
        let slid = self
            .camera
            .filter(|_| fresh)
            .map_or(0.0, |was| camera - was);
        self.camera = Some(camera);
        let step = self.last.map(|last| (now - last).clamp(0.0, STEP_MOST));
        let pace = step
            .filter(|step| *step > 0.0)
            .map_or(0.0, |step| slid / step);
        self.sliding = moves && pace.abs() > STILL;
        if moves && let Some(step) = step {
            let speed = (1.0 + RUSH_GAIN * pace.abs()).min(RUSH_PEAK);
            self.t = (self.t + step * speed) % WRAP;
            self.drift += slid * DRIFT;
        }
        self.last = Some(now);
        let step = (now * STEPS).floor() as i64;
        if !moves || self.sliding || step != self.held.0 {
            self.held = (step, self.t, self.drift);
        }
        let at = self.held.1;
        self.note_curls(at, marker.unwrap_or(NOWHERE));
        at
    }

    /// The projector's power at `now`, for the shader: it powers up while the desktop is `shown`
    /// and goes down while it fades; without motion (`animated` false) it is simply on, and
    /// without `lasers` simply off.
    fn stage(&mut self, now: f64, shown: bool, animated: bool, lasers: bool) -> f32 {
        let step = self
            .power_last
            .map_or(0.0, |last| (now - last).clamp(0.0, STEP_MOST));
        self.power_last = Some(now);
        self.power = if !lasers {
            0.0
        } else if !animated {
            1.0
        } else if shown {
            (self.power + step / POWER_UP).min(1.0)
        } else {
            (self.power - step / POWER_DOWN).max(0.0)
        };
        let eased = self.power * self.power * (3.0 - 2.0 * self.power);
        eased as f32
    }

    /// The newest curl's number at `at`.
    fn newest(at: f64) -> i64 {
        (at / SHED).floor() as i64
    }

    /// Notes where the newest curl at `at` left from, the marker's middle at `marker`, if it is
    /// new.
    fn note_curls(&mut self, at: f64, marker: f32) {
        let n = Self::newest(at);
        let place = &mut self.origins[n.rem_euclid(CURLS as i64 + 1) as usize];
        if place.0 != n {
            *place = (n, marker);
        }
    }

    /// Where each of the curls alive at `at` left from, the newest first. One left before this
    /// screen's air began is taken to have left from the marker where it is now.
    fn curl_origins(&self, at: f64, marker: f32) -> [f32; CURLS] {
        let newest = Self::newest(at);
        std::array::from_fn(|k| {
            let n = newest - k as i64;
            let (noted, from) = self.origins[n.rem_euclid(CURLS as i64 + 1) as usize];
            if noted == n { from } else { marker }
        })
    }
}

/// The bar's picture, uploaded, and its size in screen pixels.
struct Picture {
    texture: GlesTexture,
    size: Size<i32, Physical>,
}

/// The texture the bar is drawn from: the picture, and the smoke's field in the rows under it.
struct Atlas {
    texture: GlesTexture,
    /// The picture's size, which it was made for.
    size: Size<i32, Physical>,
    /// The picture is in it as last painted.
    holds_picture: bool,
    /// The air's time and drift its field was last worked out for.
    field_at: Option<(f64, f64)>,
}

impl Atlas {
    /// The field's size in cells for a picture `size` screen pixels.
    fn cells(size: Size<i32, Physical>) -> Size<i32, Physical> {
        (
            (size.w as f32 / FIELD_X).ceil() as i32,
            (size.h as f32 / FIELD_Y).ceil() as i32,
        )
            .into()
    }

    /// The texture's whole size for a picture `size` screen pixels: the field's rows under it,
    /// and the ink map's under those.
    fn whole(size: Size<i32, Physical>) -> Size<i32, Physical> {
        (size.w, size.h + 2 * Self::cells(size).h).into()
    }
}

/// One screen's glass: the picture it bends, its air, and its element kept from frame to frame.
#[derive(Default)]
pub struct Glass {
    picture: Option<Picture>,
    atlas: Option<Atlas>,
    pub air: Air,
    kept: shader::Kept,
}

/// What the glass is drawn with, besides its picture.
pub struct Look {
    /// The bar's place, in logical pixels.
    pub area: Rectangle<i32, Logical>,
    /// Screen pixels to one of the bar's units.
    pub f: f32,
    /// The marker's middle, in the bar's units, and how strongly it glows.
    pub marker: Option<f32>,
    pub strength: f32,
    pub ring: u32,
    /// Where a docked pane's frame carries the bar on down, in the bar's units.
    pub gap: Option<(f32, f32)>,
    /// The clock's block, its ends in the bar's units.
    pub clock: (f32, f32),
    pub alpha: f32,
    /// Whether the air moves; whether the desktop is shown rather than fading; whether the
    /// glass animates at all, which it doesn't with reduced motion or in the power saver mode; and
    /// whether the projector is on, which it isn't in the power saver mode.
    pub moves: bool,
    pub shown: bool,
    pub animated: bool,
    pub lasers: bool,
    /// Where the view is, in workspaces: it slides between them.
    pub camera: f64,
    pub now: f64,
}

impl Glass {
    /// Takes the bar's picture just painted, to bend.
    pub fn repainted(&mut self, renderer: &mut GlesRenderer, pixmap: &Pixmap) {
        let (w, h) = (pixmap.width() as i32, pixmap.height() as i32);
        self.picture = renderer
            .import_memory(pixmap.data(), Fourcc::Abgr8888, (w, h).into(), false)
            .map_err(|err| tracing::warn!("couldn't upload the bar's picture: {err}"))
            .ok()
            .map(|texture| Picture {
                texture,
                size: (w, h).into(),
            });
        if let Some(atlas) = self.atlas.as_mut() {
            atlas.holds_picture = false;
        }
    }

    /// Lets the picture go, in a style that doesn't need it, and the glass's programs with it,
    /// which hold several megabytes in the driver; they are compiled again if the style comes
    /// back.
    pub fn forget(&mut self, renderer: &GlesRenderer) {
        self.picture = None;
        self.atlas = None;
        shader::release::<Program, GlesTexProgram>(renderer);
        shader::release::<FieldProgram, GlesPixelProgram>(renderer);
        shader::release::<InkProgram, GlesTexProgram>(renderer);
    }

    /// The bar as `look` says. `None` without a picture, or if either shader didn't compile or
    /// the texture couldn't be made or drawn, so the bar is drawn as painted instead.
    pub fn element(&mut self, renderer: &mut GlesRenderer, look: &Look) -> Option<Shaded> {
        let picture = self.picture.as_ref()?;
        let program = shader::program::<Program, _>(
            renderer,
            |renderer| {
                renderer.compile_custom_texture_shader(source(), &shader::names::<Uniforms>())
            },
            "the lit edge's glass",
        )?;
        let field = shader::program::<FieldProgram, _>(
            renderer,
            |renderer| {
                renderer
                    .compile_custom_pixel_shader(field_source(), &shader::names::<FieldUniforms>())
            },
            "the lit edge's smoke",
        )?;
        let ink = shader::program::<InkProgram, _>(
            renderer,
            |renderer| renderer.compile_custom_texture_shader(INK, &shader::names::<InkUniforms>()),
            "the lit edge's ink map",
        )?;
        let at = self
            .air
            .advance(look.now, look.moves, look.marker, look.camera);
        let stage = self
            .air
            .stage(look.now, look.shown, look.animated, look.lasers);
        if self
            .atlas
            .as_ref()
            .is_none_or(|atlas| atlas.size != picture.size)
        {
            let whole = Atlas::whole(picture.size);
            let texture = renderer
                .create_buffer(Fourcc::Abgr8888, (whole.w, whole.h).into())
                .map_err(|err| tracing::warn!("no texture for the lit edge's glass: {err}"))
                .ok()?;
            self.atlas = Some(Atlas {
                texture,
                size: picture.size,
                holds_picture: false,
                field_at: None,
            });
        }
        let atlas = self.atlas.as_mut()?;
        let drift = self.air.drawn_drift();
        if !atlas.holds_picture || atlas.field_at != Some((at, drift)) {
            let numbers = field_uniforms(&self.air, at, picture.size, look);
            let programs = Programs {
                field: &field,
                ink: &ink,
                f: look.f,
            };
            if let Err(err) = fill(renderer, atlas, picture, &programs, &numbers) {
                tracing::warn!("couldn't draw the lit edge's smoke: {err}");
                self.atlas = None;
                return None;
            }
            atlas.holds_picture = true;
            atlas.field_at = Some((at, drift));
            self.kept.changed();
        }
        let whole = Atlas::whole(atlas.size);
        let (scissors, show) = show(at, stage);
        let uniforms = Uniforms {
            frame: [
                atlas.size.w as f32,
                atlas.size.h as f32,
                look.f,
                whole.h as f32,
            ],
            air: [
                at as f32,
                Air::newest(at) as f32,
                marker(look),
                strength(look),
            ],
            ring: rgb(look.ring),
            gap: look.gap.unwrap_or((-1.0, -1.0)).into(),
            clock: look.clock.into(),
            stage: [stage],
            scissors,
            show,
        };
        let part = Rectangle::from_size((atlas.size.w as f64, atlas.size.h as f64).into());
        Some(self.kept.texture_part(
            (program, atlas.texture.clone(), part),
            look.area,
            look.alpha,
            &uniforms,
        ))
    }
}

/// What the atlas is drawn with besides the picture: the field's and the ink map's programs, and
/// screen pixels to one of the bar's units.
struct Programs<'a> {
    field: &'a GlesPixelProgram,
    ink: &'a GlesTexProgram,
    f: f32,
}

/// Draws into `atlas` the picture and its ink map, if it doesn't hold them yet, and the smoke's
/// field with `numbers`.
fn fill(
    renderer: &mut GlesRenderer,
    atlas: &mut Atlas,
    picture: &Picture,
    programs: &Programs<'_>,
    numbers: &FieldUniforms,
) -> Result<(), GlesError> {
    let size = atlas.size;
    let cells = Atlas::cells(size);
    let mut target = renderer.bind(&mut atlas.texture)?;
    let mut frame = renderer.render(&mut target, Atlas::whole(size), Transform::Normal)?;
    if !atlas.holds_picture {
        let rect = Rectangle::<i32, Physical>::from_size(size);
        frame.clear(Color32F::TRANSPARENT, &[rect])?;
        frame.render_texture_from_to(
            &picture.texture,
            Rectangle::from_size((size.w as f64, size.h as f64).into()),
            rect,
            &[rect],
            &[],
            Transform::Normal,
            1.0,
            None,
            &[],
        )?;
        let map = Rectangle::new((0, size.h + cells.h).into(), cells);
        let (list, len) = shader::Uniforms::values(&InkUniforms {
            frame: [size.w as f32, size.h as f32, programs.f],
        })
        .listed();
        frame.render_texture_from_to(
            &picture.texture,
            Rectangle::from_size((size.w as f64, size.h as f64).into()),
            map,
            &[Rectangle::from_size(cells)],
            &[],
            Transform::Normal,
            1.0,
            Some(programs.ink),
            &list[..len],
        )?;
    }
    let (list, len) = shader::Uniforms::values(numbers).listed();
    frame.render_pixel_shader_to(
        programs.field,
        Rectangle::from_size((cells.w as f64, cells.h as f64).into()),
        Rectangle::new((0, size.h).into(), cells),
        (cells.w, cells.h).into(),
        Some(&[Rectangle::from_size(cells)]),
        1.0,
        &list[..len],
    )?;
    // The bar is drawn from it later on the same context, which keeps the order of its
    // commands, so there is nothing to wait for.
    let _ordered = frame.finish()?;
    Ok(())
}

/// The field's numbers at the air's time `at`, for a picture `size` screen pixels.
fn field_uniforms(air: &Air, at: f64, size: Size<i32, Physical>, look: &Look) -> FieldUniforms {
    let origins = air.curl_origins(at, marker(look));
    FieldUniforms {
        frame: [size.w as f32, size.h as f32, look.f],
        air: [
            at as f32,
            Air::newest(at) as f32,
            marker(look),
            strength(look),
        ],
        origins: [origins[0], origins[1], origins[2], origins[3]],
        origins_more: [origins[4], origins[5], origins[6]],
        drift: [air.drawn_drift() as f32],
    }
}

/// The marker's middle in the bar's units, or far off the bar without one.
fn marker(look: &Look) -> f32 {
    look.marker.unwrap_or(NOWHERE)
}

/// How strongly the marker glows: not at all without one.
fn strength(look: &Look) -> f32 {
    if look.marker.is_some() {
        look.strength
    } else {
        0.0
    }
}

fn rgb(c: u32) -> [f32; 3] {
    [
        (c >> 24) as f32 / 255.0,
        ((c >> 16) & 0xff) as f32 / 255.0,
        ((c >> 8) & 0xff) as f32 / 255.0,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moved(air: &mut Air, from: f64, secs: f64, fps: f64) -> Vec<f64> {
        let frames = (secs * fps) as usize;
        (0..=frames)
            .map(|n| air.advance(from + n as f64 / fps, true, Some(60.0), 0.0))
            .collect()
    }

    #[test]
    fn the_air_is_drawn_fifteen_times_a_second_and_runs_at_the_wall_clocks_pace() {
        let mut air = Air::starting_at(100.0);
        let seen = moved(&mut air, 10.0, 4.0, 60.0);
        let mut changes = seen.clone();
        changes.dedup();
        assert!(
            (59..=61).contains(&changes.len()),
            "{} changes",
            changes.len()
        );
        let went = seen.last().unwrap() - seen.first().unwrap();
        assert!((went - 4.0).abs() < 0.1, "went {went}");
    }

    #[test]
    fn the_air_follows_a_workspace_slide_faster_as_it_goes_and_drifting_its_way() {
        let mut air = Air::starting_at(100.0);
        moved(&mut air, 10.0, 1.0, 60.0);
        // The view slides one workspace right over 0.4 s, easing in and out.
        let slide = |k: f64| k * k * (3.0 - 2.0 * k);
        let frames = 24;
        let mut seen = Vec::new();
        for n in 0..=frames {
            let k = n as f64 / frames as f64;
            seen.push(air.advance(11.0 + 0.4 * k, true, Some(60.0), slide(k)));
        }
        let mut changes = seen.clone();
        changes.dedup();
        assert!(
            changes.len() >= frames - 1,
            "every frame moves while it slides"
        );
        let went = seen.last().unwrap() - seen.first().unwrap();
        // Faster than still air, never faster than the peak allows.
        assert!(went > 0.4 * 1.5 && went <= 0.4 * RUSH_PEAK, "went {went}");
        assert!(
            (air.drawn_drift() - DRIFT).abs() < 1e-9,
            "drifted one workspace's worth"
        );
        // Landed, it settles at once back to fifteen steps a second.
        let after: Vec<f64> = (1..=120)
            .map(|n| air.advance(11.4 + n as f64 / 60.0, true, Some(60.0), 1.0))
            .collect();
        let mut changes = after.clone();
        changes.dedup();
        assert!(changes.len() <= 32, "{} changes", changes.len());
        let went = after.last().unwrap() - after.first().unwrap();
        assert!(
            (went - 119.0 / 60.0).abs() < 0.1,
            "back to its own pace: {went}"
        );
        // Sliding back drifts it back.
        for n in 0..=frames {
            let k = n as f64 / frames as f64;
            air.advance(14.0 + 0.4 * k, true, Some(60.0), 1.0 - slide(k));
        }
        assert!(air.drawn_drift().abs() < 1e-9);
    }

    #[test]
    fn after_a_pause_what_the_view_did_meanwhile_is_not_a_slide_to_follow() {
        let mut air = Air::starting_at(100.0);
        moved(&mut air, 10.0, 1.0, 60.0);
        let before = air.drawn_drift();
        // The bar was hidden for two seconds while the view went three workspaces on.
        let at = air.advance(13.0, true, Some(60.0), 3.0);
        assert_eq!(air.drawn_drift(), before, "no lurch sideways");
        let next = air.advance(13.0 + 1.0 / 60.0, true, Some(60.0), 3.0);
        assert!(next - at < 0.1, "no rush either");
    }

    #[test]
    fn standing_still_the_air_holds_and_takes_up_again_without_a_jump() {
        let mut air = Air::starting_at(100.0);
        let before = *moved(&mut air, 10.0, 1.0, 60.0).last().unwrap();
        for n in 0..120 {
            assert_eq!(
                air.advance(11.0 + n as f64 / 60.0, false, Some(60.0), 0.0),
                before
            );
        }
        let again = air.advance(13.0, true, Some(60.0), 0.0);
        assert!(again - before < 0.1, "no jump: {}", again - before);
    }

    #[test]
    fn a_curl_keeps_where_it_left_from_when_the_marker_moves_on() {
        let mut air = Air::starting_at(SHED * 10.0 + 1.0);
        air.advance(0.0, true, Some(60.0), 0.0);
        // Past the next curl, with the marker moved to workspace 3.
        let mut at = 0.0;
        for n in 1..=(SHED as usize * 60) {
            at = air.advance(n as f64 / 60.0, true, Some(140.0), 0.0);
        }
        let origins = air.curl_origins(at, 140.0);
        assert_eq!(
            origins[0], 140.0,
            "the newest left from where the marker is now"
        );
        assert_eq!(origins[1], 60.0, "the one before from where it was");
    }

    #[test]
    fn the_projector_powers_up_as_the_desktop_comes_back_is_on_without_motion_and_off_saving_power()
    {
        let mut air = Air::starting_at(100.0);
        assert_eq!(air.stage(0.0, true, true, true), 0.0, "off at first");
        let mut power = 0.0;
        for n in 1..=30 {
            power = air.stage(n as f64 / 60.0, true, true, true);
        }
        assert_eq!(power, 1.0, "fully on after half a second");
        for n in 31..=50 {
            power = air.stage(n as f64 / 60.0, false, true, true);
        }
        assert_eq!(power, 0.0, "down again as the desktop fades");
        assert_eq!(
            air.stage(1.0, false, false, true),
            1.0,
            "simply on without motion"
        );
        assert_eq!(
            air.stage(1.1, true, true, false),
            0.0,
            "off in the power saver mode"
        );
    }

    #[test]
    fn no_laser_turns_faster_than_ten_degrees_a_minute() {
        use std::f32::consts::TAU;
        let fastest = SCISSOR * TAU / SCISSOR_PERIOD;
        let per_minute = fastest.to_degrees() * 60.0;
        assert!(per_minute <= 10.0, "{per_minute} degrees a minute");
    }

    #[test]
    fn most_of_the_time_one_pair_of_beams_is_lit_each_way_and_the_other_rests_faint() {
        let (mut one_pair, mut moments) = (0, 0);
        let mut faintest = f32::MAX;
        // Long enough for the swell and the breathing to come round together.
        for n in 0..23 * 41 * 10 {
            let (_, [inner, outer, _]) = show(n as f64 / 10.0, 1.0);
            let (lit, resting) = (inner.max(outer), inner.min(outer));
            faintest = faintest.min(resting / lit);
            moments += 1;
            if resting <= 0.16 * lit {
                one_pair += 1;
            }
        }
        let share = one_pair as f64 / moments as f64;
        assert!(share > 0.7, "one pair alone {share} of the time");
        assert!(
            (0.14..=0.16).contains(&faintest),
            "the resting pair at {faintest}"
        );
    }

    #[test]
    fn the_clock_wraps_on_a_whole_curl() {
        assert_eq!(WRAP % SHED, 0.0);
        let mut air = Air::starting_at(WRAP - 0.5);
        let seen = moved(&mut air, 0.0, 1.0, 60.0);
        assert!(seen.last().unwrap() < &1.0);
    }

    #[test]
    fn the_field_and_the_ink_map_sit_under_the_picture_a_cell_for_every_four_by_two_pixels() {
        let size = Size::<i32, Physical>::from((1920, 40));
        assert_eq!(Atlas::cells(size), (480, 20).into());
        assert_eq!(Atlas::whole(size), (1920, 80).into());
        // A picture that doesn't divide evenly still has every pixel covered.
        let odd = Size::<i32, Physical>::from((1537, 41));
        assert_eq!(Atlas::cells(odd), (385, 21).into());
    }

    #[test]
    fn the_shared_numbers_are_declared_in_both_shaders_after_their_precision() {
        for (source, name) in [
            (source(), "FIELD_X"),
            (source(), "GRADIENT"),
            (field_source(), "SHED"),
        ] {
            let precision = source.find("precision highp float;").unwrap();
            let declared = source.find(&format!("const float {name} = "));
            assert!(declared.is_some_and(|at| at > precision), "{name}");
        }
    }
}
